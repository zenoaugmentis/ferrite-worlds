pub mod blocks;
pub mod collision;
pub mod interact;
pub mod loading;
pub mod movement;
pub mod player_data;
mod region;
pub mod spawn;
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
    /// One lock per region file, for several I/O threads (D11). Writes are
    /// exclusive: two must not pick the same free sectors. Reads share it,
    /// but wait for a write: a read checks the whole header against the
    /// file size, and a write that grows the file and changes the header
    /// in between would make even another chunk look broken.
    region_locks: std::sync::Mutex<HashMap<PathBuf, std::sync::Arc<std::sync::RwLock<()>>>>,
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
        Ok(Self {
            path,
            level_data,
            region_locks: Default::default(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The decoded root, including generator metadata and any Forge registry data.
    pub fn level_data(&self) -> Option<&HashMap<String, Value>> {
        self.level_data.as_ref()
    }

    /// The `level.dat` fields a joining player needs. Missing fields (or a
    /// world without level.dat) fall back to a new vanilla world's values.
    pub fn level_info(&self) -> LevelInfo {
        let data = match self.level_data.as_ref().and_then(|root| root.get("Data")) {
            Some(Value::Compound(data)) => Some(data),
            _ => None,
        };
        let int = |name: &str, default: i32| match data.and_then(|data| data.get(name)) {
            Some(Value::Int(value)) => *value,
            _ => default,
        };
        LevelInfo {
            spawn: (int("SpawnX", 0), int("SpawnY", 64), int("SpawnZ", 0)),
            game_type: int("GameType", 0),
            generator_name: match data.and_then(|data| data.get("generatorName")) {
                Some(Value::String(name)) => name.clone(),
                _ => "default".into(),
            },
            hardcore: matches!(
                data.and_then(|data| data.get("hardcore")),
                Some(Value::Byte(value)) if *value != 0
            ),
        }
    }
}

/// World settings from `level.dat` that the network layer sends to players.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelInfo {
    /// World spawn block (SpawnX, SpawnY, SpawnZ).
    pub spawn: (i32, i32, i32),
    /// 0 survival, 1 creative, 2 adventure.
    pub game_type: i32,
    /// The level type Join Game reports: `default`, `flat`, `largeBiomes`, …
    pub generator_name: String,
    pub hardcore: bool,
}

impl WorldReader {
    /// Loads one chunk by world chunk coordinates from the selected dimension.
    pub fn read_chunk(&self, dimension: Dimension, x: i32, z: i32) -> io::Result<Option<Chunk>> {
        let path = self
            .path
            .join(dimension.region_dir())
            .join(region::filename(x, z));
        // Only the bytes are read under the lock; decoding is not.
        let bytes = {
            let lock = self.region_lock(&path);
            let _region = lock.read().unwrap_or_else(|poisoned| poisoned.into_inner());
            let file = match File::open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(with_path(&path, error)),
            };
            region::read_chunk(file, x, z).map_err(|error| with_path(&path, error))?
        };
        bytes
            .map(|bytes| Chunk::decode(&bytes, dimension, x, z))
            .transpose()
            .map_err(|error| with_path(&path, error))
    }

    fn region_lock(&self, path: &Path) -> std::sync::Arc<std::sync::RwLock<()>> {
        let mut locks = self
            .region_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::sync::Arc::clone(locks.entry(path.to_path_buf()).or_default())
    }

    /// Writes one chunk into its region file (D10), creating the file and
    /// its directory when needed.
    pub fn write_chunk(
        &self,
        dimension: Dimension,
        x: i32,
        z: i32,
        chunk: &Chunk,
    ) -> io::Result<()> {
        let dir = self.path.join(dimension.region_dir());
        let path = dir.join(region::filename(x, z));
        let write = || {
            let nbt = chunk.encode()?;
            let lock = self.region_lock(&path);
            let _region = lock
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::fs::create_dir_all(&dir)?;
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs() as u32);
            region::write_chunk(file, x, z, &nbt, now)
        };
        write().map_err(|error| with_path(&path, error))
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

#[derive(Clone)]
pub struct Chunk {
    sections: [Option<Section>; 16],
    biomes: Option<[u8; 256]>,
    dimension: Dimension,
    terrain_populated: bool,
    light_populated: bool,
    /// Every other tag of `Level` (entities, tile entities, HeightMap,
    /// tags of mods…) and of the root, written back unchanged (D10).
    level_rest: Compound,
    root_rest: Compound,
}

/// One chunk column in the network layout of protocol 5 (ground-up).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkColumn {
    /// Sections present in `data`, bit `y` for section `y`.
    pub primary_bitmap: u16,
    /// Sections that also carry an Add (block ID high bits) array.
    pub add_bitmap: u16,
    /// Uncompressed column data.
    pub data: Vec<u8>,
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
        // A missing flag reads as 0, as in vanilla's NBT getBoolean.
        let flag = |name: &str| matches!(level.get(name), Some(Value::Byte(value)) if *value != 0);
        Ok(Self {
            sections,
            biomes,
            dimension,
            terrain_populated: flag("TerrainPopulated"),
            light_populated: flag("LightPopulated"),
            level_rest: level,
            root_rest: root,
        })
    }

    /// The chunk as uncompressed NBT for its region file: the tags read
    /// from disk, with the sections and HeightMap as they are now.
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let mut level = self.level_rest.clone();
        let sections = self
            .sections
            .iter()
            .enumerate()
            .filter_map(|(y, section)| section.as_ref().map(|section| section.encode(y)))
            .collect();
        level.insert("Sections".into(), Value::List(sections));
        if let Some(biomes) = &self.biomes {
            level.insert("Biomes".into(), byte_value(biomes));
        }
        let mut root = self.root_rest.clone();
        root.insert("Level".into(), Value::Compound(level));
        fastnbt::to_bytes(&root).map_err(|error| invalid_data(error.to_string()))
    }

    /// Sets a block (local coordinates), as vanilla's `Chunk.func_150807_a`
    /// stores it: a missing section is created (lit by the sky in the
    /// Overworld), IDs above 255 get an Add array. Light and the height
    /// map are the caller's (see [`Chunk::set_light`], [`Chunk::update_height`]).
    ///
    /// A new ID removes the tile entity of an old block that has one
    /// (`isBlockContainer`, or an ID vanilla does not know: a mod's block
    /// may have one), as vanilla's `removeTileEntity`; a metadata change
    /// keeps it.
    pub fn set_block(&mut self, x: i32, y: i32, z: i32, id: u16, meta: u8) -> Option<()> {
        let column = column_index(x, z)?;
        if !(0..256).contains(&y) || id > 4095 || meta > 15 {
            return None;
        }
        if self.block(x, y, z).is_some_and(|old| {
            old.id != id && blocks::info(old.id).is_none_or(|info| info.container)
        }) {
            self.remove_tile_entity(x, y, z);
        }
        let has_sky = self.dimension.has_sky();
        let section = self.sections[(y / 16) as usize].get_or_insert_with(|| Section {
            blocks: Box::new([0; 4096]),
            add: None,
            data: Box::new([0; 2048]),
            block_light: Box::new([0; 2048]),
            sky_light: has_sky.then(|| Box::new([0xff; 2048])),
            rest: Compound::new(),
        });
        let index = (y as usize % 16) * 256 + column;
        section.blocks[index] = (id & 0xff) as u8;
        let high = (id >> 8) as u8;
        if high != 0 || section.add.is_some() {
            set_nibble(
                section.add.get_or_insert_with(|| Box::new([0; 2048])),
                index,
                high,
            );
        }
        set_nibble(&mut section.data, index, meta);
        Some(())
    }

    /// Drops the `TileEntities` entries of one block (local coordinates).
    /// Entries of other blocks, and every tag of them, stay as read.
    fn remove_tile_entity(&mut self, x: i32, y: i32, z: i32) {
        let position = |name: &str| match self.level_rest.get(name) {
            Some(Value::Int(value)) => Some(*value),
            _ => None,
        };
        let (Some(cx), Some(cz)) = (position("xPos"), position("zPos")) else {
            return;
        };
        // Chunk positions on disk come from region files: far from overflow,
        // but the file is not trusted.
        let (Some(wx), Some(wz)) = (
            cx.checked_mul(16).and_then(|v| v.checked_add(x)),
            cz.checked_mul(16).and_then(|v| v.checked_add(z)),
        ) else {
            return;
        };
        let Some(Value::List(entries)) = self.level_rest.get_mut("TileEntities") else {
            return;
        };
        let at = |entry: &Value| {
            let Value::Compound(tags) = entry else {
                return false;
            };
            let int = |name: &str| match tags.get(name) {
                Some(Value::Int(value)) => Some(*value),
                _ => None,
            };
            (int("x"), int("y"), int("z")) == (Some(wx), Some(y), Some(wz))
        };
        entries.retain(|entry| !at(entry));
    }

    /// Sets the stored light of a block (local coordinates). Sky light is
    /// ignored where the dimension has none; a missing section is skipped.
    pub fn set_light(&mut self, x: i32, y: i32, z: i32, sky: u8, block: u8) {
        let (Some(column), true) = (column_index(x, z), (0..256).contains(&y)) else {
            return;
        };
        let Some(section) = &mut self.sections[(y / 16) as usize] else {
            return;
        };
        let index = (y as usize % 16) * 256 + column;
        set_nibble(&mut section.block_light, index, block.min(15));
        if let Some(sky_light) = &mut section.sky_light {
            set_nibble(sky_light, index, sky.min(15));
        }
    }

    /// The stored HeightMap value of a column, if the chunk has one.
    pub fn height(&self, x: i32, z: i32) -> Option<i32> {
        let column = column_index(x, z)?;
        match self.level_rest.get("HeightMap") {
            Some(Value::IntArray(heights)) if heights.len() == 256 => Some(heights[column]),
            _ => None,
        }
    }

    /// Recomputes the HeightMap of one column as vanilla defines it: the Y
    /// above the highest block whose light opacity is not 0. Returns the
    /// old and the new value; the old one is recomputed when the chunk
    /// stores none.
    pub fn update_height(
        &mut self,
        x: i32,
        z: i32,
        opacity: impl Fn(u16) -> u8,
    ) -> Option<(i32, i32)> {
        let column = column_index(x, z)?;
        let top = self.top_section().map_or(0, |y| y as i32 * 16 + 16);
        let new = (0..top)
            .rev()
            .find(|&y| {
                self.block(x, y, z)
                    .is_some_and(|block| opacity(block.id) != 0)
            })
            .map_or(0, |y| y + 1);
        if !matches!(self.level_rest.get("HeightMap"), Some(Value::IntArray(h)) if h.len() == 256) {
            let heights: Vec<i32> = (0..256)
                .map(|i| {
                    let (cx, cz) = (i % 16, i / 16);
                    (0..top)
                        .rev()
                        .find(|&y| self.block(cx, y, cz).is_some_and(|b| opacity(b.id) != 0))
                        .map_or(0, |y| y + 1)
                })
                .collect();
            self.level_rest.insert(
                "HeightMap".into(),
                Value::IntArray(fastnbt::IntArray::new(heights)),
            );
        }
        let Some(Value::IntArray(heights)) = self.level_rest.get_mut("HeightMap") else {
            unreachable!("inserted above");
        };
        let old = heights[column];
        heights[column] = new;
        Some((old, new))
    }

    /// Vanilla 1.7.10 sends a chunk to a player only once it is populated and
    /// lit (D08 capture: unsent chunks of the view square had LightPopulated 0).
    pub fn ready_for_client(&self) -> bool {
        self.terrain_populated && self.light_populated
    }

    /// Y index of the highest stored section, as vanilla's getTopFilledSegment
    /// sees it (stored, even if all air). `None` for a chunk without sections.
    pub fn top_section(&self) -> Option<usize> {
        self.section_ys().last()
    }

    /// The column as protocol 5 sends it in Chunk Data and Map Chunk Bulk with
    /// ground-up continuous set, following vanilla 1.7.10: sections that hold
    /// only air are left out; the arrays are grouped by kind over all sent
    /// sections — block IDs, metadata, block light, sky light (Overworld only),
    /// then Add arrays — and the 256 biome bytes come last.
    pub fn network_column(&self) -> NetworkColumn {
        let sent: Vec<(usize, &Section)> = self
            .sections
            .iter()
            .enumerate()
            .filter_map(|(y, section)| section.as_ref().map(|section| (y, section)))
            .filter(|(_, section)| !section.is_empty())
            .collect();
        let mut primary_bitmap = 0;
        let mut add_bitmap = 0;
        for (y, section) in &sent {
            primary_bitmap |= 1 << y;
            if section.add.is_some() {
                add_bitmap |= 1 << y;
            }
        }
        let mut data = Vec::with_capacity(sent.len() * (4096 + 4 * 2048) + 256);
        for (_, section) in &sent {
            data.extend_from_slice(&section.blocks[..]);
        }
        for (_, section) in &sent {
            data.extend_from_slice(&section.data[..]);
        }
        for (_, section) in &sent {
            data.extend_from_slice(&section.block_light[..]);
        }
        if self.dimension.has_sky() {
            for (_, section) in &sent {
                // Overworld sections always have SkyLight (checked on decode).
                data.extend_from_slice(&section.sky_light.as_deref().unwrap_or(&[0; 2048])[..]);
            }
        }
        for (_, section) in &sent {
            if let Some(add) = &section.add {
                data.extend_from_slice(&add[..]);
            }
        }
        data.extend_from_slice(self.biomes.as_ref().unwrap_or(&[255; 256]));
        NetworkColumn {
            primary_bitmap,
            add_bitmap,
            data,
        }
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

    /// The 256 biome bytes as the network column carries them (255 when
    /// the chunk stores none).
    pub fn biomes(&self) -> [u8; 256] {
        self.biomes.unwrap_or([255; 256])
    }

    pub fn biome(&self, x: i32, z: i32) -> Option<u8> {
        let column = column_index(x, z)?;
        Some(self.biomes.as_ref().map_or(255, |biomes| biomes[column]))
    }
}

#[derive(Clone)]
struct Section {
    blocks: Box<[u8; 4096]>,
    add: Option<Box<[u8; 2048]>>,
    data: Box<[u8; 2048]>,
    block_light: Box<[u8; 2048]>,
    sky_light: Option<Box<[u8; 2048]>>,
    /// Tags of the section this server does not use, kept for saving.
    rest: Compound,
}

impl Section {
    /// No non-air block (vanilla's blockRefCount == 0); light does not count.
    fn is_empty(&self) -> bool {
        self.blocks.iter().all(|&id| id == 0)
            && self
                .add
                .as_ref()
                .is_none_or(|add| add.iter().all(|&high| high == 0))
    }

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
            rest: std::mem::take(data),
        })
    }

    fn encode(&self, y: usize) -> Value {
        let mut data = self.rest.clone();
        data.insert("Y".into(), Value::Byte(y as i8));
        data.insert("Blocks".into(), byte_value(&self.blocks[..]));
        if let Some(add) = &self.add {
            data.insert("Add".into(), byte_value(&add[..]));
        }
        data.insert("Data".into(), byte_value(&self.data[..]));
        data.insert("BlockLight".into(), byte_value(&self.block_light[..]));
        if let Some(sky_light) = &self.sky_light {
            data.insert("SkyLight".into(), byte_value(&sky_light[..]));
        }
        Value::Compound(data)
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

fn byte_value(bytes: &[u8]) -> Value {
    Value::ByteArray(fastnbt::ByteArray::new(
        bytes.iter().map(|&b| b as i8).collect(),
    ))
}

fn set_nibble(bytes: &mut [u8; 2048], index: usize, value: u8) {
    let shift = 4 * (index % 2);
    let byte = &mut bytes[index / 2];
    *byte = (*byte & !(0x0f << shift)) | ((value & 15) << shift);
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
    fn replacing_a_block_drops_only_its_tile_entity() {
        let tile = |id: &str, x: i32, y: i32, z: i32| {
            Value::Compound(HashMap::from([
                ("id".into(), Value::String(id.into())),
                ("x".into(), Value::Int(x)),
                ("y".into(), Value::Int(y)),
                ("z".into(), Value::Int(z)),
                ("Items".into(), Value::List(vec![])),
                ("ForgeData".into(), Value::Int(7)),
            ]))
        };
        let mut bytes_root: HashMap<String, Value> =
            fastnbt::from_bytes(&chunk_nbt(vec![])).unwrap();
        let Some(Value::Compound(level)) = bytes_root.get_mut("Level") else {
            unreachable!()
        };
        // Chunk (3, −2): local (1, 4, 2) is world (49, 4, −30).
        level.insert(
            "TileEntities".into(),
            Value::List(vec![
                tile("Chest", 49, 4, -30),
                tile("Chest", 50, 4, -30),
                tile("Furnace", 49, 5, -30),
            ]),
        );
        let bytes = fastnbt::to_bytes(&bytes_root).unwrap();
        let mut chunk = Chunk::decode(&bytes, Dimension::Overworld, 3, -2).unwrap();
        chunk.set_block(1, 4, 2, 54, 2).unwrap();
        chunk.set_block(2, 4, 2, 54, 2).unwrap();
        chunk.set_block(1, 5, 2, 61, 2).unwrap();
        // Metadata only: the tile entity stays.
        chunk.set_block(1, 5, 2, 61, 3).unwrap();
        chunk.set_block(1, 4, 2, 0, 0).unwrap(); // the chest is broken

        let root: HashMap<String, Value> = fastnbt::from_bytes(&chunk.encode().unwrap()).unwrap();
        let Some(Value::Compound(level)) = root.get("Level") else {
            panic!("no Level")
        };
        let Some(Value::List(tiles)) = level.get("TileEntities") else {
            panic!("no TileEntities")
        };
        assert_eq!(
            tiles,
            &vec![tile("Chest", 50, 4, -30), tile("Furnace", 49, 5, -30)]
        );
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

    /// A section that holds only air (but has light): vanilla does not send it.
    fn air_section(y: i8) -> Value {
        let Value::Compound(mut data) = section(y) else {
            unreachable!()
        };
        data.insert(
            "Blocks".into(),
            Value::ByteArray(ByteArray::new(vec![0; 4096])),
        );
        data.insert(
            "Add".into(),
            Value::ByteArray(ByteArray::new(vec![0; 2048])),
        );
        Value::Compound(data)
    }

    #[test]
    fn network_column_follows_vanilla_layout() {
        let bytes = chunk_nbt(vec![section(3), air_section(1), section(0)]);
        let chunk = Chunk::decode(&bytes, Dimension::Overworld, 3, -2).unwrap();
        // Missing LightPopulated / TerrainPopulated: not ready for a client.
        assert!(!chunk.ready_for_client());
        assert_eq!(chunk.top_section(), Some(3));

        let column = chunk.network_column();
        // The all-air section 1 is left out; both sent sections carry Add.
        assert_eq!(column.primary_bitmap, 0b1001);
        assert_eq!(column.add_bitmap, 0b1001);
        let n = 2;
        assert_eq!(column.data.len(), n * (4096 + 4 * 2048) + 256);
        // Grouped by kind: blocks of both sections, then metadata, block
        // light, sky light and Add of both, then biomes.
        assert_eq!(&column.data[..2], &[0xff, 0xb4]);
        assert_eq!(&column.data[4096..4098], &[0xff, 0xb4]);
        let meta = 4096 * n;
        assert!(
            column.data[meta..meta + 2048 * n]
                .iter()
                .all(|&b| b == 0x2e)
        );
        let block_light = meta + 2048 * n;
        assert!(
            column.data[block_light..block_light + 2048 * n]
                .iter()
                .all(|&b| b == 0x64)
        );
        let sky = block_light + 2048 * n;
        assert!(column.data[sky..sky + 2048 * n].iter().all(|&b| b == 0x43));
        let add = sky + 2048 * n;
        assert_eq!(column.data[add], 0x4f);
        assert_eq!(column.data[add + 2048], 0x4f);
        let biomes = add + 2048 * n;
        assert_eq!(&column.data[biomes..biomes + 2], &[0, 255]);

        // Nether: no sky light arrays.
        let nether = Chunk::decode(&bytes, Dimension::Nether, 3, -2).unwrap();
        assert_eq!(
            nether.network_column().data.len(),
            n * (4096 + 3 * 2048) + 256
        );
    }

    #[test]
    fn rejects_duplicate_section_and_wrong_chunk_coordinates() {
        let duplicate = chunk_nbt(vec![section(0), section(0)]);
        assert!(Chunk::decode(&duplicate, Dimension::Overworld, 3, -2).is_err());
        let valid = chunk_nbt(vec![section(0)]);
        assert!(Chunk::decode(&valid, Dimension::Overworld, 4, -2).is_err());
    }
}
