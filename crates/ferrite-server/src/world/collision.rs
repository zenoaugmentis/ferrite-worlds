//! Block collision as vanilla 1.7.10 computes it for moving entities (D09).
//!
//! [`Aabb`] follows `AxisAlignedBB` (strict intersection, the per-axis
//! offsets `moveEntity` uses). [`colliding_boxes`] follows
//! `World.getCollidingBoundingBoxes` for blocks: it visits the blocks under
//! the query box, one block lower for fences, and collects every block box
//! that intersects it.
//!
//! Shapes are exact for full cubes and the simple blocks (slabs, snow,
//! carpet, soul sand, cactus, cake, chests, beds, ladders, fence gates,
//! anvils, cauldrons, hoppers and so on). Blocks whose shape depends on
//! neighbours in a way not modelled here (stairs, fences, walls, panes,
//! doors, trapdoors, skulls, cocoa, piston heads, web) and IDs unknown to
//! 1.7.10 are *lenient*: they add no box, and the result says so, so the
//! caller can trust the client instead of correcting it.

/// A block as the collision code sees it: ID and metadata, or `None` when
/// the block is not available (its chunk is not loaded or not yet sent).
pub trait BlockView {
    fn block(&self, x: i32, y: i32, z: i32) -> Option<(u16, u8)>;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min_x: f64,
    pub min_y: f64,
    pub min_z: f64,
    pub max_x: f64,
    pub max_y: f64,
    pub max_z: f64,
}

impl Aabb {
    pub const fn new(
        min_x: f64,
        min_y: f64,
        min_z: f64,
        max_x: f64,
        max_y: f64,
        max_z: f64,
    ) -> Self {
        Self {
            min_x,
            min_y,
            min_z,
            max_x,
            max_y,
            max_z,
        }
    }

    /// The box of a player whose feet are at `(x, y, z)`: 0.6 wide, 1.8 high.
    pub fn player(x: f64, y: f64, z: f64) -> Self {
        // Vanilla stores width and height as floats.
        let half = f64::from(0.6_f32 / 2.0);
        let height = f64::from(1.8_f32);
        Self::new(x - half, y, z - half, x + half, y + height, z + half)
    }

    pub fn offset(self, dx: f64, dy: f64, dz: f64) -> Self {
        Self::new(
            self.min_x + dx,
            self.min_y + dy,
            self.min_z + dz,
            self.max_x + dx,
            self.max_y + dy,
            self.max_z + dz,
        )
    }

    /// `addCoord`: grows the box in the direction of the movement.
    pub fn add_coord(self, dx: f64, dy: f64, dz: f64) -> Self {
        let mut b = self;
        if dx < 0.0 {
            b.min_x += dx;
        } else if dx > 0.0 {
            b.max_x += dx;
        }
        if dy < 0.0 {
            b.min_y += dy;
        } else if dy > 0.0 {
            b.max_y += dy;
        }
        if dz < 0.0 {
            b.min_z += dz;
        } else if dz > 0.0 {
            b.max_z += dz;
        }
        b
    }

    pub fn expand(self, dx: f64, dy: f64, dz: f64) -> Self {
        Self::new(
            self.min_x - dx,
            self.min_y - dy,
            self.min_z - dz,
            self.max_x + dx,
            self.max_y + dy,
            self.max_z + dz,
        )
    }

    pub fn contract(self, dx: f64, dy: f64, dz: f64) -> Self {
        self.expand(-dx, -dy, -dz)
    }

    pub fn intersects(&self, other: &Aabb) -> bool {
        other.max_x > self.min_x
            && other.min_x < self.max_x
            && other.max_y > self.min_y
            && other.min_y < self.max_y
            && other.max_z > self.min_z
            && other.min_z < self.max_z
    }

    /// How far `moving` can go along X by `dx` before touching this box.
    pub fn x_offset(&self, moving: &Aabb, mut dx: f64) -> f64 {
        if moving.max_y > self.min_y
            && moving.min_y < self.max_y
            && moving.max_z > self.min_z
            && moving.min_z < self.max_z
        {
            if dx > 0.0 && moving.max_x <= self.min_x {
                dx = dx.min(self.min_x - moving.max_x);
            }
            if dx < 0.0 && moving.min_x >= self.max_x {
                dx = dx.max(self.max_x - moving.min_x);
            }
        }
        dx
    }

    pub fn y_offset(&self, moving: &Aabb, mut dy: f64) -> f64 {
        if moving.max_x > self.min_x
            && moving.min_x < self.max_x
            && moving.max_z > self.min_z
            && moving.min_z < self.max_z
        {
            if dy > 0.0 && moving.max_y <= self.min_y {
                dy = dy.min(self.min_y - moving.max_y);
            }
            if dy < 0.0 && moving.min_y >= self.max_y {
                dy = dy.max(self.max_y - moving.min_y);
            }
        }
        dy
    }

    pub fn z_offset(&self, moving: &Aabb, mut dz: f64) -> f64 {
        if moving.max_x > self.min_x
            && moving.min_x < self.max_x
            && moving.max_y > self.min_y
            && moving.min_y < self.max_y
        {
            if dz > 0.0 && moving.max_z <= self.min_z {
                dz = dz.min(self.min_z - moving.max_z);
            }
            if dz < 0.0 && moving.min_z >= self.max_z {
                dz = dz.max(self.max_z - moving.min_z);
            }
        }
        dz
    }
}

/// Boxes found under a query box.
#[derive(Debug, Default)]
pub struct Collision {
    pub boxes: Vec<Aabb>,
    /// A block of a shape this module does not model lies under the query.
    pub lenient: bool,
}

/// A block under the query is not available.
#[derive(Debug, PartialEq, Eq)]
pub struct Unavailable {
    pub x: i32,
    pub z: i32,
}

/// Block boxes intersecting `query`, as `getCollidingBoundingBoxes` collects
/// them (blocks only; there are no entities yet).
pub fn colliding_boxes(view: &impl BlockView, query: &Aabb) -> Result<Collision, Unavailable> {
    let mut found = Collision::default();
    let (x0, x1) = (floor(query.min_x), floor(query.max_x + 1.0));
    let (y0, y1) = (floor(query.min_y) - 1, floor(query.max_y + 1.0));
    let (z0, z1) = (floor(query.min_z), floor(query.max_z + 1.0));
    for x in x0..x1 {
        for z in z0..z1 {
            for y in y0..y1 {
                // Vanilla reads air outside 0..256 without touching chunks.
                if !(0..256).contains(&y) {
                    continue;
                }
                let (id, meta) = view.block(x, y, z).ok_or(Unavailable { x, z })?;
                match shape(view, x, y, z, id, meta) {
                    Shape::Empty => {}
                    // Only a complex block the query actually reaches counts
                    // (its whole cell; fences and walls stand 1.5 high).
                    Shape::Lenient => {
                        let height = if matches!(id, 85 | 113 | 139) {
                            1.5
                        } else {
                            1.0
                        };
                        let cell = Aabb::new(0.0, 0.0, 0.0, 1.0, height, 1.0).offset(
                            f64::from(x),
                            f64::from(y),
                            f64::from(z),
                        );
                        if cell.intersects(query) {
                            found.lenient = true;
                        }
                    }
                    Shape::Boxes(boxes) => {
                        for b in boxes {
                            let b = b.offset(f64::from(x), f64::from(y), f64::from(z));
                            if b.intersects(query) {
                                found.boxes.push(b);
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(found)
}

/// `World.checkBlockCollision`: whether any block under the box is not air
/// (any material, liquids and plants included).
pub fn any_non_air(view: &impl BlockView, query: &Aabb) -> Result<bool, Unavailable> {
    let mut x0 = floor(query.min_x);
    let mut y0 = floor(query.min_y);
    let mut z0 = floor(query.min_z);
    if query.min_x < 0.0 {
        x0 -= 1;
    }
    if query.min_y < 0.0 {
        y0 -= 1;
    }
    if query.min_z < 0.0 {
        z0 -= 1;
    }
    let (x1, y1, z1) = (
        floor(query.max_x + 1.0),
        floor(query.max_y + 1.0),
        floor(query.max_z + 1.0),
    );
    for x in x0..x1 {
        for z in z0..z1 {
            for y in y0..y1 {
                if !(0..256).contains(&y) {
                    continue;
                }
                let (id, _) = view.block(x, y, z).ok_or(Unavailable { x, z })?;
                if id != 0 {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

pub fn floor(value: f64) -> i32 {
    value.floor() as i32
}

/// Collision shape of one block, in block-local coordinates.
#[derive(Debug, PartialEq)]
pub enum Shape {
    Empty,
    Boxes(Vec<Aabb>),
    Lenient,
}

const FULL: Aabb = Aabb::new(0.0, 0.0, 0.0, 1.0, 1.0, 1.0);

/// No collision box: air, plants, liquids, fire, portals, circuits (rails,
/// torches, redstone, levers, buttons, pressure plates, tripwire), signs, vine.
const NO_BOX: &[u16] = &[
    0, 6, 8, 9, 10, 11, 27, 28, 31, 32, 37, 38, 39, 40, 50, 51, 55, 59, 63, 66, 68, 69, 70, 72, 75,
    76, 77, 83, 90, 104, 105, 106, 115, 119, 131, 132, 141, 142, 143, 147, 148, 157, 175,
];

/// Shapes this module does not model exactly.
const LENIENT: &[u16] = &[
    30, // web: slows movement instead of blocking it
    34, 36, // piston head, moving piston
    53, 67, 108, 109, 114, 128, 134, 135, 136, 156, 163, 164, // stairs
    64, 71, // doors
    85, 113, 139, // fences, cobblestone wall
    96,  // trapdoor
    101, 102, 160, // iron bars, glass panes
    127, // cocoa
    144, // skull
];

fn boxes(list: &[(f64, f64, f64, f64, f64, f64)]) -> Shape {
    Shape::Boxes(
        list.iter()
            .map(|&(a, b, c, d, e, f)| Aabb::new(a, b, c, d, e, f))
            .collect(),
    )
}

/// The collision shape of a block, as `getCollisionBoundingBoxFromPool` /
/// `addCollisionBoxesToList` of 1.7.10 give it.
pub fn shape(view: &impl BlockView, x: i32, y: i32, z: i32, id: u16, meta: u8) -> Shape {
    if NO_BOX.contains(&id) {
        return Shape::Empty;
    }
    if LENIENT.contains(&id) || id > 175 {
        return Shape::Lenient;
    }
    const W: f64 = 0.0625; // one pixel
    match id {
        26 => boxes(&[(0.0, 0.0, 0.0, 1.0, 0.5625, 1.0)]), // bed
        44 | 126 => {
            // slabs: the top half when bit 8 is set
            if meta & 8 != 0 {
                boxes(&[(0.0, 0.5, 0.0, 1.0, 1.0, 1.0)])
            } else {
                boxes(&[(0.0, 0.0, 0.0, 1.0, 0.5, 1.0)])
            }
        }
        54 | 146 => chest(view, x, y, z, id),
        130 => boxes(&[(W, 0.0, W, 1.0 - W, 0.875, 1.0 - W)]), // ender chest
        65 => match meta {
            // ladder against a wall
            2 => boxes(&[(0.0, 0.0, 0.875, 1.0, 1.0, 1.0)]),
            3 => boxes(&[(0.0, 0.0, 0.0, 1.0, 1.0, 0.125)]),
            4 => boxes(&[(0.875, 0.0, 0.0, 1.0, 1.0, 1.0)]),
            5 => boxes(&[(0.0, 0.0, 0.0, 0.125, 1.0, 1.0)]),
            _ => Shape::Lenient,
        },
        78 => {
            // snow layer: (meta & 7) eighths, a flat plane at layer 0
            let height = f64::from(meta & 7) * 0.125;
            boxes(&[(0.0, 0.0, 0.0, 1.0, height, 1.0)])
        }
        81 => boxes(&[(W, 0.0, W, 1.0 - W, 1.0 - W, 1.0 - W)]), // cactus
        88 => boxes(&[(0.0, 0.0, 0.0, 1.0, 0.875, 1.0)]),       // soul sand
        92 => {
            // cake: bites eat from the west side; the box is one pixel lower
            let min_x = (1.0 + f64::from(meta) * 2.0) / 16.0;
            boxes(&[(min_x, 0.0, W, 1.0 - W, 0.5 - W, 1.0 - W)])
        }
        93 | 94 | 149 | 150 => boxes(&[(0.0, 0.0, 0.0, 1.0, 0.125, 1.0)]), // repeater, comparator
        107 => {
            // fence gate: no box when open, 1.5 high when closed
            if meta & 4 != 0 {
                Shape::Empty
            } else if meta & 3 == 0 || meta & 3 == 2 {
                boxes(&[(0.0, 0.0, 0.375, 1.0, 1.5, 0.625)])
            } else {
                boxes(&[(0.375, 0.0, 0.0, 0.625, 1.5, 1.0)])
            }
        }
        111 => boxes(&[(0.0, 0.0, 0.0, 1.0, 0.015625, 1.0)]), // lily pad
        116 => boxes(&[(0.0, 0.0, 0.0, 1.0, 0.75, 1.0)]),     // enchanting table
        117 => boxes(&[
            // brewing stand: rod and base
            (0.4375, 0.0, 0.4375, 0.5625, 0.875, 0.5625),
            (0.0, 0.0, 0.0, 1.0, 0.125, 1.0),
        ]),
        118 => boxes(&[
            // cauldron: floor and four walls
            (0.0, 0.0, 0.0, 1.0, 0.3125, 1.0),
            (0.0, 0.0, 0.0, 0.125, 1.0, 1.0),
            (0.0, 0.0, 0.0, 1.0, 1.0, 0.125),
            (0.875, 0.0, 0.0, 1.0, 1.0, 1.0),
            (0.0, 0.0, 0.875, 1.0, 1.0, 1.0),
        ]),
        120 => {
            // end portal frame, plus the eye when inserted
            if meta & 4 != 0 {
                boxes(&[
                    (0.0, 0.0, 0.0, 1.0, 0.8125, 1.0),
                    (0.3125, 0.8125, 0.3125, 0.6875, 1.0, 0.6875),
                ])
            } else {
                boxes(&[(0.0, 0.0, 0.0, 1.0, 0.8125, 1.0)])
            }
        }
        122 => boxes(&[(W, 0.0, W, 1.0 - W, 1.0, 1.0 - W)]), // dragon egg
        140 => boxes(&[(0.3125, 0.0, 0.3125, 0.6875, 0.375, 0.6875)]), // flower pot
        145 => {
            // anvil: long side along the facing
            if meta & 3 == 1 || meta & 3 == 3 {
                boxes(&[(0.0, 0.0, 0.125, 1.0, 1.0, 0.875)])
            } else {
                boxes(&[(0.125, 0.0, 0.0, 0.875, 1.0, 1.0)])
            }
        }
        151 => boxes(&[(0.0, 0.0, 0.0, 1.0, 0.375, 1.0)]), // daylight sensor
        154 => boxes(&[
            // hopper: bowl and four walls
            (0.0, 0.0, 0.0, 1.0, 0.625, 1.0),
            (0.0, 0.0, 0.0, 0.125, 1.0, 1.0),
            (0.0, 0.0, 0.0, 1.0, 1.0, 0.125),
            (0.875, 0.0, 0.0, 1.0, 1.0, 1.0),
            (0.0, 0.0, 0.875, 1.0, 1.0, 1.0),
        ]),
        171 => boxes(&[(0.0, 0.0, 0.0, 1.0, 0.0, 1.0)]), // carpet: a flat plane
        29 | 33 if meta & 8 != 0 => {
            // extended piston base: the head side is a quarter shorter
            match meta & 7 {
                0 => boxes(&[(0.0, 0.25, 0.0, 1.0, 1.0, 1.0)]),
                1 => boxes(&[(0.0, 0.0, 0.0, 1.0, 0.75, 1.0)]),
                2 => boxes(&[(0.0, 0.0, 0.25, 1.0, 1.0, 1.0)]),
                3 => boxes(&[(0.0, 0.0, 0.0, 1.0, 1.0, 0.75)]),
                4 => boxes(&[(0.25, 0.0, 0.0, 1.0, 1.0, 1.0)]),
                5 => boxes(&[(0.0, 0.0, 0.0, 0.75, 1.0, 1.0)]),
                _ => Shape::Lenient,
            }
        }
        _ => Shape::Boxes(vec![FULL]),
    }
}

/// Chest bounds join the first chest of the same kind found to the north,
/// south, west or east (`BlockChest.setBlockBoundsBasedOnState`).
fn chest(view: &impl BlockView, x: i32, y: i32, z: i32, id: u16) -> Shape {
    const W: f64 = 0.0625;
    let same = |dx: i32, dz: i32| view.block(x + dx, y, z + dz).is_some_and(|(n, _)| n == id);
    let (mut min_x, mut min_z, mut max_x, mut max_z) = (W, W, 1.0 - W, 1.0 - W);
    if same(0, -1) {
        min_z = 0.0;
    } else if same(0, 1) {
        max_z = 1.0;
    } else if same(-1, 0) {
        min_x = 0.0;
    } else if same(1, 0) {
        max_x = 1.0;
    }
    boxes(&[(min_x, 0.0, min_z, max_x, 0.875, max_z)])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A world of explicit blocks over a stone floor at y = 3; columns
    /// listed in `missing` are unavailable.
    #[derive(Default)]
    pub struct TestWorld {
        pub blocks: HashMap<(i32, i32, i32), (u16, u8)>,
        pub missing_chunks: Vec<(i32, i32)>,
    }

    impl TestWorld {
        pub fn set(&mut self, x: i32, y: i32, z: i32, id: u16, meta: u8) {
            self.blocks.insert((x, y, z), (id, meta));
        }
    }

    impl BlockView for TestWorld {
        fn block(&self, x: i32, y: i32, z: i32) -> Option<(u16, u8)> {
            if !(0..256).contains(&y) {
                return None; // as Chunk::block
            }
            if self
                .missing_chunks
                .contains(&(x.div_euclid(16), z.div_euclid(16)))
            {
                return None;
            }
            Some(self.blocks.get(&(x, y, z)).copied().unwrap_or(if y <= 3 {
                (1, 0)
            } else {
                (0, 0)
            }))
        }
    }

    #[test]
    fn offsets_stop_at_a_box() {
        let wall = FULL.offset(2.0, 4.0, 0.0);
        let player = Aabb::player(0.5, 4.0, 0.5);
        assert!((wall.x_offset(&player, 5.0) - 1.2).abs() < 1e-6);
        assert_eq!(wall.x_offset(&player, -5.0), -5.0);
        // Not overlapping on Y: no effect.
        assert_eq!(FULL.offset(2.0, 9.0, 0.0).x_offset(&player, 5.0), 5.0);
        let floor = FULL.offset(0.0, 3.0, 0.0);
        assert_eq!(floor.y_offset(&player, -1.0), 0.0);
    }

    #[test]
    fn colliding_boxes_include_fence_height_and_flag_lenient_shapes() {
        let mut world = TestWorld::default();
        world.set(1, 4, 0, 107, 0); // closed gate, 1.5 high
        world.set(0, 5, 1, 53, 0); // stairs
        let query = Aabb::player(0.5, 5.2, 0.5).expand(0.6, 0.0, 0.6);
        let found = colliding_boxes(&world, &query).unwrap();
        assert!(found.lenient);
        // A complex block next to the query but not reached by it is not.
        world.set(0, 5, 1, 0, 0);
        world.set(0, 5, 2, 53, 0);
        assert!(!colliding_boxes(&world, &query).unwrap().lenient);
        assert!(found.boxes.iter().any(|b| b.max_y == 5.5));
        world.missing_chunks.push((-1, 0));
        assert_eq!(
            colliding_boxes(&world, &Aabb::player(0.1, 4.0, 0.5)).unwrap_err(),
            Unavailable { x: -1, z: 0 }
        );
    }

    #[test]
    fn simple_shapes() {
        let world = TestWorld::default();
        let top = |id, meta| match shape(&world, 0, 4, 0, id, meta) {
            Shape::Boxes(b) => b.iter().map(|b| b.max_y).fold(0.0, f64::max),
            other => panic!("{id}:{meta} {other:?}"),
        };
        assert_eq!(top(1, 0), 1.0);
        assert_eq!(top(44, 0), 0.5);
        assert_eq!(top(44, 8), 1.0);
        assert_eq!(top(88, 0), 0.875);
        assert_eq!(top(78, 3), 0.375);
        assert_eq!(top(171, 0), 0.0);
        assert_eq!(top(92, 0), 0.4375);
        assert_eq!(shape(&world, 0, 4, 0, 31, 1), Shape::Empty);
        assert_eq!(shape(&world, 0, 4, 0, 67, 0), Shape::Lenient);
        assert_eq!(shape(&world, 0, 4, 0, 4000, 0), Shape::Lenient);
        assert_eq!(shape(&world, 0, 4, 0, 107, 4), Shape::Empty);
    }

    #[test]
    fn double_chest_joins_its_neighbour() {
        let mut world = TestWorld::default();
        world.set(1, 4, 0, 54, 0);
        let Shape::Boxes(b) = shape(&world, 0, 4, 0, 54, 0) else {
            panic!()
        };
        assert_eq!((b[0].min_x, b[0].max_x), (0.0625, 1.0));
        assert_eq!(b[0].min_z, 0.0625);
    }
}
