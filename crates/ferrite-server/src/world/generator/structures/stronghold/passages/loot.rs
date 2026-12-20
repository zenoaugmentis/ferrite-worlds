use super::{Bounds, Columns, JavaRandom, Piece, transform};
use crate::world::generator::dungeons::{LootEntry, chest_facing, enchant_book, roll_inventory};

pub(super) fn chest(
    p: Piece,
    c: &mut Columns,
    r: &mut JavaRandom,
    clip: Bounds,
    [u, v, w]: [i32; 3],
) {
    let (x, z) = transform(&p, u, w);
    let y = p.bounds.min_y + v;
    if p.id == "SHCC" && !clip.contains(x, y, z) {
        return;
    }
    let book = enchant_book(r);
    let picks = if p.id == "SHCC" {
        2 + r.next_int_below(2)
    } else {
        1 + r.next_int_below(4)
    };
    if !clip.contains(x, y, z) || c.block(x, y, z).0 == 54 {
        return;
    }
    let loot: &[LootEntry] = match p.id {
        "SHCC" => &[
            (368, 0, 1, 1, 10),
            (264, 0, 1, 3, 3),
            (265, 0, 1, 5, 10),
            (266, 0, 1, 3, 5),
            (331, 0, 4, 9, 5),
            (297, 0, 1, 3, 15),
            (260, 0, 1, 3, 15),
            (257, 0, 1, 1, 5),
            (267, 0, 1, 1, 5),
            (307, 0, 1, 1, 5),
            (306, 0, 1, 1, 5),
            (308, 0, 1, 1, 5),
            (309, 0, 1, 1, 5),
            (322, 0, 1, 1, 1),
            (329, 0, 1, 1, 1),
            (417, 0, 1, 1, 1),
            (418, 0, 1, 1, 1),
            (419, 0, 1, 1, 1),
            (403, 0, 1, 1, 1),
        ],
        "SHRC" => &[
            (265, 0, 1, 5, 10),
            (266, 0, 1, 3, 5),
            (331, 0, 4, 9, 5),
            (263, 0, 3, 8, 10),
            (297, 0, 1, 3, 15),
            (260, 0, 1, 3, 15),
            (257, 0, 1, 1, 1),
            (403, 0, 1, 1, 1),
        ],
        "SHLi" => &[
            (340, 0, 1, 3, 20),
            (339, 0, 2, 7, 20),
            (395, 0, 1, 1, 1),
            (345, 0, 1, 1, 1),
            (403, 0, 1, 5, 2),
        ],
        _ => return,
    };
    let facing = chest_facing(c, x, y, z);
    c.set(x, y, z, 54, facing);
    let items = roll_inventory(r, &book, picks, loot);
    c.store_tile(x, y, z, "Chest", [("Items", fastnbt::Value::List(items))]);
}
