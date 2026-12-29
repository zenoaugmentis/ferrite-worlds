//! `WorldGenDungeons` (`asd`).
//!
//! A failed room returns after the two size draws, so later ores keep their
//! random. A room that is placed always draws the chest attempts and the
//! spawner id. Chest loot draws preserve the random stream for the mob
//! selection and later ore veins. Later picks overwrite earlier stacks in the same slot.

use super::lakes::{Columns, is_air, is_solid};
use crate::world::random::JavaRandom;

const COBBLE: u16 = 4;
const MOSSY: u16 = 48;
const CHEST: u16 = 54;

/// One dungeon attempt. False when the shell is not solid or the opening
/// count is outside 1..=5.
pub fn dungeon(columns: &mut Columns, random: &mut JavaRandom, x: i32, y: i32, z: i32) -> bool {
    let height = 3;
    let half_x = random.next_int_below(2) + 2;
    let half_z = random.next_int_below(2) + 2;
    let mut openings = 0i32;
    let mut ix = x - half_x - 1;
    while ix <= x + half_x + 1 {
        let mut iy = y - 1;
        while iy <= y + height + 1 {
            let mut iz = z - half_z - 1;
            while iz <= z + half_z + 1 {
                let id = columns.block(ix, iy, iz).0;
                if (iy == y - 1 || iy == y + height + 1) && !is_solid(id) {
                    return false;
                }
                let on_wall = ix == x - half_x - 1
                    || ix == x + half_x + 1
                    || iz == z - half_z - 1
                    || iz == z + half_z + 1;
                if on_wall && iy == y && is_air(id) && is_air(columns.block(ix, iy + 1, iz).0) {
                    openings += 1;
                }
                iz += 1;
            }
            iy += 1;
        }
        ix += 1;
    }
    if !(1..=5).contains(&openings) {
        return false;
    }
    let mut ix = x - half_x - 1;
    while ix <= x + half_x + 1 {
        let mut iy = y + height;
        while iy >= y - 1 {
            let mut iz = z - half_z - 1;
            while iz <= z + half_z + 1 {
                let edge = ix == x - half_x - 1
                    || iy == y - 1
                    || iz == z - half_z - 1
                    || ix == x + half_x + 1
                    || iy == y + height + 1
                    || iz == z + half_z + 1;
                if edge {
                    if iy >= 0 && !is_solid(columns.block(ix, iy - 1, iz).0) {
                        columns.set(ix, iy, iz, 0, 0);
                    } else if is_solid(columns.block(ix, iy, iz).0) {
                        // `nextInt(4) == 0` falls through to cobble; the other
                        // three draws are mossy cobblestone.
                        let id = if iy == y - 1 && random.next_int_below(4) != 0 {
                            MOSSY
                        } else {
                            COBBLE
                        };
                        columns.set(ix, iy, iz, id, 0);
                    }
                } else {
                    columns.set(ix, iy, iz, 0, 0);
                }
                iz += 1;
            }
            iy -= 1;
        }
        ix += 1;
    }
    for _ in 0..2 {
        for _ in 0..3 {
            let cx = x + random.next_int_below(half_x * 2 + 1) - half_x;
            let cz = z + random.next_int_below(half_z * 2 + 1) - half_z;
            if !is_air(columns.block(cx, y, cz).0) {
                continue;
            }
            let walls = i32::from(is_solid(columns.block(cx - 1, y, cz).0))
                + i32::from(is_solid(columns.block(cx + 1, y, cz).0))
                + i32::from(is_solid(columns.block(cx, y, cz - 1).0))
                + i32::from(is_solid(columns.block(cx, y, cz + 1).0));
            if walls != 1 {
                continue;
            }
            columns.set(cx, y, cz, CHEST, 0);
            let facing = chest_facing(columns, cx, y, cz);
            columns.set(cx, y, cz, CHEST, facing);
            // The book is rolled before the tile entity is fetched, and the
            // eight picks run because that entity exists on a vanilla chunk.
            let book = enchant_book(random);
            let items = fill_chest(random, &book);
            columns.store_tile(cx, y, cz, "Chest", [("Items", fastnbt::Value::List(items))]);
            break;
        }
    }
    let mob = ["Skeleton", "Zombie", "Zombie", "Spider"][random.next_int_below(4) as usize];
    columns.spawner(x, y, z, mob);
    true
}

/// `BlockChest.onBlockAdded` for the single chest made by a dungeon.
pub(super) fn chest_facing(columns: &mut Columns, x: i32, y: i32, z: i32) -> u8 {
    let north = opaque(columns.block(x, y, z - 1).0);
    let south = opaque(columns.block(x, y, z + 1).0);
    let west = opaque(columns.block(x - 1, y, z).0);
    let east = opaque(columns.block(x + 1, y, z).0);
    if west && !east {
        5
    } else if east && !west {
        4
    } else if north && !south {
        3
    } else if south && !north {
        2
    } else {
        3
    }
}

fn opaque(id: u16) -> bool {
    crate::world::blocks::info(id).is_some_and(|info| info.opaque_cube)
}

/// `ItemEnchantedBook` via `EnchantmentHelper.addRandomEnchantment` on a book
/// (enchantability 1). Return the power and selected enchantment IDs.
pub(super) fn enchant_book(random: &mut JavaRandom) -> (i32, Vec<i32>) {
    let enchantability = 1;
    let halved = enchantability / 2;
    let enchantability =
        1 + random.next_int_below(halved / 2 + 1) + random.next_int_below(halved / 2 + 1);
    let mut level = enchantability + 30;
    let bonus = random.next_float() + random.next_float() - 1.0;
    level = (level as f32 * (1.0 + bonus * 0.15) + 0.5) as i32;
    if level < 1 {
        level = 1;
    }
    let mut map = EnchantMap::possible(level);
    let Some(first) = map.pick(random) else {
        return (level, Vec::new());
    };
    let mut chosen = vec![first];
    let mut power = level;
    loop {
        if random.next_int_below(50) > power {
            break;
        }
        map.drop_conflicts(&chosen);
        if let Some(extra) = map.pick(random) {
            chosen.push(extra);
        }
        power /= 2;
    }
    (level, chosen)
}

/// Picks with replacement. Each item in this table fits a single stack.
fn fill_chest(random: &mut JavaRandom, book: &(i32, Vec<i32>)) -> Vec<fastnbt::Value> {
    // item ID, damage, minimum count, maximum count, weight
    const LOOT: [LootEntry; 16] = [
        (329, 0, 1, 1, 10),
        (265, 0, 1, 4, 10),
        (297, 0, 1, 1, 10),
        (296, 0, 1, 4, 10),
        (289, 0, 1, 4, 10),
        (287, 0, 1, 4, 10),
        (325, 0, 1, 1, 10),
        (322, 0, 1, 1, 1),
        (331, 0, 1, 4, 10),
        (2256, 0, 1, 1, 10),
        (2257, 0, 1, 1, 10),
        (421, 0, 1, 1, 10),
        (418, 0, 1, 1, 2),
        (417, 0, 1, 1, 5),
        (419, 0, 1, 1, 1),
        (403, 0, 1, 1, 1),
    ];
    roll_inventory(random, book, 8, &LOOT)
}

// Item ID, damage, minimum count, maximum count and weight.
pub(super) type LootEntry = (i16, i16, i32, i32, i32);

pub(super) fn roll_inventory(
    random: &mut JavaRandom,
    book: &(i32, Vec<i32>),
    picks: i32,
    loot: &[LootEntry],
) -> Vec<fastnbt::Value> {
    use fastnbt::Value;
    let total = loot.iter().map(|entry| entry.4).sum();
    let mut slots = std::collections::BTreeMap::new();
    for _ in 0..picks {
        let mut roll = random.next_int_below(total);
        let &(id, damage, min, max, _) = loot
            .iter()
            .find(|entry| {
                roll -= entry.4;
                roll < 0
            })
            .expect("positive loot weights");
        let count = min + random.next_int_below(max - min + 1);
        if id == 403 {
            for _ in 0..count {
                let slot = random.next_int_below(27);
                slots.insert(slot, (id, damage, 1));
            }
        } else {
            let slot = random.next_int_below(27);
            slots.insert(slot, (id, damage, count));
        }
    }
    slots
        .into_iter()
        .map(|(slot, (id, damage, count))| {
            let mut item = std::collections::HashMap::from([
                ("Slot".into(), Value::Byte(slot as i8)),
                ("id".into(), Value::Short(id)),
                ("Damage".into(), Value::Short(damage)),
                ("Count".into(), Value::Byte(count as i8)),
            ]);
            if id == 403 {
                let stored = book
                    .1
                    .iter()
                    .map(|&key| {
                        let enchant = enchants().iter().find(|e| e.id == key).unwrap();
                        let level = enchant_level(enchant, book.0).unwrap();
                        Value::Compound(std::collections::HashMap::from([
                            ("id".into(), Value::Short(key as i16)),
                            ("lvl".into(), Value::Short(level)),
                        ]))
                    })
                    .collect();
                item.insert(
                    "tag".into(),
                    Value::Compound(std::collections::HashMap::from([(
                        "StoredEnchantments".into(),
                        Value::List(stored),
                    )])),
                );
            }
            Value::Compound(item)
        })
        .collect()
}

/// Java 8 `HashMap<Integer, EnchantmentData>` iteration, chaining only.
/// Dungeon books insert at most the enchantment table, which stays under the
/// treeify threshold.
struct EnchantMap {
    table: Vec<Option<usize>>,
    nodes: Vec<Node>,
    size: usize,
}

struct Node {
    hash: u32,
    key: i32,
    next: Option<usize>,
}

/// `id, weight, max level, min enchantability, max enchantability` per level.
struct Enchant {
    id: i32,
    weight: i32,
    max_level: i32,
    min: &'static [i32],
    max: &'static [i32],
}

fn enchants() -> &'static [Enchant] {
    static TABLE: &[Enchant] = &[
        Enchant {
            id: 0,
            weight: 10,
            max_level: 4,
            min: &[1, 12, 23, 34],
            max: &[21, 32, 43, 54],
        },
        Enchant {
            id: 1,
            weight: 5,
            max_level: 4,
            min: &[10, 18, 26, 34],
            max: &[22, 30, 38, 46],
        },
        Enchant {
            id: 2,
            weight: 5,
            max_level: 4,
            min: &[5, 11, 17, 23],
            max: &[15, 21, 27, 33],
        },
        Enchant {
            id: 3,
            weight: 2,
            max_level: 4,
            min: &[5, 13, 21, 29],
            max: &[17, 25, 33, 41],
        },
        Enchant {
            id: 4,
            weight: 5,
            max_level: 4,
            min: &[3, 9, 15, 21],
            max: &[18, 24, 30, 36],
        },
        Enchant {
            id: 5,
            weight: 2,
            max_level: 3,
            min: &[10, 20, 30],
            max: &[40, 50, 60],
        },
        Enchant {
            id: 6,
            weight: 2,
            max_level: 1,
            min: &[1],
            max: &[41],
        },
        Enchant {
            id: 7,
            weight: 1,
            max_level: 3,
            min: &[10, 30, 50],
            max: &[61, 71, 81],
        },
        Enchant {
            id: 16,
            weight: 10,
            max_level: 5,
            min: &[1, 12, 23, 34, 45],
            max: &[21, 32, 43, 54, 65],
        },
        Enchant {
            id: 17,
            weight: 5,
            max_level: 5,
            min: &[5, 13, 21, 29, 37],
            max: &[25, 33, 41, 49, 57],
        },
        Enchant {
            id: 18,
            weight: 5,
            max_level: 5,
            min: &[5, 13, 21, 29, 37],
            max: &[25, 33, 41, 49, 57],
        },
        Enchant {
            id: 19,
            weight: 5,
            max_level: 2,
            min: &[5, 25],
            max: &[61, 71],
        },
        Enchant {
            id: 20,
            weight: 2,
            max_level: 2,
            min: &[10, 30],
            max: &[61, 71],
        },
        Enchant {
            id: 21,
            weight: 2,
            max_level: 3,
            min: &[15, 24, 33],
            max: &[61, 71, 81],
        },
        Enchant {
            id: 32,
            weight: 10,
            max_level: 5,
            min: &[1, 11, 21, 31, 41],
            max: &[61, 71, 81, 91, 101],
        },
        Enchant {
            id: 33,
            weight: 1,
            max_level: 1,
            min: &[15],
            max: &[61],
        },
        Enchant {
            id: 34,
            weight: 5,
            max_level: 3,
            min: &[5, 13, 21],
            max: &[61, 71, 81],
        },
        Enchant {
            id: 35,
            weight: 2,
            max_level: 3,
            min: &[15, 24, 33],
            max: &[61, 71, 81],
        },
        Enchant {
            id: 48,
            weight: 10,
            max_level: 5,
            min: &[1, 11, 21, 31, 41],
            max: &[16, 26, 36, 46, 56],
        },
        Enchant {
            id: 49,
            weight: 2,
            max_level: 2,
            min: &[12, 32],
            max: &[37, 57],
        },
        Enchant {
            id: 50,
            weight: 2,
            max_level: 1,
            min: &[20],
            max: &[50],
        },
        Enchant {
            id: 51,
            weight: 1,
            max_level: 1,
            min: &[20],
            max: &[50],
        },
        Enchant {
            id: 61,
            weight: 2,
            max_level: 3,
            min: &[15, 24, 33],
            max: &[61, 71, 81],
        },
        Enchant {
            id: 62,
            weight: 2,
            max_level: 3,
            min: &[15, 24, 33],
            max: &[61, 71, 81],
        },
    ];
    TABLE
}

/// Levels are tried from 1 upward. The first level that does not fit stops
/// the enchantment, even when a higher level would have fit.
fn enchant_level(enchant: &Enchant, power: i32) -> Option<i16> {
    (0..enchant.max_level as usize)
        .rev()
        .find(|&i| (enchant.min[i]..=enchant.max[i]).contains(&power))
        .map(|i| (i + 1) as i16)
}

/// `chosen.canApplyTogether(candidate)` is false. The same enchantment rejects
/// itself (`this != other` is the default). The other pairs are the overrides
/// measured from the 1.7.10 jar, in the direction `chosen` rejects `candidate`.
fn rejects(chosen: i32, candidate: i32) -> bool {
    const PAIRS: [(i32, i32); 22] = [
        (0, 1),
        (0, 3),
        (0, 4),
        (1, 0),
        (1, 3),
        (1, 4),
        (3, 0),
        (3, 1),
        (3, 4),
        (4, 0),
        (4, 1),
        (4, 3),
        (16, 17),
        (16, 18),
        (17, 16),
        (17, 18),
        (18, 16),
        (18, 17),
        (21, 33),
        (33, 35),
        (35, 33),
        (61, 33),
    ];
    chosen == candidate || PAIRS.contains(&(chosen, candidate))
}

fn weight_of(id: i32) -> i32 {
    enchants()
        .iter()
        .find(|enchant| enchant.id == id)
        .map(|enchant| enchant.weight)
        .unwrap_or(0)
}

impl EnchantMap {
    fn possible(power: i32) -> Self {
        let mut map = Self {
            table: vec![None; 16],
            nodes: Vec::new(),
            size: 0,
        };
        for enchant in enchants() {
            if enchant_level(enchant, power).is_some() {
                map.insert(enchant.id);
            }
        }
        map
    }

    fn hash(key: i32) -> u32 {
        let hash = key as u32;
        hash ^ (hash >> 16)
    }

    fn insert(&mut self, key: i32) {
        let hash = Self::hash(key);
        let index = (hash as usize) & (self.table.len() - 1);
        let mut at = self.table[index];
        let mut tail = None;
        let mut chain = 0;
        while let Some(node) = at {
            if self.nodes[node].key == key {
                return;
            }
            tail = Some(node);
            at = self.nodes[node].next;
            chain += 1;
        }
        let node = self.nodes.len();
        self.nodes.push(Node {
            hash,
            key,
            next: None,
        });
        if let Some(tail) = tail {
            self.nodes[tail].next = Some(node);
        } else {
            self.table[index] = Some(node);
        }
        self.size += 1;
        let _ = chain;
        if self.size > self.table.len() * 3 / 4 {
            self.resize();
        }
    }

    /// Java 8 `HashMap.resize`: split each bin into low (`hash & oldCap == 0`)
    /// and high, keeping chain order. Bins stay linked lists; a dungeon book
    /// never reaches the treeify threshold (capacity stays 32).
    fn resize(&mut self) {
        let new_cap = self.table.len() * 2;
        let old = std::mem::replace(&mut self.table, vec![None; new_cap]);
        let old_cap = old.len();
        for head in old.into_iter().flatten() {
            let mut node = Some(head);
            let mut low_head: Option<usize> = None;
            let mut low_tail: Option<usize> = None;
            let mut high_head: Option<usize> = None;
            let mut high_tail: Option<usize> = None;
            while let Some(at) = node {
                let next = self.nodes[at].next;
                self.nodes[at].next = None;
                if self.nodes[at].hash & (old_cap as u32) == 0 {
                    if let Some(tail) = low_tail {
                        self.nodes[tail].next = Some(at);
                    } else {
                        low_head = Some(at);
                    }
                    low_tail = Some(at);
                } else if let Some(tail) = high_tail {
                    self.nodes[tail].next = Some(at);
                    high_tail = Some(at);
                } else {
                    high_head = Some(at);
                    high_tail = Some(at);
                }
                node = next;
            }
            let bin = (self.nodes[head].hash as usize) & (old_cap - 1);
            if low_tail.is_some() {
                self.table[bin] = low_head;
            }
            if high_tail.is_some() {
                self.table[bin + old_cap] = high_head;
            }
        }
    }

    fn values(&self) -> Vec<i32> {
        let mut keys = Vec::new();
        for head in &self.table {
            let mut node = *head;
            while let Some(at) = node {
                keys.push(self.nodes[at].key);
                node = self.nodes[at].next;
            }
        }
        keys
    }

    fn pick(&mut self, random: &mut JavaRandom) -> Option<i32> {
        let keys = self.values();
        if keys.is_empty() {
            return None;
        }
        let total: i32 = keys.iter().map(|&id| weight_of(id)).sum();
        if total <= 0 {
            return None;
        }
        let mut roll = random.next_int_below(total);
        for id in keys {
            roll -= weight_of(id);
            if roll < 0 {
                return Some(id);
            }
        }
        None
    }

    fn drop_conflicts(&mut self, chosen: &[i32]) {
        let keys = self.values();
        for key in keys {
            if chosen.iter().any(|&have| rejects(have, key)) {
                self.remove(key);
            }
        }
    }

    fn remove(&mut self, key: i32) {
        let index = (Self::hash(key) as usize) & (self.table.len() - 1);
        let mut node = self.table[index];
        let mut prev: Option<usize> = None;
        while let Some(at) = node {
            if self.nodes[at].key == key {
                let next = self.nodes[at].next;
                if let Some(prev) = prev {
                    self.nodes[prev].next = next;
                } else {
                    self.table[index] = next;
                }
                self.size -= 1;
                return;
            }
            prev = Some(at);
            node = self.nodes[at].next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::EnchantMap;

    fn order(keys: &[i32]) -> Vec<i32> {
        let mut map = EnchantMap {
            table: vec![None; 16],
            nodes: Vec::new(),
            size: 0,
        };
        for &key in keys {
            map.insert(key);
        }
        map.values()
    }

    /// `tools/DumpMap1710.java` on the bundled Java 8. The full list crosses
    /// the resize from 16 to 32, and the order is not insertion order.
    #[test]
    fn enchant_map_matches_java8_hashmap() {
        let all = [
            0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 18, 19, 20, 21, 32, 33, 34, 35, 48, 49, 50, 51, 61, 62,
        ];
        assert_eq!(
            order(&all),
            vec![
                0, 32, 1, 33, 2, 34, 3, 35, 4, 5, 6, 7, 16, 48, 17, 49, 18, 50, 19, 51, 20, 21, 61,
                62
            ]
        );
        assert_eq!(
            order(&all[..13]),
            vec![0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 18, 19, 20]
        );
        assert_eq!(
            order(&all[..20]),
            vec![
                0, 32, 1, 33, 2, 34, 3, 35, 4, 5, 6, 7, 16, 48, 17, 49, 18, 19, 20, 21
            ]
        );
    }
}
