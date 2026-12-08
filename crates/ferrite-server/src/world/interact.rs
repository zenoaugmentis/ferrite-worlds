//! Vanilla 1.7.10 rules for breaking and placing blocks by hand (D10):
//! `ItemInWorldManager`, `ItemBlock.onItemUse` and the blocks' own
//! `onBlockPlaced`/`onBlockActivated`, for what the server supports.

use super::blocks::{self, BlockInfo};

/// Vanilla checks digging against `(eye − block centre)² > 36`, where the
/// eye is the feet + 1.5.
pub const DIG_REACH_SQ: f64 = 36.0;
/// Placing needs `(feet − block centre)² < 64`.
pub const PLACE_REACH_SQ: f64 = 64.0;
/// A finished dig is accepted early down to 70 % of the work.
pub const EARLY_FINISH: f32 = 0.7;

/// Vanilla keeps blocks within ±30 000 000 on x and z (`World.setBlock`).
pub const WORLD_LIMIT: i32 = 30_000_000;

/// Whether a block position from a packet can name a block at all.
pub fn in_world(x: i32, z: i32) -> bool {
    (-WORLD_LIMIT..WORLD_LIMIT).contains(&x) && (-WORLD_LIMIT..WORLD_LIMIT).contains(&z)
}

/// Block hit by a face: 0 down, 1 up, 2 north (−z), 3 south, 4 west (−x), 5 east;
/// other faces name the block itself. `None` past the `i32` range: the
/// coordinates come from the client.
pub fn offset(x: i32, y: i32, z: i32, face: u8) -> Option<(i32, i32, i32)> {
    Some(match face {
        0 => (x, y.checked_sub(1)?, z),
        1 => (x, y.checked_add(1)?, z),
        2 => (x, y, z.checked_sub(1)?),
        3 => (x, y, z.checked_add(1)?),
        4 => (x.checked_sub(1)?, y, z),
        5 => (x.checked_add(1)?, y, z),
        _ => (x, y, z),
    })
}

/// Share of a block broken per tick by an empty hand
/// (`Block.getPlayerRelativeBlockHardness`): 1/hardness/30 when the
/// material needs no tool, /100 otherwise; /5 with the eyes in water, /5
/// again off the ground. Unbreakable blocks give 0.
pub fn hand_dig_speed(info: &BlockInfo, on_ground: bool, eyes_in_water: bool) -> f32 {
    if info.hardness < 0.0 {
        return 0.0;
    }
    let mut speed = 1.0_f32;
    if eyes_in_water {
        speed /= 5.0;
    }
    if !on_ground {
        speed /= 5.0;
    }
    if info.hardness == 0.0 {
        return f32::INFINITY;
    }
    let per_tool = if info.tool_not_required { 30.0 } else { 100.0 };
    speed / info.hardness / per_tool
}

/// `onBlockActivated` returns true for this block when a player clicks it
/// with a block in hand (not sneaking): it opens, toggles or uses it, and
/// nothing is placed. Overrides that return false then (stairs, fences,
/// pistons, iron door, redstone ore, TNT without flint, cauldron and flower
/// pot with a plain block, an empty jukebox) are left out.
pub fn activates(id: u16, meta: u8) -> bool {
    match id {
        84 => meta != 0, // jukebox with a record
        23 | 25 | 26 | 54 | 58 | 61 | 62 | 64 | 69 | 77 | 92 | 93 | 94 | 96 | 107 | 116 | 117
        | 122 | 130 | 137 | 138 | 143 | 145 | 146 | 149 | 150 | 154 | 158 => true,
        _ => false,
    }
}

/// The block an item places and its metadata, for the items the server
/// supports: full blocks without a tile entity, gravity, orientation by the
/// player or support rules. Metadata follows the item class: plain
/// `ItemBlock` places 0, `ItemMultiTexture`/`ItemCloth` the damage,
/// `ItemLeaves` the damage | 4; logs, hay and the quartz pillar turn with
/// the clicked face (`onBlockPlaced`).
pub fn placed_block(item: i16, damage: i16, face: u8) -> Option<(u16, u8)> {
    let id = u16::try_from(item).ok()?;
    let damage = damage as u16 as u8 & 15;
    let pillar = |meta: u8| {
        meta | match face {
            2 | 3 => 8,
            4 | 5 => 4,
            _ => 0,
        }
    };
    let meta = match id {
        1 | 2 | 4 | 7 | 14 | 15 | 16 | 19 | 20 | 21 | 22 | 41 | 42 | 45 | 47 | 48 | 49 | 56
        | 57 | 73 | 79 | 80 | 82 | 87 | 88 | 89 | 103 | 110 | 112 | 121 | 123 | 129 | 133 | 152
        | 153 | 172 | 173 | 174 => 0,
        3 | 5 | 24 | 35 | 95 | 98 | 159 => damage,
        18 | 161 => damage | 4,
        17 | 162 => pillar(damage & 3),
        170 => pillar(0),
        155 if damage == 2 => match face {
            2 | 3 => 4,
            4 | 5 => 3,
            _ => 2,
        },
        155 => damage,
        _ => return None,
    };
    Some((id, meta))
}

/// Whether placing may replace this block (`Material.isReplaceable`).
/// Unknown (mod) blocks are kept.
pub fn replaceable(id: u16) -> bool {
    blocks::info(id).is_some_and(|info| info.replaceable)
}

/// `ItemBlock.onItemUse` places into the clicked block itself when it is
/// vine, tall grass, a dead bush or a snow layer of height 1.
pub fn places_into(id: u16, meta: u8) -> bool {
    matches!(id, 106 | 31 | 32) || (id == 78 && meta & 7 < 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dig_speeds_follow_vanilla() {
        let planks = blocks::info(5).unwrap();
        // 2.0 hardness by hand: 1/60 per tick, 60 ticks (the D10 capture
        // took 3.0 s); vanilla accepts the finish after 42.
        let speed = hand_dig_speed(planks, true, false);
        assert!((speed - 1.0 / 60.0).abs() < 1e-7);
        assert!(speed * 42.0 >= EARLY_FINISH && speed * 41.0 < EARLY_FINISH);
        // Stone needs a tool: 1/1.5/100.
        let stone = blocks::info(1).unwrap();
        assert!((hand_dig_speed(stone, true, false) - 1.0 / 150.0).abs() < 1e-7);
        assert!((hand_dig_speed(stone, false, true) - 1.0 / 3750.0).abs() < 1e-8);
        assert_eq!(hand_dig_speed(blocks::info(7).unwrap(), true, false), 0.0);
        assert!(hand_dig_speed(blocks::info(31).unwrap(), true, false) >= 1.0);
    }

    #[test]
    fn placement_metadata() {
        assert_eq!(placed_block(1, 0, 1), Some((1, 0)));
        assert_eq!(placed_block(1, 5, 1), Some((1, 0)));
        assert_eq!(placed_block(35, 14, 1), Some((35, 14)));
        assert_eq!(placed_block(18, 2, 1), Some((18, 6)));
        assert_eq!(placed_block(17, 1, 4), Some((17, 5)));
        assert_eq!(placed_block(17, 2, 3), Some((17, 10)));
        assert_eq!(placed_block(155, 2, 5), Some((155, 3)));
        assert_eq!(placed_block(12, 0, 1), None); // sand falls
        assert_eq!(placed_block(54, 0, 1), None); // chest: tile entity
        assert_eq!(placed_block(280, 0, 1), None); // stick
        assert_eq!(offset(0, 4, 0, 5), Some((1, 4, 0)));
        assert_eq!(offset(i32::MAX, 4, 0, 5), None);
        assert_eq!(offset(0, i32::MIN, 0, 0), None);
        assert_eq!(offset(0, 4, i32::MIN, 2), None);
        assert_eq!(
            offset(i32::MAX, 4, i32::MAX, 0),
            Some((i32::MAX, 3, i32::MAX))
        );
        assert!(in_world(29_999_999, -30_000_000) && !in_world(30_000_000, 0));
        assert!(activates(58, 0) && !activates(71, 0) && !activates(84, 0));
        assert!(replaceable(31) && replaceable(8) && !replaceable(1));
        assert!(places_into(31, 1) && places_into(78, 0) && !places_into(78, 1));
    }
}
