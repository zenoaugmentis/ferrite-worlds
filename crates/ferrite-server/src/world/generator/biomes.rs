//! Vanilla 1.7.10's Overworld biomes, taken from the server jar by
//! `tools/ExtractBiomes1710.java` (`data/biomes-1.7.10.tsv`).

use std::sync::OnceLock;

const TABLE: &str = include_str!("../../../data/biomes-1.7.10.tsv");

/// The class a biome belongs to: what its terrain and decoration do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ocean,
    Plains,
    Desert,
    Hills,
    Forest,
    /// `BiomeGenForest$1`: birch forest M (birch trees only).
    ForestBirchM,
    /// `BiomeGenForest$2`: roofed forest M (decorates as its base).
    ForestM,
    Taiga,
    Swamp,
    River,
    Hell,
    End,
    Snow,
    Mushroom,
    Beach,
    Jungle,
    StoneBeach,
    Savanna,
    /// `BiomeGenSavanna$Mutated`.
    SavannaM,
    Mesa,
    /// `BiomeGenMutated`: a base biome with other heights.
    Mutated,
}

/// `BiomeGenBase.TempCategory`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Temperature {
    Ocean,
    Cold,
    Medium,
    Warm,
}

/// The decorator's counts (`BiomeDecorator`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decoration {
    pub waterlily: i32,
    pub trees: i32,
    pub flowers: i32,
    pub grass: i32,
    pub dead_bush: i32,
    pub mushrooms: i32,
    pub reeds: i32,
    pub cacti: i32,
    pub sand: i32,
    pub sand2: i32,
    pub clay: i32,
    pub big_mushrooms: i32,
    pub lakes: bool,
}

/// One vanilla biome.
#[derive(Clone, Debug, PartialEq)]
pub struct Biome {
    pub id: u8,
    pub name: &'static str,
    pub kind: Kind,
    /// The first ID of the same `getBiomeClass` (`isEqualTo`).
    pub same_as: u8,
    /// The base of a mutated biome.
    pub base: Option<u8>,
    /// Forest/taiga type, hills mode, snow spikes, jungle edge, sunflowers,
    /// mesa bryce * 2 + forest.
    pub variant: i32,
    pub min_height: f32,
    pub max_height: f32,
    pub temperature: f32,
    pub rainfall: f32,
    pub snow: bool,
    pub rain: bool,
    pub top: u16,
    pub top_meta: u8,
    pub filler: u16,
    pub temp: Temperature,
    pub decoration: Decoration,
    /// The first ID registered with the same object (161 is 160's).
    pub object: u8,
}

fn table() -> &'static [Option<Biome>] {
    static BIOMES: OnceLock<Vec<Option<Biome>>> = OnceLock::new();
    BIOMES.get_or_init(|| {
        let mut biomes = vec![None; 256];
        for line in TABLE.lines().skip(1).filter(|line| !line.is_empty()) {
            let f: Vec<&'static str> = line.split('\t').collect();
            let int = |index: usize| -> i32 { f[index].parse().expect("biome integer") };
            let float = |index: usize| -> f32 { f[index].parse().expect("biome float") };
            let flag = |index: usize| f[index] == "1";
            let id = int(0) as u8;
            biomes[usize::from(id)] = Some(Biome {
                id,
                name: f[1],
                kind: match f[2] {
                    "ocean" => Kind::Ocean,
                    "plains" => Kind::Plains,
                    "desert" => Kind::Desert,
                    "hills" => Kind::Hills,
                    "forest" => Kind::Forest,
                    "forest_birch_m" => Kind::ForestBirchM,
                    "forest_m" => Kind::ForestM,
                    "taiga" => Kind::Taiga,
                    "swamp" => Kind::Swamp,
                    "river" => Kind::River,
                    "hell" => Kind::Hell,
                    "end" => Kind::End,
                    "snow" => Kind::Snow,
                    "mushroom" => Kind::Mushroom,
                    "beach" => Kind::Beach,
                    "jungle" => Kind::Jungle,
                    "stone_beach" => Kind::StoneBeach,
                    "savanna" => Kind::Savanna,
                    "savanna_m" => Kind::SavannaM,
                    "mesa" => Kind::Mesa,
                    "mutated" => Kind::Mutated,
                    other => panic!("unknown biome kind {other}"),
                },
                same_as: int(3) as u8,
                base: f[4].parse::<u8>().ok(),
                variant: int(5),
                min_height: float(6),
                max_height: float(7),
                temperature: float(8),
                rainfall: float(9),
                snow: flag(10),
                rain: flag(11),
                top: int(12) as u16,
                top_meta: int(13) as u8,
                filler: int(14) as u16,
                temp: match f[15] {
                    "OCEAN" => Temperature::Ocean,
                    "COLD" => Temperature::Cold,
                    "MEDIUM" => Temperature::Medium,
                    "WARM" => Temperature::Warm,
                    other => panic!("unknown temperature {other}"),
                },
                decoration: Decoration {
                    waterlily: int(16),
                    trees: int(17),
                    flowers: int(18),
                    grass: int(19),
                    dead_bush: int(20),
                    mushrooms: int(21),
                    reeds: int(22),
                    cacti: int(23),
                    sand: int(24),
                    sand2: int(25),
                    clay: int(26),
                    big_mushrooms: int(27),
                    lakes: flag(28),
                },
                object: int(29) as u8,
            });
        }
        biomes
    })
}

/// `BiomeGenBase.getBiome`: `None` for an unused ID.
pub fn biome(id: i32) -> Option<&'static Biome> {
    usize::try_from(id)
        .ok()
        .and_then(|id| table().get(id))
        .and_then(Option::as_ref)
}

/// A biome that exists; the generator only makes those.
pub fn get(id: i32) -> &'static Biome {
    biome(id).unwrap_or_else(|| panic!("no biome {id}"))
}

pub const OCEAN: i32 = 0;
pub const PLAINS: i32 = 1;
pub const DESERT: i32 = 2;
pub const EXTREME_HILLS: i32 = 3;
pub const FOREST: i32 = 4;
pub const TAIGA: i32 = 5;
pub const SWAMPLAND: i32 = 6;
pub const RIVER: i32 = 7;
pub const FROZEN_OCEAN: i32 = 10;
pub const FROZEN_RIVER: i32 = 11;
pub const ICE_PLAINS: i32 = 12;
pub const ICE_MOUNTAINS: i32 = 13;
pub const MUSHROOM_ISLAND: i32 = 14;
pub const MUSHROOM_ISLAND_SHORE: i32 = 15;
pub const BEACH: i32 = 16;
pub const DESERT_HILLS: i32 = 17;
pub const FOREST_HILLS: i32 = 18;
pub const TAIGA_HILLS: i32 = 19;
pub const EXTREME_HILLS_EDGE: i32 = 20;
pub const JUNGLE: i32 = 21;
pub const JUNGLE_HILLS: i32 = 22;
pub const JUNGLE_EDGE: i32 = 23;
pub const DEEP_OCEAN: i32 = 24;
pub const STONE_BEACH: i32 = 25;
pub const COLD_BEACH: i32 = 26;
pub const BIRCH_FOREST: i32 = 27;
pub const BIRCH_FOREST_HILLS: i32 = 28;
pub const ROOFED_FOREST: i32 = 29;
pub const COLD_TAIGA: i32 = 30;
pub const COLD_TAIGA_HILLS: i32 = 31;
pub const MEGA_TAIGA: i32 = 32;
pub const MEGA_TAIGA_HILLS: i32 = 33;
pub const EXTREME_HILLS_PLUS: i32 = 34;
pub const SAVANNA: i32 = 35;
pub const SAVANNA_PLATEAU: i32 = 36;
pub const MESA: i32 = 37;
pub const MESA_PLATEAU_F: i32 = 38;
pub const MESA_PLATEAU: i32 = 39;

/// `BiomeGenBase.isEqualTo` by IDs, both existing.
pub fn same_class(a: i32, b: i32) -> bool {
    match (biome(a), biome(b)) {
        (Some(a), Some(b)) => a.same_as == b.same_as,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_holds_vanillas_biomes() {
        assert_eq!(table().iter().flatten().count(), 61);
        let plains = get(PLAINS);
        assert_eq!(
            (plains.min_height, plains.max_height, plains.temperature),
            (0.125, 0.05, 0.8)
        );
        assert_eq!(plains.decoration.trees, -999);
        assert_eq!(get(DESERT).top, 12);
        // Mutated biomes sit 128 above their base and compare equal to it.
        assert_eq!(get(130).base, Some(2));
        assert!(same_class(130, DESERT));
        assert!(same_class(JUNGLE_EDGE, 151));
        assert!(!same_class(PLAINS, FOREST));
        // Mega Spruce Taiga Hills is Mega Spruce Taiga's object.
        assert_eq!(get(161).object, 160);
        assert!(biome(40).is_none());
        assert!(biome(-1).is_none());
    }
}
