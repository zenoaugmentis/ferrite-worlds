use std::collections::HashSet;

pub const MAGIC: &[u8; 8] = b"FWORACLE";
pub const FORMAT: u16 = 1;
pub const JAR_SHA1: &str = "952438ac4e01b4d115c5fc38f891710c4941df29";
pub const CELLS: usize = 65_536;
pub const CELL_BYTES: usize = CELLS * 3;
pub const BIOME_BYTES: usize = 256;
pub const RECORD_BYTES: usize = 9 + CELL_BYTES + BIOME_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Raw,
    Population,
    Mine,
    Pyramid,
    Jungle,
    Village,
}

#[derive(Debug)]
pub struct Record<'a> {
    pub cx: i32,
    pub cz: i32,
    pub populated: bool,
    cells: &'a [u8],
    pub biomes: &'a [u8],
}

impl Record<'_> {
    pub fn id(&self, index: usize) -> u16 {
        let offset = index * 3;
        u16::from_be_bytes([self.cells[offset], self.cells[offset + 1]])
    }

    pub fn meta(&self, index: usize) -> u8 {
        self.cells[index * 3 + 2]
    }
}

#[derive(Debug)]
pub struct Dump<'a> {
    pub mode: Mode,
    pub structures: bool,
    pub seed: i64,
    pub origin: (i32, i32),
    pub size: (i32, i32),
    pub records: Vec<Record<'a>>,
}

pub fn parse(data: &[u8], expected_seed: i64) -> Result<Dump<'_>, String> {
    let mut input = Input { data, offset: 0 };
    if input.take(8)? != MAGIC {
        return Err("not a FerriteWorlds Java oracle dump".into());
    }
    let format = input.u16()?;
    if format != FORMAT {
        return Err(format!("unsupported oracle format {format}"));
    }
    let mode = match input.u8()? {
        0 => Mode::Raw,
        1 => Mode::Population,
        2 => Mode::Mine,
        3 => Mode::Pyramid,
        4 => Mode::Jungle,
        5 => Mode::Village,
        mode => return Err(format!("invalid oracle mode {mode}")),
    };
    let structures = match input.u8()? {
        0 => false,
        1 => true,
        flag => return Err(format!("invalid structures flag {flag}")),
    };
    let seed = input.i64()?;
    if seed != expected_seed {
        return Err(format!("oracle seed {seed}, expected {expected_seed}"));
    }
    let origin = (input.i32()?, input.i32()?);
    let size = (input.i32()?, input.i32()?);
    if size.0 <= 0 || size.1 <= 0 {
        return Err(format!("invalid oracle area {}x{}", size.0, size.1));
    }
    let expected = usize::try_from(size.0)
        .ok()
        .and_then(|x| usize::try_from(size.1).ok().and_then(|z| x.checked_mul(z)))
        .ok_or_else(|| "oracle area is too large".to_owned())?;
    let count = input.u32()? as usize;
    if count == 0 {
        return Err("oracle contains no chunks".into());
    }
    if count != expected {
        return Err(format!(
            "oracle declares {count} chunks for a {}x{} area",
            size.0, size.1
        ));
    }
    let record_bytes = input.u32()? as usize;
    if record_bytes != RECORD_BYTES {
        return Err(format!(
            "oracle record size {record_bytes}, expected {RECORD_BYTES}"
        ));
    }
    if input.string()? != "default" {
        return Err("oracle generator is not default".into());
    }
    if input.string()? != "1.7.10" {
        return Err("oracle Minecraft version is not 1.7.10".into());
    }
    if !input.string()?.eq_ignore_ascii_case(JAR_SHA1) {
        return Err("oracle jar SHA-1 does not match the 1.7.10 reference".into());
    }

    // Bound allocations by the actual payload, even for hostile dimensions.
    if count > (data.len() - input.offset) / RECORD_BYTES {
        return Err("truncated oracle record data".into());
    }
    let mut records = Vec::with_capacity(count);
    let mut seen = HashSet::with_capacity(count);
    for _ in 0..count {
        let cx = input.i32()?;
        let cz = input.i32()?;
        let populated = match input.u8()? {
            0 => false,
            1 => true,
            flag => return Err(format!("invalid populated flag {flag} at ({cx},{cz})")),
        };
        let cells = input.take(CELL_BYTES)?;
        let biomes = input.take(BIOME_BYTES)?;
        let in_area = (i64::from(cx) - i64::from(origin.0) >= 0)
            && (i64::from(cx) - i64::from(origin.0) < i64::from(size.0))
            && (i64::from(cz) - i64::from(origin.1) >= 0)
            && (i64::from(cz) - i64::from(origin.1) < i64::from(size.1));
        if !in_area {
            return Err(format!(
                "oracle chunk ({cx},{cz}) is outside the declared area"
            ));
        }
        if !seen.insert((cx, cz)) {
            return Err(format!("duplicate oracle chunk ({cx},{cz})"));
        }
        records.push(Record {
            cx,
            cz,
            populated,
            cells,
            biomes,
        });
    }
    if input.offset != data.len() {
        return Err(format!(
            "{} trailing bytes after oracle records",
            data.len() - input.offset
        ));
    }
    Ok(Dump {
        mode,
        structures,
        seed,
        origin,
        size,
        records,
    })
}

struct Input<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> Input<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let end = self
            .offset
            .checked_add(count)
            .filter(|&end| end <= self.data.len())
            .ok_or_else(|| format!("truncated oracle at byte {}", self.offset))?;
        let bytes = &self.data[self.offset..end];
        self.offset = end;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i64(&mut self) -> Result<i64, String> {
        Ok(i64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn string(&mut self) -> Result<&str, String> {
        let length = self.u8()? as usize;
        std::str::from_utf8(self.take(length)?).map_err(|error| error.to_string())
    }
}

/// Compact Oracle1710 inventory rows. Dungeon items always have damage zero.
pub(super) fn append_items(row: &mut String, items: &[fastnbt::Value], include_damage: bool) {
    use fastnbt::Value;
    use std::fmt::Write;
    for entry in items {
        let Value::Compound(item) = entry else {
            panic!()
        };
        let (Value::Byte(slot), Value::Short(id), Value::Byte(count)) =
            (&item["Slot"], &item["id"], &item["Count"])
        else {
            panic!()
        };
        write!(row, " {slot}:{id}:{count}").unwrap();
        if include_damage {
            let Value::Short(damage) = item["Damage"] else {
                panic!("missing item damage")
            };
            write!(row, ":{damage}").unwrap();
        } else {
            assert_eq!(item["Damage"], Value::Short(0));
        }
        if let Some(Value::Compound(tag)) = item.get("tag") {
            let Value::List(enchants) = &tag["StoredEnchantments"] else {
                panic!()
            };
            for enchant in enchants {
                let Value::Compound(e) = enchant else {
                    panic!()
                };
                let (Value::Short(key), Value::Short(level)) = (&e["id"], &e["lvl"]) else {
                    panic!()
                };
                write!(row, "+{key}:{level}").unwrap();
            }
        }
    }
}

/// Read inventories after the same serialization round trip as a saved region.
pub(super) fn containers(chunk: &crate::world::Chunk, cx: i32, cz: i32) -> Vec<String> {
    use crate::world::{Chunk, Dimension};
    use fastnbt::Value;
    let saved = Chunk::decode(&chunk.encode().unwrap(), Dimension::Overworld, cx, cz).unwrap();
    let Value::List(tiles) = &saved.level_rest["TileEntities"] else {
        panic!()
    };
    let mut rows = std::collections::BTreeMap::new();
    for tile in tiles {
        let Value::Compound(t) = tile else { panic!() };
        let id = match &t["id"] {
            Value::String(name) if name == "Chest" => 54,
            Value::String(name) if name == "Trap" => 23,
            _ => continue,
        };
        let (Value::Int(x), Value::Int(y), Value::Int(z), Value::List(items)) =
            (&t["x"], &t["y"], &t["z"], &t["Items"])
        else {
            panic!()
        };
        assert_eq!(saved.block_id(x & 15, *y, z & 15), id);
        let mut line = format!("{x} {y} {z}");
        append_items(&mut line, items, true);
        assert!(rows.insert((*x, *z, *y), line).is_none());
    }
    rows.into_values().collect()
}
/// Read villagers after the same serialization round trip as a saved region.
pub(super) fn villagers(chunk: &crate::world::Chunk, cx: i32, cz: i32) -> Vec<String> {
    use crate::world::{Chunk, Dimension};
    use fastnbt::Value;
    let saved = Chunk::decode(&chunk.encode().unwrap(), Dimension::Overworld, cx, cz).unwrap();
    let Value::List(entries) = &saved.level_rest["Entities"] else {
        panic!()
    };
    let mut rows = Vec::new();
    let mut uuids = std::collections::HashSet::new();
    for entry in entries {
        let Value::Compound(t) = entry else { panic!() };
        if t["id"] != Value::String("Villager".into()) {
            continue;
        }
        let Value::List(pos) = &t["Pos"] else {
            panic!()
        };
        let [Value::Double(x), Value::Double(y), Value::Double(z)] = pos.as_slice() else {
            panic!()
        };
        assert_eq!((x.floor() as i32 >> 4, z.floor() as i32 >> 4), (cx, cz));
        assert_eq!(t["HealF"], Value::Float(20.0));
        let (Value::Int(profession), Value::Int(age), Value::Short(health), Value::Int(riches)) =
            (&t["Profession"], &t["Age"], &t["Health"], &t["Riches"])
        else {
            panic!()
        };
        let (Value::Long(most), Value::Long(least)) = (&t["UUIDMost"], &t["UUIDLeast"]) else {
            panic!()
        };
        assert!(uuids.insert((*most, *least)));
        rows.push(format!(
            "Villager {x:.1} {y:.1} {z:.1} {profession} {age} {health} {riches}"
        ));
    }
    rows.sort();
    rows
}
#[cfg(test)]
mod tests {
    use super::*;

    fn header(seed: i64, count: u32) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(MAGIC);
        data.extend_from_slice(&FORMAT.to_be_bytes());
        data.extend_from_slice(&[1, 1]);
        data.extend_from_slice(&seed.to_be_bytes());
        for value in [-2_i32, -3, 2, 2] {
            data.extend_from_slice(&value.to_be_bytes());
        }
        data.extend_from_slice(&count.to_be_bytes());
        data.extend_from_slice(&(RECORD_BYTES as u32).to_be_bytes());
        for value in ["default", "1.7.10", JAR_SHA1] {
            data.push(value.len() as u8);
            data.extend_from_slice(value.as_bytes());
        }
        data
    }

    #[test]
    fn rejects_empty_truncated_and_wrong_seed_dumps() {
        assert!(parse(&[], 1).is_err());
        assert!(parse(&header(1, 0), 1).unwrap_err().contains("no chunks"));
        assert!(parse(&header(1, 4), 1).is_err());
        assert!(parse(&header(2, 4), 1).unwrap_err().contains("seed"));
        let mut huge = header(1, i32::MAX as u32);
        huge[28..32].copy_from_slice(&i32::MAX.to_be_bytes());
        huge[32..36].copy_from_slice(&1_i32.to_be_bytes());
        assert!(parse(&huge, 1).unwrap_err().contains("truncated"));
        let mut valid = header(1, 4);
        for (cx, cz) in [(-2_i32, -3_i32), (-2, -2), (-1, -3), (-1, -2)] {
            valid.extend_from_slice(&cx.to_be_bytes());
            valid.extend_from_slice(&cz.to_be_bytes());
            valid.push(0);
            valid.resize(valid.len() + CELL_BYTES + BIOME_BYTES, 0);
        }
        assert!(parse(&valid, 1).is_ok());
        valid.push(0);
        assert!(parse(&valid, 1).unwrap_err().contains("trailing"));
    }
}
