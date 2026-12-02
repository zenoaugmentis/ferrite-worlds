pub mod loading;
mod region;
pub mod tick;

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use fastnbt::Value;

type Compound = HashMap<String, Value>;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Dimension {
    Overworld,
    Nether,
    End,
}

impl Dimension {
    fn region_dir(self) -> &'static str {
        match self {
            Self::Overworld => "region",
            Self::Nether => "DIM-1/region",
            Self::End => "DIM1/region",
        }
    }

    fn has_sky(self) -> bool {
        matches!(self, Self::Overworld)
    }
}

/// Read-only access to a legacy world. Missing level.dat is allowed for a new world.
pub struct WorldReader {
    path: PathBuf,
    level_data: Option<Compound>,
}

impl WorldReader {
    pub fn open(path: impl Into<PathBuf>) -> io::Result<Self> {
        let path = path.into();
        let level_path = path.join("level.dat");
        let level_data = match File::open(&level_path) {
            Ok(file) => {
                let read = || {
                    let root = decode_root(&region::read_level(file)?)?;
                    let Some(Value::Compound(data)) = root.get("Data") else {
                        return Err(invalid_data("level.dat has no Data compound"));
                    };
                    if data.get("version") != Some(&Value::Int(19133)) {
                        return Err(invalid_data("level.dat Data.version must be Int(19133)"));
                    }
                    Ok(root)
                };
                Some(read().map_err(|error| with_path(&level_path, error))?)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(with_path(&level_path, error)),
        };
        Ok(Self { path, level_data })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The decoded root, including generator metadata and any Forge registry data.
    pub fn level_data(&self) -> Option<&HashMap<String, Value>> {
        self.level_data.as_ref()
    }

    /// Loads one chunk by world chunk coordinates from the selected dimension.
    pub fn read_chunk(&self, dimension: Dimension, x: i32, z: i32) -> io::Result<Option<Chunk>> {
        let path = self
            .path
            .join(dimension.region_dir())
            .join(region::filename(x, z));
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(with_path(&path, error)),
        };
        let read = || {
            region::read_chunk(file, x, z)?
                .map(|bytes| Chunk::decode(&bytes, dimension, x, z))
                .transpose()
        };
        read().map_err(|error| with_path(&path, error))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlockSample {
    /// The on-disk ID and metadata, including IDs unknown to the running server.
    pub id: u16,
    pub meta: u8,
    pub block_light: u8,
    pub sky_light: u8,
}

pub struct Chunk {
    sections: [Option<Section>; 16],
    biomes: Option<[u8; 256]>,
    dimension: Dimension,
}

impl Chunk {
    fn decode(bytes: &[u8], dimension: Dimension, x: i32, z: i32) -> io::Result<Self> {
        let mut root = decode_root(bytes)?;
        let Some(Value::Compound(mut level)) = root.remove("Level") else {
            return Err(invalid_data("chunk has no Level compound"));
        };
        if level.get("xPos") != Some(&Value::Int(x)) || level.get("zPos") != Some(&Value::Int(z)) {
            return Err(invalid_data(format!(
                "chunk NBT coordinates do not match ({x}, {z})"
            )));
        }
        let mut sections = std::array::from_fn(|_| None);
        if let Some(value) = level.remove("Sections") {
            let Value::List(entries) = value else {
                return Err(invalid_data("Sections must be an NBT list"));
            };
            for entry in entries {
                let Value::Compound(mut data) = entry else {
                    return Err(invalid_data("section must be an NBT compound"));
                };
                let Some(Value::Byte(y @ 0..=15)) = data.remove("Y") else {
                    return Err(invalid_data("section Y must be an NBT byte in 0..=15"));
                };
                let slot = &mut sections[y as usize];
                if slot.is_some() {
                    return Err(invalid_data(format!("duplicate section Y={y}")));
                }
                *slot = Some(Section::decode(&mut data, dimension)?);
            }
        }
        let biomes = byte_array(level.remove("Biomes"), "Biomes")?;
        Ok(Self {
            sections,
            biomes,
            dimension,
        })
    }

    pub fn section_ys(&self) -> impl Iterator<Item = usize> + '_ {
        self.sections
            .iter()
            .enumerate()
            .filter_map(|(y, section)| section.as_ref().map(|_| y))
    }

    /// Coordinates are local to the chunk. A missing section contains air.
    pub fn block(&self, x: i32, y: i32, z: i32) -> Option<BlockSample> {
        let column = column_index(x, z)?;
        if !(0..256).contains(&y) {
            return None;
        }
        let Some(section) = &self.sections[(y / 16) as usize] else {
            // Match the S03 inspection convention for missing sections.
            return Some(BlockSample {
                id: 0,
                meta: 0,
                block_light: 0,
                sky_light: if self.dimension.has_sky() { 15 } else { 0 },
            });
        };
        let index = (y as usize % 16) * 256 + column;
        Some(BlockSample {
            id: u16::from(section.blocks[index])
                | (u16::from(nibble(section.add.as_deref(), index)) << 8),
            meta: nibble(Some(&section.data), index),
            block_light: nibble(Some(&section.block_light), index),
            sky_light: nibble(section.sky_light.as_deref(), index),
        })
    }

    pub fn biome(&self, x: i32, z: i32) -> Option<u8> {
        let column = column_index(x, z)?;
        Some(self.biomes.as_ref().map_or(255, |biomes| biomes[column]))
    }
}

struct Section {
    blocks: Box<[u8; 4096]>,
    add: Option<Box<[u8; 2048]>>,
    data: Box<[u8; 2048]>,
    block_light: Box<[u8; 2048]>,
    sky_light: Option<Box<[u8; 2048]>>,
}

impl Section {
    fn decode(data: &mut Compound, dimension: Dimension) -> io::Result<Self> {
        let sky_light = byte_array(data.remove("SkyLight"), "SkyLight")?.map(Box::new);
        if dimension.has_sky() && sky_light.is_none() {
            return Err(invalid_data("missing SkyLight"));
        }
        Ok(Self {
            blocks: Box::new(required_bytes(data, "Blocks")?),
            add: byte_array(data.remove("Add"), "Add")?.map(Box::new),
            data: Box::new(required_bytes(data, "Data")?),
            block_light: Box::new(required_bytes(data, "BlockLight")?),
            sky_light,
        })
    }
}

fn decode_root(bytes: &[u8]) -> io::Result<Compound> {
    let root: Compound =
        fastnbt::from_bytes(bytes).map_err(|error| invalid_data(error.to_string()))?;
    if root.contains_key("DataVersion")
        || matches!(root.get("Data"), Some(Value::Compound(data)) if data.contains_key("DataVersion"))
    {
        return Err(invalid_data(
            "DataVersion is outside the Minecraft 1.7.10 format",
        ));
    }
    Ok(root)
}

fn required_bytes<const N: usize>(data: &mut Compound, name: &str) -> io::Result<[u8; N]> {
    byte_array(data.remove(name), name)?.ok_or_else(|| invalid_data(format!("missing {name}")))
}

fn byte_array<const N: usize>(tag: Option<Value>, name: &str) -> io::Result<Option<[u8; N]>> {
    match tag {
        None => Ok(None),
        Some(Value::ByteArray(bytes)) if bytes.len() == N => {
            Ok(Some(std::array::from_fn(|i| bytes[i] as u8)))
        }
        _ => Err(invalid_data(format!(
            "{name} must be an NBT ByteArray of length {N}"
        ))),
    }
}

fn column_index(x: i32, z: i32) -> Option<usize> {
    ((0..16).contains(&x) && (0..16).contains(&z)).then(|| (z * 16 + x) as usize)
}

fn nibble(bytes: Option<&[u8; 2048]>, index: usize) -> u8 {
    bytes.map_or(0, |bytes| (bytes[index / 2] >> (4 * (index % 2))) & 15)
}

fn invalid_data(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn with_path(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use fastnbt::ByteArray;

    use super::*;

    fn section(y: i8) -> Value {
        let mut blocks = vec![0; 4096];
        let mut add = vec![0; 2048];
        blocks[0] = 0xff_u8 as i8;
        blocks[1] = 0xb4_u8 as i8;
        add[0] = 0x4f;
        Value::Compound(HashMap::from([
            ("Y".into(), Value::Byte(y)),
            ("Blocks".into(), Value::ByteArray(ByteArray::new(blocks))),
            ("Add".into(), Value::ByteArray(ByteArray::new(add))),
            (
                "Data".into(),
                Value::ByteArray(ByteArray::new(vec![0x2e; 2048])),
            ),
            (
                "BlockLight".into(),
                Value::ByteArray(ByteArray::new(vec![0x64; 2048])),
            ),
            (
                "SkyLight".into(),
                Value::ByteArray(ByteArray::new(vec![0x43; 2048])),
            ),
        ]))
    }

    fn chunk_nbt(sections: Vec<Value>) -> Vec<u8> {
        let mut biomes = vec![0; 256];
        biomes[1] = -1;
        fastnbt::to_bytes(&HashMap::from([(
            "Level",
            Value::Compound(HashMap::from([
                ("xPos".into(), Value::Int(3)),
                ("zPos".into(), Value::Int(-2)),
                ("Sections".into(), Value::List(sections)),
                ("Biomes".into(), Value::ByteArray(ByteArray::new(biomes))),
            ])),
        )]))
        .unwrap()
    }

    #[test]
    fn reads_extended_ids_nibbles_biomes_and_height_boundaries() {
        let bytes = chunk_nbt(vec![section(15), section(0), section(1)]);
        let chunk = Chunk::decode(&bytes, Dimension::Overworld, 3, -2).unwrap();
        assert_eq!(chunk.section_ys().collect::<Vec<_>>(), [0, 1, 15]);
        for y in [0, 16, 240] {
            assert_eq!(
                chunk.block(0, y, 0).unwrap(),
                BlockSample {
                    id: 4095,
                    meta: 14,
                    block_light: 4,
                    sky_light: 3,
                }
            );
            assert_eq!(
                chunk.block(1, y, 0).unwrap(),
                BlockSample {
                    id: 1204,
                    meta: 2,
                    block_light: 6,
                    sky_light: 4,
                }
            );
        }
        for y in [15, 255] {
            assert_eq!(chunk.block(0, y, 0).unwrap().id, 0);
            assert_eq!(chunk.block(0, y, 0).unwrap().block_light, 4);
        }
        assert_eq!(chunk.block(0, -1, 0), None);
        assert_eq!(chunk.block(0, 256, 0), None);
        assert_eq!(chunk.block(0, 32, 0).unwrap().sky_light, 15);
        assert_eq!(chunk.biome(1, 0), Some(255));

        let nether = Chunk::decode(&bytes, Dimension::Nether, 3, -2).unwrap();
        assert_eq!(nether.block(0, 32, 0).unwrap().sky_light, 0);
    }

    #[test]
    fn rejects_duplicate_section_and_wrong_chunk_coordinates() {
        let duplicate = chunk_nbt(vec![section(0), section(0)]);
        assert!(Chunk::decode(&duplicate, Dimension::Overworld, 3, -2).is_err());
        let valid = chunk_nbt(vec![section(0)]);
        assert!(Chunk::decode(&valid, Dimension::Overworld, 4, -2).is_err());
    }
}
