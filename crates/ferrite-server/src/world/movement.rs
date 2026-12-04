//! A player's movement as the vanilla 1.7.10 server checks it (D09):
//! `NetHandlerPlayServer.processPlayer` with `Entity.moveEntity` for
//! collisions and step-up, `updateFallState` for falls.
//!
//! The client is authoritative within limits:
//! - after a teleport the server ignores movement until the client echoes it;
//! - stance and coordinates out of range kick;
//! - the server replays the move with collisions and puts the player back
//!   when the client ends up more than 0.0625 blocks away horizontally
//!   ("moved wrongly"; vertical differences are ignored, as in vanilla) or
//!   inside a block it was not in before;
//! - more than 80 packets in the air without `allow-flight` kick.
//!
//! Ferrite loads chunks in the background (D07), so a block near the player
//! may not be available yet. Such a move is not trusted: the player goes back
//! to the last checked position, which keeps the fall distance unchanged.
//! The caller retries once the chunk is there.

use super::collision::{Aabb, BlockView, Unavailable, any_non_air, colliding_boxes, floor};

/// Vanilla's `stepHeight` for players.
const STEP_HEIGHT: f64 = 0.5;
/// Half-width of the shrink applied before the "inside a block" checks.
const SKIN: f64 = 0.0625;
/// Longest move checked, squared (10 blocks). Vanilla compares a move with
/// the server-side motion, which is zero without knockback, so its own
/// limit never fires; this one bounds the collision scan of one packet,
/// which runs on the shared tick. A vanilla client moves at most about
/// 4 blocks a tick (terminal falling speed 3.92).
const MAX_MOVE_SQ: f64 = 100.0;
/// Packets in the air before "Flying is not enabled on this server".
const MAX_FLOATING_PACKETS: u32 = 80;

pub const ILLEGAL_STANCE: &str = "Illegal stance";
pub const ILLEGAL_POSITION: &str = "Illegal position";
pub const FLYING_NOT_ENABLED: &str = "Flying is not enabled on this server";

/// One C→S Player packet (0x03–0x06).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MovePacket {
    /// Feet X, feet Y, stance (eye Y) and Z.
    pub position: Option<(f64, f64, f64, f64)>,
    pub look: Option<(f32, f32)>,
    pub on_ground: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    /// Creative mode: no "moved wrongly", no flying kick, no fall damage.
    pub creative: bool,
    /// `allow-flight` in server.properties.
    pub allow_flight: bool,
}

/// Who decides where the player is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// The player moves by itself and is checked.
    Walking,
    /// The player sits in or on something (a vehicle; an extension may take
    /// control, e.g. an aircraft): its position follows the mount, client
    /// positions are ignored and nothing is checked, as in vanilla.
    Riding,
}

/// A landing that ended a fall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fall {
    pub distance: f32,
    /// Vanilla's damage, `ceil(distance - 3)`, 0 when none. Health is not
    /// simulated before D14, so the caller only reports it.
    pub damage: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    /// Waiting for the client to confirm a teleport; nothing changed.
    Ignored,
    Accepted {
        fall: Option<Fall>,
    },
    /// Put the player back to [`Mover::position`] and wait for the echo.
    Corrected(Correction),
    Kick(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Correction {
    MovedWrongly,
    IntoBlock,
    MovedTooQuickly,
    /// A block the move needs is in a chunk that is not ready for this player.
    ChunkNotReady {
        x: i32,
        z: i32,
    },
}

#[derive(Clone, Debug)]
pub struct Mover {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub control: Control,
    on_ground: bool,
    fall_distance: f32,
    floating: u32,
    /// `!hasMoved`: a teleport the client has not confirmed yet.
    awaiting: bool,
    /// Server-side motion, which only knockback and explosions set (D14/D16).
    /// "Moved too quickly" compares against it, as vanilla does.
    motion: (f64, f64, f64),
}

impl Mover {
    /// A player just placed at `(x, y, z)`: the client must confirm first.
    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Self {
            x,
            y,
            z,
            yaw: 0.0,
            pitch: 0.0,
            control: Control::Walking,
            on_ground: false,
            fall_distance: 0.0,
            floating: 0,
            awaiting: true,
            motion: (0.0, 0.0, 0.0),
        }
    }

    pub fn awaiting_confirmation(&self) -> bool {
        self.awaiting
    }

    pub fn fall_distance(&self) -> f32 {
        self.fall_distance
    }

    pub fn on_ground(&self) -> bool {
        self.on_ground
    }

    /// Takes the ground state and fall distance a player file stored (D10).
    pub fn restore(&mut self, on_ground: bool, fall_distance: f32) {
        self.on_ground = on_ground;
        self.fall_distance = fall_distance;
    }

    /// `setPlayerLocation`: move the player; the client must confirm.
    pub fn teleport(&mut self, x: f64, y: f64, z: f64) {
        self.x = x;
        self.y = y;
        self.z = z;
        self.awaiting = true;
    }

    /// Handles one movement packet.
    pub fn process(&mut self, packet: &MovePacket, view: &impl BlockView, rules: Rules) -> Outcome {
        if self.awaiting {
            if let Some((x, y, _, z)) = packet.position {
                let dy = y - self.y;
                if x == self.x && dy * dy < 0.01 && z == self.z {
                    self.awaiting = false;
                }
            }
            if self.awaiting {
                return Outcome::Ignored;
            }
        }
        if self.control == Control::Riding {
            if let Some((yaw, pitch)) = packet.look {
                self.yaw = yaw;
                self.pitch = pitch;
            }
            self.on_ground = packet.on_ground;
            return Outcome::Accepted { fall: None };
        }
        let before = self.clone();
        match self.check(packet, view, rules) {
            Ok(outcome) => outcome,
            Err(Unavailable { x, z }) => {
                // Not trusted without the blocks: back to the checked state.
                *self = before;
                let standing = packet
                    .position
                    .is_none_or(|(x, y, _, z)| (x, y, z) == (self.x, self.y, self.z));
                if standing {
                    // Standing still (the client confirms its spawn before
                    // its chunk arrives) needs no blocks; only the look and
                    // the ground flag change, as vanilla takes both from
                    // every packet (D10: the flag sets the dig speed).
                    if let Some((yaw, pitch)) = packet.look {
                        self.yaw = yaw;
                        self.pitch = pitch;
                    }
                    self.on_ground = packet.on_ground;
                    return Outcome::Accepted { fall: None };
                }
                self.awaiting = true;
                Outcome::Corrected(Correction::ChunkNotReady {
                    x: x.div_euclid(16),
                    z: z.div_euclid(16),
                })
            }
        }
    }

    fn check(
        &mut self,
        packet: &MovePacket,
        view: &impl BlockView,
        rules: Rules,
    ) -> Result<Outcome, Unavailable> {
        let start_y = self.y;
        let (last_x, last_y, last_z) = (self.x, self.y, self.z);
        let (mut to_x, mut to_y, mut to_z) = (self.x, self.y, self.z);
        if let Some((x, y, stance, z)) = packet.position {
            // Vanilla's "no position" marker inside a position packet.
            if !(y == -999.0 && stance == -999.0) {
                let height = stance - y;
                if !(0.1..=1.65).contains(&height) {
                    return Ok(Outcome::Kick(ILLEGAL_STANCE));
                }
                if x.abs() > 3.2e7 || z.abs() > 3.2e7 {
                    return Ok(Outcome::Kick(ILLEGAL_POSITION));
                }
                (to_x, to_y, to_z) = (x, y, z);
            }
        }
        if let Some((yaw, pitch)) = packet.look {
            self.yaw = yaw;
            self.pitch = pitch;
        }
        let (dx, dy, dz) = (to_x - self.x, to_y - self.y, to_z - self.z);
        if dx * dx + dy * dy + dz * dz > MAX_MOVE_SQ {
            return Ok(self.correct(last_x, last_y, last_z, Correction::MovedTooQuickly));
        }
        // onUpdateEntity at the old position: water, lava and ladders.
        self.update_environment(view)?;

        let quick = (
            dx.abs().min(self.motion.0.abs()),
            dy.abs().min(self.motion.1.abs()),
            dz.abs().min(self.motion.2.abs()),
        );
        if quick.0 * quick.0 + quick.1 * quick.1 + quick.2 * quick.2 > 100.0 {
            return Ok(self.correct(last_x, last_y, last_z, Correction::MovedTooQuickly));
        }

        let here = Aabb::player(self.x, self.y, self.z);
        let free_before = colliding_boxes(view, &here.contract(SKIN, SKIN, SKIN))?;
        let (moved, move_lenient) = move_entity(view, here, self.on_ground, dx, dy, dz)?;
        self.on_ground = packet.on_ground;
        self.x = (moved.min_x + moved.max_x) / 2.0;
        self.y = moved.min_y;
        self.z = (moved.min_z + moved.max_z) / 2.0;
        self.collide_with_blocks(view, &moved)?;

        let (ex, ez) = (to_x - self.x, to_z - self.z);
        // Vanilla clears the Y difference unconditionally (`d5 > -0.5 || d5 < 0.5`).
        let moved_wrongly = ex * ex + ez * ez > 0.0625 && !rules.creative;
        // The replay sees only known boxes. A complex shape can stop the
        // client earlier than the replay, never let it further: going
        // further than the known boxes allow is wrong even then.
        // Checked per axis: a box limits an axis, and a diagonal move along
        // a wall keeps most of its length while crossing it.
        let overshoot = |claimed: f64, replayed: f64, wanted: f64| {
            (claimed - replayed) * wanted.signum() > 0.25
        };
        let past_known_boxes =
            (overshoot(to_x, self.x, dx) || overshoot(to_z, self.z, dz)) && !rules.creative;
        self.x = to_x;
        self.y = to_y;
        self.z = to_z;
        let there = colliding_boxes(
            view,
            &Aabb::player(to_x, to_y, to_z).contract(SKIN, SKIN, SKIN),
        )?;
        // A complex shape on the way makes the replay unreliable, so the
        // distance is not compared then; ending inside a known box is still
        // corrected.
        let lenient = move_lenient || free_before.lenient || there.lenient;
        if free_before.boxes.is_empty() {
            if moved_wrongly && (!lenient || past_known_boxes) {
                return Ok(self.correct(last_x, last_y, last_z, Correction::MovedWrongly));
            }
            if !there.boxes.is_empty() {
                return Ok(self.correct(last_x, last_y, last_z, Correction::IntoBlock));
            }
        }

        let below = Aabb::player(to_x, to_y, to_z)
            .expand(SKIN, SKIN, SKIN)
            .add_coord(0.0, -0.55, 0.0);
        if !rules.allow_flight && !rules.creative && !any_non_air(view, &below)? {
            if dy >= -0.03125 {
                self.floating += 1;
                if self.floating > MAX_FLOATING_PACKETS {
                    return Ok(Outcome::Kick(FLYING_NOT_ENABLED));
                }
            }
        } else {
            self.floating = 0;
        }
        self.on_ground = packet.on_ground;
        let fall = self.handle_falling(self.y - start_y, packet.on_ground, rules);
        Ok(Outcome::Accepted { fall })
    }

    fn correct(&mut self, x: f64, y: f64, z: f64, why: Correction) -> Outcome {
        self.teleport(x, y, z);
        Outcome::Corrected(why)
    }

    /// `Entity.updateFallState` as `EntityPlayerMP.handleFalling` calls it.
    fn handle_falling(&mut self, dy: f64, on_ground: bool, rules: Rules) -> Option<Fall> {
        if on_ground {
            if self.fall_distance > 0.0 {
                let distance = self.fall_distance;
                self.fall_distance = 0.0;
                // EntityLivingBase.fall: ceil(distance - 3); creative takes none.
                let damage = if rules.creative {
                    0
                } else {
                    ((distance - 3.0).ceil() as i32).max(0)
                };
                return Some(Fall { distance, damage });
            }
        } else if dy < 0.0 {
            self.fall_distance = (f64::from(self.fall_distance) - dy) as f32;
        }
        None
    }

    /// The parts of `onUpdateEntity` that reset the fall distance: water,
    /// lava (halves it) and ladders or vines at the feet.
    fn update_environment(&mut self, view: &impl BlockView) -> Result<(), Unavailable> {
        let body = Aabb::player(self.x, self.y, self.z);
        if in_water(
            view,
            &body.expand(0.0, -0.4, 0.0).contract(0.001, 0.001, 0.001),
        )? {
            self.fall_distance = 0.0;
        }
        if any_block(view, &body.expand(-0.1, -0.4, -0.1), &[10, 11])? {
            self.fall_distance *= 0.5;
        }
        let feet = (floor(self.x), floor(body.min_y), floor(self.z));
        // Above or below the world there is only air.
        if !(0..256).contains(&feet.1) {
            return Ok(());
        }
        let (id, _) = view.block(feet.0, feet.1, feet.2).ok_or(Unavailable {
            x: feet.0,
            z: feet.2,
        })?;
        if id == 65 || id == 106 {
            self.fall_distance = 0.0;
        }
        Ok(())
    }

    /// `doBlockCollisions` after a move: a web stops the fall.
    fn collide_with_blocks(
        &mut self,
        view: &impl BlockView,
        moved: &Aabb,
    ) -> Result<(), Unavailable> {
        if any_block(view, &moved.contract(0.001, 0.001, 0.001), &[30])? {
            self.fall_distance = 0.0;
        }
        Ok(())
    }
}

/// `Entity.moveEntity` for a player: collide along Y, X, Z, then try to step
/// up by 0.5 and keep whichever covers more horizontal distance.
fn move_entity(
    view: &impl BlockView,
    start: Aabb,
    on_ground: bool,
    dx0: f64,
    dy0: f64,
    dz0: f64,
) -> Result<(Aabb, bool), Unavailable> {
    let found = colliding_boxes(view, &start.add_coord(dx0, dy0, dz0))?;
    let mut lenient = found.lenient;
    let (mut dx, mut dy, mut dz) = (dx0, dy0, dz0);
    let mut moved = start;
    for b in &found.boxes {
        dy = b.y_offset(&moved, dy);
    }
    moved = moved.offset(0.0, dy, 0.0);
    let may_step = on_ground || (dy0 != dy && dy0 < 0.0);
    for b in &found.boxes {
        dx = b.x_offset(&moved, dx);
    }
    moved = moved.offset(dx, 0.0, 0.0);
    for b in &found.boxes {
        dz = b.z_offset(&moved, dz);
    }
    moved = moved.offset(0.0, 0.0, dz);

    if may_step && (dx0 != dx || dz0 != dz) {
        let (flat_x, flat_z, flat) = (dx, dz, moved);
        let step = colliding_boxes(view, &start.add_coord(dx0, STEP_HEIGHT, dz0))?;
        lenient |= step.lenient;
        let (mut sx, mut sy, mut sz) = (dx0, STEP_HEIGHT, dz0);
        let mut stepped = start;
        for b in &step.boxes {
            sy = b.y_offset(&stepped, sy);
        }
        stepped = stepped.offset(0.0, sy, 0.0);
        for b in &step.boxes {
            sx = b.x_offset(&stepped, sx);
        }
        stepped = stepped.offset(sx, 0.0, 0.0);
        for b in &step.boxes {
            sz = b.z_offset(&stepped, sz);
        }
        stepped = stepped.offset(0.0, 0.0, sz);
        let mut down = -STEP_HEIGHT;
        for b in &step.boxes {
            down = b.y_offset(&stepped, down);
        }
        stepped = stepped.offset(0.0, down, 0.0);
        moved = if flat_x * flat_x + flat_z * flat_z >= sx * sx + sz * sz {
            flat
        } else {
            stepped
        };
    }
    Ok((moved, lenient))
}

fn any_block(view: &impl BlockView, area: &Aabb, ids: &[u16]) -> Result<bool, Unavailable> {
    for x in floor(area.min_x)..floor(area.max_x + 1.0) {
        for z in floor(area.min_z)..floor(area.max_z + 1.0) {
            for y in floor(area.min_y)..floor(area.max_y + 1.0) {
                if !(0..256).contains(&y) {
                    continue;
                }
                let (id, _) = view.block(x, y, z).ok_or(Unavailable { x, z })?;
                if ids.contains(&id) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// `World.handleMaterialAcceleration` for water: a water block whose surface
/// is at or below the top of the scanned range.
fn in_water(view: &impl BlockView, area: &Aabb) -> Result<bool, Unavailable> {
    let top = floor(area.max_y + 1.0);
    for x in floor(area.min_x)..floor(area.max_x + 1.0) {
        for z in floor(area.min_z)..floor(area.max_z + 1.0) {
            for y in floor(area.min_y)..top {
                if !(0..256).contains(&y) {
                    continue;
                }
                let (id, meta) = view.block(x, y, z).ok_or(Unavailable { x, z })?;
                if id == 8 || id == 9 {
                    let level = if meta >= 8 { 0 } else { meta };
                    let surface = f64::from((y + 1) as f32 - f32::from(level + 1) / 9.0);
                    if f64::from(top) >= surface {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::collision::tests::TestWorld;

    const SURVIVAL: Rules = Rules {
        creative: false,
        allow_flight: false,
    };

    fn at(x: f64, y: f64, z: f64, on_ground: bool) -> MovePacket {
        MovePacket {
            position: Some((x, y, y + 1.62, z)),
            look: None,
            on_ground,
        }
    }

    fn confirmed(x: f64, y: f64, z: f64, world: &TestWorld) -> Mover {
        let mut mover = Mover::new(x, y, z);
        assert_eq!(
            mover.process(&at(x, y, z, true), world, SURVIVAL),
            Outcome::Accepted { fall: None }
        );
        mover
    }

    #[test]
    fn movement_waits_for_the_teleport_echo() {
        let world = TestWorld::default();
        let mut mover = Mover::new(0.5, 4.0, 0.5);
        assert_eq!(
            mover.process(&at(3.5, 4.0, 0.5, true), &world, SURVIVAL),
            Outcome::Ignored
        );
        assert!(mover.awaiting_confirmation());
        mover.process(&at(0.5, 4.05, 0.5, true), &world, SURVIVAL);
        assert!(!mover.awaiting_confirmation());
    }

    #[test]
    fn walking_into_a_wall_is_corrected_and_stopping_at_it_is_not() {
        // S09: stone at (467, 4, -551); the player stops at x = 466.7.
        let mut world = TestWorld::default();
        world.set(467, 4, -551, 1, 0);
        let mut mover = confirmed(466.5, 4.0, -550.5, &world);
        let stop = 466.69999998807907;
        assert_eq!(
            mover.process(&at(stop, 4.0, -550.5, true), &world, SURVIVAL),
            Outcome::Accepted { fall: None }
        );
        assert_eq!(
            mover.process(&at(467.5, 4.0, -550.5, true), &world, SURVIVAL),
            Outcome::Corrected(Correction::MovedWrongly)
        );
        assert_eq!((mover.x, mover.y), (stop, 4.0));
    }

    #[test]
    fn stepping_onto_a_half_block_is_accepted() {
        let mut world = TestWorld::default();
        world.set(1, 4, 0, 44, 0);
        let mut mover = confirmed(0.5, 4.0, 0.5, &world);
        assert_eq!(
            mover.process(&at(1.2, 4.5, 0.5, true), &world, SURVIVAL),
            Outcome::Accepted { fall: None }
        );
    }

    #[test]
    fn falls_deal_vanilla_damage() {
        // S09: 3, 4 and 8 blocks gave 0, 1 and 5 damage.
        for (height, damage) in [(3.0, 0), (4.0, 1), (8.0, 5)] {
            let world = TestWorld::default();
            let mut mover = confirmed(0.5, 4.0 + height, 0.5, &world);
            let mut y = 4.0 + height;
            let mut fall = None;
            while fall.is_none() {
                y = (y - 0.5_f64).max(4.0);
                if let Outcome::Accepted { fall: landed } =
                    mover.process(&at(0.5, y, 0.5, y == 4.0), &world, SURVIVAL)
                {
                    fall = landed;
                }
            }
            let fall = fall.unwrap();
            assert_eq!(fall.damage, damage, "{height}: {fall:?}");
        }
    }

    #[test]
    fn missing_chunk_keeps_the_last_position_and_fall_distance() {
        let mut world = TestWorld::default();
        let mut mover = confirmed(15.5, 10.0, 0.5, &world);
        mover.process(&at(15.5, 9.0, 0.5, false), &world, SURVIVAL);
        let fallen = mover.fall_distance();
        world.missing_chunks.push((1, 0));
        assert_eq!(
            mover.process(&at(15.9, 8.0, 0.5, false), &world, SURVIVAL),
            Outcome::Corrected(Correction::ChunkNotReady { x: 1, z: 0 })
        );
        assert_eq!((mover.x, mover.y), (15.5, 9.0));
        assert_eq!(mover.fall_distance(), fallen);
        assert!(mover.awaiting_confirmation());
    }

    #[test]
    fn standing_still_needs_no_chunk() {
        let mut world = TestWorld::default();
        world.missing_chunks.push((0, 0));
        let mut mover = Mover::new(0.5, 4.0, 0.5);
        assert_eq!(
            mover.process(&at(0.5, 4.0, 0.5, true), &world, SURVIVAL),
            Outcome::Accepted { fall: None }
        );
        assert!(!mover.awaiting_confirmation());
        // The ground flag is taken even so (D10: digging speed uses it).
        assert!(mover.on_ground());
    }

    #[test]
    fn floating_kicks_without_allow_flight() {
        let world = TestWorld::default();
        let mut mover = confirmed(0.5, 20.0, 0.5, &world);
        let mut last = Outcome::Ignored;
        for _ in 0..81 {
            last = mover.process(&at(0.5, 20.0, 0.5, false), &world, SURVIVAL);
        }
        assert_eq!(last, Outcome::Kick(FLYING_NOT_ENABLED));
        let flying = Rules {
            allow_flight: true,
            ..SURVIVAL
        };
        let mut mover = confirmed(0.5, 20.0, 0.5, &world);
        for _ in 0..200 {
            assert!(matches!(
                mover.process(&at(0.5, 20.0, 0.5, false), &world, flying),
                Outcome::Accepted { .. }
            ));
        }
    }

    #[test]
    fn illegal_stance_and_riding() {
        let world = TestWorld::default();
        let mut mover = confirmed(0.5, 4.0, 0.5, &world);
        let tall = MovePacket {
            position: Some((0.5, 4.0, 6.0, 0.5)),
            look: None,
            on_ground: true,
        };
        assert_eq!(
            mover.process(&tall, &world, SURVIVAL),
            Outcome::Kick(ILLEGAL_STANCE)
        );
        // A rider is not checked: positions follow the mount.
        let mut rider = confirmed(0.5, 4.0, 0.5, &world);
        rider.control = Control::Riding;
        assert_eq!(
            rider.process(&tall, &world, SURVIVAL),
            Outcome::Accepted { fall: None }
        );
        assert_eq!((rider.x, rider.y), (0.5, 4.0));
    }

    #[test]
    fn stairs_nearby_do_not_let_a_player_into_a_wall() {
        let mut world = TestWorld::default();
        world.set(2, 4, 0, 1, 0); // stone wall
        world.set(2, 4, 1, 1, 0);
        world.set(1, 4, 1, 53, 0); // stairs the player brushes against
        let mut mover = confirmed(1.2, 4.0, 0.9, &world);
        // Ending inside the stone beside the stairs is refused.
        assert!(matches!(
            mover.process(&at(2.5, 4.0, 0.9, true), &world, SURVIVAL),
            Outcome::Corrected(Correction::MovedWrongly | Correction::IntoBlock)
        ));
        assert_eq!((mover.x, mover.z), (1.2, 0.9));
    }

    #[test]
    fn stairs_on_the_way_do_not_let_a_player_through_a_wall() {
        // Review case: the move touches stairs and ends behind the wall.
        let mut world = TestWorld::default();
        world.set(2, 4, 0, 1, 0);
        world.set(2, 4, 1, 1, 0);
        world.set(1, 4, 1, 53, 0);
        let mut mover = confirmed(1.2, 4.0, 0.9, &world);
        assert_eq!(
            mover.process(&at(3.5, 4.0, 0.9, true), &world, SURVIVAL),
            Outcome::Corrected(Correction::MovedWrongly)
        );
        assert_eq!((mover.x, mover.z), (1.2, 0.9));
        // Diagonal, mostly along the wall: 9 blocks along z, 1.8 across the
        // wall. The total lengths differ by 0.18 only (9.18 against 9.00).
        let mut mover = confirmed(1.6, 4.0, 0.9, &world);
        assert_eq!(
            mover.process(&at(3.4, 4.0, 9.9, true), &world, SURVIVAL),
            Outcome::Corrected(Correction::MovedWrongly)
        );
        // Stopped short by the stairs' own shape: trusted.
        let mut mover = confirmed(0.5, 4.0, 1.5, &world);
        assert!(matches!(
            mover.process(&at(0.69, 4.0, 1.5, true), &world, SURVIVAL),
            Outcome::Accepted { .. }
        ));
    }

    #[test]
    fn above_the_world_is_air() {
        let world = TestWorld::default();
        let mut mover = confirmed(0.5, 256.5, 0.5, &world);
        assert!(matches!(
            mover.process(&at(0.5, 256.0, 0.5, false), &world, SURVIVAL),
            Outcome::Accepted { .. }
        ));
        assert!(matches!(
            mover.process(&at(0.5, 255.2, 0.5, false), &world, SURVIVAL),
            Outcome::Accepted { .. }
        ));
    }

    #[test]
    fn long_moves_are_refused_before_any_block_is_read() {
        // Every chunk missing: a block read would give ChunkNotReady.
        let mut world = TestWorld::default();
        let mut mover = confirmed(0.5, 4.0, 0.5, &world);
        world
            .missing_chunks
            .extend((-1..=70).flat_map(|x| (-1..=1).map(move |z| (x, z))));
        assert_eq!(
            mover.process(&at(1000.5, 4.0, 0.5, true), &world, SURVIVAL),
            Outcome::Corrected(Correction::MovedTooQuickly)
        );
        assert_eq!((mover.x, mover.y, mover.z), (0.5, 4.0, 0.5));
        // A fast fall (terminal speed 3.92 per tick) is still checked.
        let world = TestWorld::default();
        let mut mover = confirmed(0.5, 40.0, 0.5, &world);
        assert!(matches!(
            mover.process(&at(0.5, 36.08, 0.5, false), &world, SURVIVAL),
            Outcome::Accepted { .. }
        ));
    }

    #[test]
    fn lenient_blocks_trust_the_client() {
        let mut world = TestWorld::default();
        world.set(1, 4, 0, 53, 0); // stairs, not modelled
        let mut mover = confirmed(0.5, 4.0, 0.5, &world);
        assert_eq!(
            mover.process(&at(1.5, 4.5, 0.5, true), &world, SURVIVAL),
            Outcome::Accepted { fall: None }
        );
    }
}
