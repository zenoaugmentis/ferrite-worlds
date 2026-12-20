//! `MapGenCaves` and `MapGenRavine`: tunnels carved into a chunk's terrain
//! from every chunk within 8, each seeded by its own coordinates.
//!
//! As in vanilla, the carving index starts one block above the height it
//! tests, so a tunnel removes the block above each cell it covers; lava fills
//! below y 10 of the tested height.

use std::sync::OnceLock;

use super::terrain::{DIRT, FLOWING_LAVA, FLOWING_WATER, GRASS, LAVA, STONE, WATER};
use crate::world::random::JavaRandom;

const RANGE: i32 = 8;

/// `MathHelper`'s sine table, as Java 8 fills it.
fn sin_table() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        (0..65536)
            .map(|i| (f64::from(i) * std::f64::consts::PI * 2.0 / 65536.0).sin() as f32)
            .collect()
    })
}

/// `MathHelper.sin`.
pub fn sin(value: f32) -> f32 {
    sin_table()[((value * 10430.378) as i32 & 65535) as usize]
}

/// `MathHelper.cos`.
pub fn cos(value: f32) -> f32 {
    sin_table()[((value * 10430.378 + 16384.0) as i32 & 65535) as usize]
}

/// `MathHelper.floor_double`.
pub fn floor(value: f64) -> i32 {
    let truncated = value as i32;
    if value < f64::from(truncated) {
        truncated - 1
    } else {
        truncated
    }
}

const PI: f32 = std::f32::consts::PI;

/// `MapGenBase.generate`: the chunks within 8 of (cx, cz), each with its
/// own seed.
fn around(seed: i64, cx: i32, cz: i32, mut each: impl FnMut(&mut JavaRandom, i32, i32)) {
    let mut random = JavaRandom::new(seed);
    let a = random.next_long();
    let b = random.next_long();
    for x in cx - RANGE..=cx + RANGE {
        for z in cz - RANGE..=cz + RANGE {
            random.set_seed(i64::from(x).wrapping_mul(a) ^ i64::from(z).wrapping_mul(b) ^ seed);
            each(&mut random, x, z);
        }
    }
}

/// The bounds of one carving step inside the chunk.
struct Bounds {
    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
    z0: i32,
    z1: i32,
}

impl Bounds {
    fn new(cx: i32, cz: i32, (x, y, z): (f64, f64, f64), horizontal: f64, vertical: f64) -> Self {
        Self {
            x0: (floor(x - horizontal) - cx * 16 - 1).max(0),
            x1: (floor(x + horizontal) - cx * 16 + 1).min(16),
            y0: (floor(y - vertical) - 1).max(1),
            y1: (floor(y + vertical) + 1).min(248),
            z0: (floor(z - horizontal) - cz * 16 - 1).max(0),
            z1: (floor(z + horizontal) - cz * 16 + 1).min(16),
        }
    }

    /// Whether water is in the way (checked on the box's shell only, as
    /// vanilla's loop skips the inside).
    fn touches_water(&self, blocks: &[u16]) -> bool {
        for x in self.x0..self.x1 {
            for z in self.z0..self.z1 {
                let mut y = self.y1 + 1;
                while y >= self.y0 - 1 {
                    if (0..256).contains(&y) {
                        let block = blocks[((x * 16 + z) * 256 + y) as usize];
                        if block == FLOWING_WATER || block == WATER {
                            return true;
                        }
                        if y != self.y0 - 1
                            && x != self.x0
                            && x != self.x1 - 1
                            && z != self.z0
                            && z != self.z1 - 1
                        {
                            y = self.y0;
                        }
                    }
                    y -= 1;
                }
            }
        }
        false
    }
}

/// `MapGenCaves.func_151538_a` for every chunk around.
pub fn caves(seed: i64, cx: i32, cz: i32, blocks: &mut [u16], top_at: &impl Fn(i32, i32) -> u16) {
    around(seed, cx, cz, |random, x, z| {
        let inner = random.next_int_below(15) + 1;
        let middle = random.next_int_below(inner) + 1;
        let mut count = random.next_int_below(middle);
        if random.next_int_below(7) != 0 {
            count = 0;
        }
        for _ in 0..count {
            let sx = f64::from(x * 16 + random.next_int_below(16));
            let bound = random.next_int_below(120) + 8;
            let sy = f64::from(random.next_int_below(bound));
            let sz = f64::from(z * 16 + random.next_int_below(16));
            let mut branches = 1;
            if random.next_int_below(4) == 0 {
                let tunnel_seed = random.next_long();
                let width = 1.0 + random.next_float() * 6.0;
                let mut cave = Cave {
                    cx,
                    cz,
                    blocks: &mut *blocks,
                    top_at,
                };
                cave.tunnel(tunnel_seed, (sx, sy, sz), width, 0.0, 0.0, -1, -1, 0.5);
                branches += random.next_int_below(4);
            }
            for _ in 0..branches {
                let yaw = random.next_float() * PI * 2.0;
                let pitch = (random.next_float() - 0.5) * 2.0 / 8.0;
                let mut width = random.next_float() * 2.0 + random.next_float();
                if random.next_int_below(10) == 0 {
                    width *= random.next_float() * random.next_float() * 3.0 + 1.0;
                }
                let tunnel_seed = random.next_long();
                let mut cave = Cave {
                    cx,
                    cz,
                    blocks: &mut *blocks,
                    top_at,
                };
                cave.tunnel(tunnel_seed, (sx, sy, sz), width, yaw, pitch, 0, 0, 1.0);
            }
        }
    });
}

struct Cave<'a, F: Fn(i32, i32) -> u16> {
    cx: i32,
    cz: i32,
    blocks: &'a mut [u16],
    top_at: &'a F,
}

impl<F: Fn(i32, i32) -> u16> Cave<'_, F> {
    /// `MapGenCaves.func_151541_a`.
    #[allow(clippy::too_many_arguments)]
    fn tunnel(
        &mut self,
        seed: i64,
        (mut x, mut y, mut z): (f64, f64, f64),
        width: f32,
        mut yaw: f32,
        mut pitch: f32,
        mut step: i32,
        mut length: i32,
        stretch: f64,
    ) {
        let centre_x = f64::from(self.cx * 16 + 8);
        let centre_z = f64::from(self.cz * 16 + 8);
        let mut yaw_change = 0.0f32;
        let mut pitch_change = 0.0f32;
        let mut random = JavaRandom::new(seed);
        if length <= 0 {
            let most = RANGE * 16 - 16;
            length = most - random.next_int_below(most / 4);
        }
        let mut room = false;
        if step == -1 {
            step = length / 2;
            room = true;
        }
        let split = random.next_int_below(length / 2) + length / 4;
        let steep = random.next_int_below(6) == 0;
        while step < length {
            let horizontal = 1.5 + f64::from(sin(step as f32 * PI / length as f32) * width * 1.0);
            let vertical = horizontal * stretch;
            let cos_pitch = cos(pitch);
            let sin_pitch = sin(pitch);
            x += f64::from(cos(yaw) * cos_pitch);
            y += f64::from(sin_pitch);
            z += f64::from(sin(yaw) * cos_pitch);
            if steep {
                pitch *= 0.92;
            } else {
                pitch *= 0.7;
            }
            pitch += pitch_change * 0.1;
            yaw += yaw_change * 0.1;
            pitch_change *= 0.9;
            yaw_change *= 0.75;
            pitch_change += (random.next_float() - random.next_float()) * random.next_float() * 2.0;
            yaw_change += (random.next_float() - random.next_float()) * random.next_float() * 4.0;
            if !room && step == split && width > 1.0 && length > 0 {
                let seed = random.next_long();
                let w = random.next_float() * 0.5 + 0.5;
                self.tunnel(
                    seed,
                    (x, y, z),
                    w,
                    yaw - PI / 2.0,
                    pitch / 3.0,
                    step,
                    length,
                    1.0,
                );
                let seed = random.next_long();
                let w = random.next_float() * 0.5 + 0.5;
                self.tunnel(
                    seed,
                    (x, y, z),
                    w,
                    yaw + PI / 2.0,
                    pitch / 3.0,
                    step,
                    length,
                    1.0,
                );
                return;
            }
            if room || random.next_int_below(4) != 0 {
                let dx = x - centre_x;
                let dz = z - centre_z;
                let left = f64::from(length - step);
                let reach = f64::from(width + 2.0 + 16.0);
                if dx * dx + dz * dz - left * left > reach * reach {
                    return;
                }
                if !(x < centre_x - 16.0 - horizontal * 2.0)
                    && !(z < centre_z - 16.0 - horizontal * 2.0)
                    && !(x > centre_x + 16.0 + horizontal * 2.0)
                    && !(z > centre_z + 16.0 + horizontal * 2.0)
                {
                    let bounds = Bounds::new(self.cx, self.cz, (x, y, z), horizontal, vertical);
                    if !bounds.touches_water(self.blocks) {
                        self.carve(&bounds, (x, y, z), horizontal, vertical);
                        if room {
                            break;
                        }
                    }
                }
            }
            step += 1;
        }
    }

    fn carve(&mut self, b: &Bounds, (x, y, z): (f64, f64, f64), horizontal: f64, vertical: f64) {
        for lx in b.x0..b.x1 {
            let fx = (f64::from(lx + self.cx * 16) + 0.5 - x) / horizontal;
            for lz in b.z0..b.z1 {
                let fz = (f64::from(lz + self.cz * 16) + 0.5 - z) / horizontal;
                let mut index = ((lx * 16 + lz) * 256 + b.y1) as usize;
                let mut grass = false;
                if fx * fx + fz * fz < 1.0 {
                    let mut ly = b.y1 - 1;
                    while ly >= b.y0 {
                        let fy = (f64::from(ly) + 0.5 - y) / vertical;
                        if fy > -0.7 && fx * fx + fy * fy + fz * fz < 1.0 {
                            let block = self.blocks[index];
                            if block == GRASS {
                                grass = true;
                            }
                            if block == STONE || block == DIRT || block == GRASS {
                                if ly < 10 {
                                    self.blocks[index] = LAVA;
                                } else {
                                    self.blocks[index] = 0;
                                    if grass && self.blocks[index - 1] == DIRT {
                                        self.blocks[index - 1] =
                                            (self.top_at)(lx + self.cx * 16, lz + self.cz * 16);
                                    }
                                }
                            }
                        }
                        index -= 1;
                        ly -= 1;
                    }
                }
            }
        }
    }
}

/// `MapGenRavine.func_151538_a` for every chunk around.
pub fn ravines(seed: i64, cx: i32, cz: i32, blocks: &mut [u16], top_at: &impl Fn(i32, i32) -> u16) {
    around(seed, cx, cz, |random, x, z| {
        if random.next_int_below(50) != 0 {
            return;
        }
        let sx = f64::from(x * 16 + random.next_int_below(16));
        let bound = random.next_int_below(40) + 8;
        let sy = f64::from(random.next_int_below(bound) + 20);
        let sz = f64::from(z * 16 + random.next_int_below(16));
        let yaw = random.next_float() * PI * 2.0;
        let pitch = (random.next_float() - 0.5) * 2.0 / 8.0;
        let width = (random.next_float() * 2.0 + random.next_float()) * 2.0;
        let ravine_seed = random.next_long();
        let mut ravine = Ravine {
            cx,
            cz,
            blocks: &mut *blocks,
            top_at,
        };
        ravine.carve(ravine_seed, (sx, sy, sz), width, yaw, pitch, 0, 0, 3.0);
    });
}

struct Ravine<'a, F: Fn(i32, i32) -> u16> {
    cx: i32,
    cz: i32,
    blocks: &'a mut [u16],
    top_at: &'a F,
}

impl<F: Fn(i32, i32) -> u16> Ravine<'_, F> {
    /// `MapGenRavine.func_151540_a`.
    #[allow(clippy::too_many_arguments)]
    fn carve(
        &mut self,
        seed: i64,
        (mut x, mut y, mut z): (f64, f64, f64),
        width: f32,
        mut yaw: f32,
        mut pitch: f32,
        mut step: i32,
        mut length: i32,
        stretch: f64,
    ) {
        let mut random = JavaRandom::new(seed);
        let centre_x = f64::from(self.cx * 16 + 8);
        let centre_z = f64::from(self.cz * 16 + 8);
        let mut yaw_change = 0.0f32;
        let mut pitch_change = 0.0f32;
        if length <= 0 {
            let most = RANGE * 16 - 16;
            length = most - random.next_int_below(most / 4);
        }
        let mut room = false;
        if step == -1 {
            step = length / 2;
            room = true;
        }
        let mut widths = [0.0f32; 256];
        let mut factor = 1.0f32;
        for (layer, slot) in widths.iter_mut().enumerate() {
            if layer == 0 || random.next_int_below(3) == 0 {
                factor = 1.0 + random.next_float() * random.next_float() * 1.0;
            }
            *slot = factor * factor;
        }
        while step < length {
            let mut horizontal =
                1.5 + f64::from(sin(step as f32 * PI / length as f32) * width * 1.0);
            let mut vertical = horizontal * stretch;
            horizontal *= f64::from(random.next_float()) * 0.25 + 0.75;
            vertical *= f64::from(random.next_float()) * 0.25 + 0.75;
            let cos_pitch = cos(pitch);
            let sin_pitch = sin(pitch);
            x += f64::from(cos(yaw) * cos_pitch);
            y += f64::from(sin_pitch);
            z += f64::from(sin(yaw) * cos_pitch);
            pitch *= 0.7;
            pitch += pitch_change * 0.05;
            yaw += yaw_change * 0.05;
            pitch_change *= 0.8;
            yaw_change *= 0.5;
            pitch_change += (random.next_float() - random.next_float()) * random.next_float() * 2.0;
            yaw_change += (random.next_float() - random.next_float()) * random.next_float() * 4.0;
            if room || random.next_int_below(4) != 0 {
                let dx = x - centre_x;
                let dz = z - centre_z;
                let left = f64::from(length - step);
                let reach = f64::from(width + 2.0 + 16.0);
                if dx * dx + dz * dz - left * left > reach * reach {
                    return;
                }
                if !(x < centre_x - 16.0 - horizontal * 2.0)
                    && !(z < centre_z - 16.0 - horizontal * 2.0)
                    && !(x > centre_x + 16.0 + horizontal * 2.0)
                    && !(z > centre_z + 16.0 + horizontal * 2.0)
                {
                    let b = Bounds::new(self.cx, self.cz, (x, y, z), horizontal, vertical);
                    if !b.touches_water(self.blocks) {
                        for lx in b.x0..b.x1 {
                            let fx = (f64::from(lx + self.cx * 16) + 0.5 - x) / horizontal;
                            for lz in b.z0..b.z1 {
                                let fz = (f64::from(lz + self.cz * 16) + 0.5 - z) / horizontal;
                                let mut index = ((lx * 16 + lz) * 256 + b.y1) as usize;
                                let mut grass = false;
                                if fx * fx + fz * fz < 1.0 {
                                    let mut ly = b.y1 - 1;
                                    while ly >= b.y0 {
                                        let fy = (f64::from(ly) + 0.5 - y) / vertical;
                                        if (fx * fx + fz * fz) * f64::from(widths[ly as usize])
                                            + fy * fy / 6.0
                                            < 1.0
                                        {
                                            let block = self.blocks[index];
                                            if block == GRASS {
                                                grass = true;
                                            }
                                            if block == STONE || block == DIRT || block == GRASS {
                                                if ly < 10 {
                                                    self.blocks[index] = FLOWING_LAVA;
                                                } else {
                                                    self.blocks[index] = 0;
                                                    if grass && self.blocks[index - 1] == DIRT {
                                                        self.blocks[index - 1] = (self.top_at)(
                                                            lx + self.cx * 16,
                                                            lz + self.cz * 16,
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                        index -= 1;
                                        ly -= 1;
                                    }
                                }
                            }
                        }
                        if room {
                            break;
                        }
                    }
                }
            }
            step += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sine_table_is_java_8s() {
        // From Java 8: h = h * 31 + floatToRawIntBits(entry) over the table.
        let hash = sin_table().iter().fold(0i64, |h, value| {
            h.wrapping_mul(31)
                .wrapping_add(i64::from(value.to_bits() as i32))
        });
        assert_eq!(hash, 9_167_626_833_669_154_782);
    }
}
