//! Vanilla 1.7.10 block properties, taken from the server jar by
//! `tools/ExtractBlocks1710.java` (`data/blocks-1.7.10.tsv`).

use std::sync::OnceLock;

const TABLE: &str = include_str!("../../data/blocks-1.7.10.tsv");

/// Properties of one vanilla block ID.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockInfo {
    /// Hardness; negative means unbreakable (bedrock).
    pub hardness: f32,
    /// Light opacity, 0..=255; 255 for opaque cubes.
    pub opacity: u8,
    /// Light the block emits, 0..=15.
    pub light: u8,
    /// The material can be harvested by hand (`Material.isToolNotRequired`).
    pub tool_not_required: bool,
    /// The material may be replaced by placing a block (`isReplaceable`).
    pub replaceable: bool,
    pub solid: bool,
    pub liquid: bool,
    pub opaque_cube: bool,
    /// Has a tile entity (`isBlockContainer`).
    pub container: bool,
    /// Overrides `onBlockActivated` (it may still return false).
    pub activatable: bool,
    /// Has an item form.
    pub item: bool,
    /// Ticks randomly (`getTickRandomly`), D13.
    pub random_tick: bool,
    /// The other block `Block.isEqualTo` takes for this one (the on and
    /// off forms of repeaters, comparators and redstone torches).
    pub same_as: Option<u16>,
}

type Table = (Vec<Option<BlockInfo>>, Vec<(&'static str, u16)>);

fn table() -> &'static [Option<BlockInfo>] {
    &tables().0
}

fn tables() -> &'static Table {
    static BLOCKS: OnceLock<Table> = OnceLock::new();
    BLOCKS.get_or_init(|| {
        let mut blocks = vec![None; 256];
        let mut names = Vec::new();
        for line in TABLE.lines().skip(1).filter(|line| !line.is_empty()) {
            let fields: Vec<&str> = line.split('\t').collect();
            let id: usize = fields[0].parse().expect("block id");
            let flag = |index: usize| fields[index] == "1";
            names.push((fields[1], id as u16));
            if id >= blocks.len() {
                blocks.resize(id + 1, None);
            }
            blocks[id] = Some(BlockInfo {
                hardness: fields[2].parse().expect("hardness"),
                opacity: fields[3].parse().expect("opacity"),
                light: fields[4].parse().expect("light"),
                tool_not_required: flag(5),
                replaceable: flag(6),
                solid: flag(7),
                liquid: flag(8),
                opaque_cube: flag(9),
                container: flag(10),
                activatable: flag(11),
                item: flag(12),
                random_tick: flag(13),
                same_as: fields[14].parse().ok(),
            });
        }
        (blocks, names)
    })
}

/// The ID of a vanilla block name, with or without `minecraft:`.
pub fn id_by_name(name: &str) -> Option<u16> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    tables()
        .1
        .iter()
        .find(|(known, _)| known.strip_prefix("minecraft:") == Some(name))
        .map(|&(_, id)| id)
}

/// Properties of a vanilla block; `None` for IDs vanilla does not register.
pub fn info(id: u16) -> Option<&'static BlockInfo> {
    table().get(usize::from(id)).and_then(Option::as_ref)
}

/// Light opacity; unknown IDs count as opaque.
pub fn opacity(id: u16) -> u8 {
    info(id).map_or(255, |info| info.opacity)
}

pub fn light(id: u16) -> u8 {
    info(id).map_or(0, |info| info.light)
}

/// Whether random ticks pick this block (`Block.getTickRandomly`).
pub fn ticks_randomly(id: u16) -> bool {
    info(id).is_some_and(|info| info.random_tick)
}

/// `Block.isEqualTo`: the same block, or its other form. IDs vanilla does
/// not register are air there.
pub fn same_block(a: u16, b: u16) -> bool {
    let known = |id| if info(id).is_some() { id } else { 0 };
    let (a, b) = (known(a), known(b));
    a == b || info(a).is_some_and(|info| info.same_as == Some(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_matches_known_vanilla_values() {
        let stone = info(1).unwrap();
        assert_eq!(stone.hardness, 1.5);
        assert_eq!(stone.opacity, 255);
        assert!(!stone.tool_not_required);
        assert_eq!(info(7).unwrap().hardness, -1.0);
        assert_eq!(info(49).unwrap().hardness, 50.0);
        assert_eq!(opacity(20), 0); // glass
        assert_eq!(opacity(18), 1); // leaves
        assert_eq!(opacity(9), 3); // water
        assert_eq!(light(89), 15); // glowstone
        assert!(info(5).unwrap().tool_not_required);
        assert!(info(31).unwrap().replaceable); // tall grass
        assert!(info(58).unwrap().activatable);
        assert!(info(0).is_some() && info(176).is_none());
        assert_eq!(opacity(4000), 255);
        assert_eq!(id_by_name("minecraft:planks"), Some(5));
        assert_eq!(id_by_name("stone"), Some(1));
        assert_eq!(id_by_name("nope"), None);
        assert!(ticks_randomly(2) && ticks_randomly(8) && ticks_randomly(11));
        assert!(!ticks_randomly(1) && !ticks_randomly(9) && !ticks_randomly(3));
        assert!(same_block(93, 94) && same_block(76, 75) && same_block(5, 5));
        assert!(!same_block(8, 9) && same_block(0, 300));
    }
}
