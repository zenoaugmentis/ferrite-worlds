//! Vanilla 1.7.10's noise: `NoiseGeneratorImproved` and `NoiseGeneratorOctaves`
//! (Perlin), `NoiseGeneratorSimplex` and `NoiseGeneratorPerlin` (octaves of
//! simplex noise). Every operation is in vanilla's order: the terrain
//! depends on the last bit of these doubles.

use std::sync::OnceLock;

use crate::world::random::JavaRandom;

/// `MathHelper.floor_double_long`.
fn floor_long(value: f64) -> i64 {
    let truncated = value as i64;
    if value < truncated as f64 {
        truncated - 1
    } else {
        truncated
    }
}

/// `(int)value` rounded towards negative infinity, as vanilla's noise does it.
fn floor_int(value: f64) -> i32 {
    let truncated = value as i32;
    if value < f64::from(truncated) {
        truncated - 1
    } else {
        truncated
    }
}

/// A shuffled permutation of 0..256, doubled; the shuffle draws as vanilla's
/// constructors do.
fn permutation(random: &mut JavaRandom) -> [i32; 512] {
    let mut table = [0; 512];
    for (index, value) in table.iter_mut().take(256).enumerate() {
        *value = index as i32;
    }
    for index in 0..256 {
        let other = (random.next_int_below(256 - index as i32) + index as i32) as usize;
        table.swap(index, other);
        table[index + 256] = table[index];
    }
    table
}

const GRAD_X: [f64; 16] = [
    1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0,
];
const GRAD_Y: [f64; 16] = [
    1.0, 1.0, -1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0,
];
const GRAD_Z: [f64; 16] = [
    0.0, 0.0, 0.0, 0.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 0.0, 1.0, 0.0, -1.0,
];
const GRAD_2X: [f64; 16] = [
    1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0,
];
const GRAD_2Z: [f64; 16] = [
    0.0, 0.0, 0.0, 0.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 0.0, 1.0, 0.0, -1.0,
];

fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

fn grad(hash: i32, x: f64, y: f64, z: f64) -> f64 {
    let h = (hash & 15) as usize;
    GRAD_X[h] * x + GRAD_Y[h] * y + GRAD_Z[h] * z
}

fn grad2(hash: i32, x: f64, z: f64) -> f64 {
    let h = (hash & 15) as usize;
    GRAD_2X[h] * x + GRAD_2Z[h] * z
}

fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// `NoiseGeneratorImproved`: one octave of Perlin noise.
#[derive(Clone)]
pub struct ImprovedNoise {
    perm: [i32; 512],
    x: f64,
    y: f64,
    z: f64,
}

impl ImprovedNoise {
    pub fn new(random: &mut JavaRandom) -> Self {
        let x = random.next_double() * 256.0;
        let y = random.next_double() * 256.0;
        let z = random.next_double() * 256.0;
        Self {
            perm: permutation(random),
            x,
            y,
            z,
        }
    }

    fn p(&self, index: i32) -> i32 {
        self.perm[index as usize]
    }

    /// `NoiseGeneratorImproved.a(double, double)`. The point sample does not
    /// add the offsets; only the array method does. The permutation and the
    /// broken floor match `NoiseGeneratorSimplex`, so the sample is that
    /// simplex value on this octave's table.
    pub fn sample_2d(&self, x: f64, z: f64) -> f64 {
        SimplexNoise {
            perm: self.perm,
            x: 0.0,
            y: 0.0,
        }
        .value(x, z)
    }

    /// `populateNoiseArray`: adds this octave over an x-z-y grid (y fastest).
    #[allow(clippy::too_many_arguments)]
    pub fn populate(
        &self,
        out: &mut [f64],
        (x0, y0, z0): (f64, f64, f64),
        (width, height, depth): (usize, usize, usize),
        (x_scale, y_scale, z_scale): (f64, f64, f64),
        amplitude: f64,
    ) {
        let inverse = 1.0 / amplitude;
        let mut index = 0;
        if height == 1 {
            for i in 0..width {
                let mut x = x0 + i as f64 * x_scale + self.x;
                let xi = floor_int(x);
                let xh = xi & 255;
                x -= f64::from(xi);
                let u = fade(x);
                for k in 0..depth {
                    let mut z = z0 + k as f64 * z_scale + self.z;
                    let zi = floor_int(z);
                    let zh = zi & 255;
                    z -= f64::from(zi);
                    let w = fade(z);
                    let a = self.p(xh);
                    let aa = self.p(a) + zh;
                    let b = self.p(xh + 1);
                    let ba = self.p(b) + zh;
                    let lower = lerp(
                        u,
                        grad2(self.p(aa), x, z),
                        grad(self.p(ba), x - 1.0, 0.0, z),
                    );
                    let upper = lerp(
                        u,
                        grad(self.p(aa + 1), x, 0.0, z - 1.0),
                        grad(self.p(ba + 1), x - 1.0, 0.0, z - 1.0),
                    );
                    out[index] += lerp(w, lower, upper) * inverse;
                    index += 1;
                }
            }
            return;
        }
        let mut last_y = -1;
        let (mut l1, mut l2, mut l3, mut l4) = (0.0, 0.0, 0.0, 0.0);
        for i in 0..width {
            let mut x = x0 + i as f64 * x_scale + self.x;
            let xi = floor_int(x);
            let xh = xi & 255;
            x -= f64::from(xi);
            let u = fade(x);
            for k in 0..depth {
                let mut z = z0 + k as f64 * z_scale + self.z;
                let zi = floor_int(z);
                let zh = zi & 255;
                z -= f64::from(zi);
                let w = fade(z);
                for j in 0..height {
                    let mut y = y0 + j as f64 * y_scale + self.y;
                    let yi = floor_int(y);
                    let yh = yi & 255;
                    y -= f64::from(yi);
                    let v = fade(y);
                    if j == 0 || yh != last_y {
                        last_y = yh;
                        let a = self.p(xh) + yh;
                        let aa = self.p(a) + zh;
                        let ab = self.p(a + 1) + zh;
                        let b = self.p(xh + 1) + yh;
                        let ba = self.p(b) + zh;
                        let bb = self.p(b + 1) + zh;
                        l1 = lerp(
                            u,
                            grad(self.p(aa), x, y, z),
                            grad(self.p(ba), x - 1.0, y, z),
                        );
                        l2 = lerp(
                            u,
                            grad(self.p(ab), x, y - 1.0, z),
                            grad(self.p(bb), x - 1.0, y - 1.0, z),
                        );
                        l3 = lerp(
                            u,
                            grad(self.p(aa + 1), x, y, z - 1.0),
                            grad(self.p(ba + 1), x - 1.0, y, z - 1.0),
                        );
                        l4 = lerp(
                            u,
                            grad(self.p(ab + 1), x, y - 1.0, z - 1.0),
                            grad(self.p(bb + 1), x - 1.0, y - 1.0, z - 1.0),
                        );
                    }
                    let near = lerp(v, l1, l2);
                    let far = lerp(v, l3, l4);
                    out[index] += lerp(w, near, far) * inverse;
                    index += 1;
                }
            }
        }
    }
}

/// `NoiseGeneratorOctaves`.
#[derive(Clone)]
pub struct OctaveNoise {
    octaves: Vec<ImprovedNoise>,
}

impl OctaveNoise {
    pub fn new(random: &mut JavaRandom, count: usize) -> Self {
        Self {
            octaves: (0..count).map(|_| ImprovedNoise::new(random)).collect(),
        }
    }

    /// `generateNoiseOctaves` over a 3D grid (x, z, y order; y fastest).
    #[allow(clippy::too_many_arguments)]
    pub fn generate(
        &self,
        out: &mut Vec<f64>,
        (x, y, z): (i32, i32, i32),
        (width, height, depth): (usize, usize, usize),
        (x_scale, y_scale, z_scale): (f64, f64, f64),
    ) {
        out.clear();
        out.resize(width * height * depth, 0.0);
        let mut amplitude = 1.0;
        for octave in &self.octaves {
            let mut ox = f64::from(x) * amplitude * x_scale;
            let oy = f64::from(y) * amplitude * y_scale;
            let mut oz = f64::from(z) * amplitude * z_scale;
            let mut fx = floor_long(ox);
            let mut fz = floor_long(oz);
            ox -= fx as f64;
            oz -= fz as f64;
            fx %= 16_777_216;
            fz %= 16_777_216;
            ox += fx as f64;
            oz += fz as f64;
            octave.populate(
                out,
                (ox, oy, oz),
                (width, height, depth),
                (
                    x_scale * amplitude,
                    y_scale * amplitude,
                    z_scale * amplitude,
                ),
                amplitude,
            );
            amplitude /= 2.0;
        }
    }

    /// The 2D `generateNoiseOctaves` (y = 10, height 1).
    pub fn generate_2d(
        &self,
        out: &mut Vec<f64>,
        (x, z): (i32, i32),
        (width, depth): (usize, usize),
        (x_scale, z_scale): (f64, f64),
    ) {
        self.generate(out, (x, 10, z), (width, 1, depth), (x_scale, 1.0, z_scale));
    }
}

const SIMPLEX_GRAD: [[i32; 3]; 12] = [
    [1, 1, 0],
    [-1, 1, 0],
    [1, -1, 0],
    [-1, -1, 0],
    [1, 0, 1],
    [-1, 0, 1],
    [1, 0, -1],
    [-1, 0, -1],
    [0, 1, 1],
    [0, -1, 1],
    [0, 1, -1],
    [0, -1, -1],
];

/// `BiomeGenBase` temperature noise: one octave of improved noise from
/// `new Random(1234L)`. `NoiseGeneratorOctaves.a` divides by the amplitude,
/// which starts at 1.
pub fn temperature_sample(x: f64, z: f64) -> f64 {
    static NOISE: OnceLock<ImprovedNoise> = OnceLock::new();
    NOISE
        .get_or_init(|| ImprovedNoise::new(&mut JavaRandom::new(1234)))
        .sample_2d(x, z)
}

/// `NoiseGeneratorSimplex`.
#[derive(Clone)]
pub struct SimplexNoise {
    perm: [i32; 512],
    x: f64,
    y: f64,
}

fn sqrt3() -> f64 {
    3.0_f64.sqrt()
}

fn simplex_floor(value: f64) -> i32 {
    if value > 0.0 {
        value as i32
    } else {
        value as i32 - 1
    }
}

fn dot(grad: [i32; 3], x: f64, y: f64) -> f64 {
    f64::from(grad[0]) * x + f64::from(grad[1]) * y
}

impl SimplexNoise {
    pub fn new(random: &mut JavaRandom) -> Self {
        let x = random.next_double() * 256.0;
        let y = random.next_double() * 256.0;
        // The z offset is drawn and never used.
        let _z = random.next_double() * 256.0;
        Self {
            perm: permutation(random),
            x,
            y,
        }
    }

    fn p(&self, index: i32) -> i32 {
        self.perm[index as usize]
    }

    fn corner(&self, gradient: i32, x: f64, y: f64) -> f64 {
        let mut t = 0.5 - x * x - y * y;
        if t < 0.0 {
            0.0
        } else {
            t *= t;
            t * t * dot(SIMPLEX_GRAD[gradient as usize], x, y)
        }
    }

    /// The noise at one point, relative to this octave's offsets
    /// (`func_151605_a`, without the offsets: the caller adds none).
    pub fn value(&self, xin: f64, yin: f64) -> f64 {
        let f2 = 0.5 * (sqrt3() - 1.0);
        let s = (xin + yin) * f2;
        let i = simplex_floor(xin + s);
        let j = simplex_floor(yin + s);
        let g2 = (3.0 - sqrt3()) / 6.0;
        let t = f64::from(i + j) * g2;
        let x0 = xin - (f64::from(i) - t);
        let y0 = yin - (f64::from(j) - t);
        self.sum(i, j, x0, y0, g2)
    }

    fn sum(&self, i: i32, j: i32, x0: f64, y0: f64, g2: f64) -> f64 {
        let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
        let x1 = x0 - f64::from(i1) + g2;
        let y1 = y0 - f64::from(j1) + g2;
        let x2 = x0 - 1.0 + 2.0 * g2;
        let y2 = y0 - 1.0 + 2.0 * g2;
        let ii = i & 255;
        let jj = j & 255;
        let gi0 = self.p(ii + self.p(jj)) % 12;
        let gi1 = self.p(ii + i1 + self.p(jj + j1)) % 12;
        let gi2 = self.p(ii + 1 + self.p(jj + 1)) % 12;
        70.0 * (self.corner(gi0, x0, y0) + self.corner(gi1, x1, y1) + self.corner(gi2, x2, y2))
    }

    /// `func_151606_a`: adds this octave over a grid (x fastest).
    #[allow(clippy::too_many_arguments)]
    pub fn add(
        &self,
        out: &mut [f64],
        (x0, z0): (f64, f64),
        (width, depth): (usize, usize),
        (x_scale, z_scale): (f64, f64),
        amplitude: f64,
    ) {
        let f2 = 0.5 * (sqrt3() - 1.0);
        let g2 = (3.0 - sqrt3()) / 6.0;
        let mut index = 0;
        for k in 0..depth {
            let yin = (z0 + k as f64) * z_scale + self.y;
            for i in 0..width {
                let xin = (x0 + i as f64) * x_scale + self.x;
                let s = (xin + yin) * f2;
                let ci = simplex_floor(xin + s);
                let cj = simplex_floor(yin + s);
                let t = f64::from(ci + cj) * g2;
                let x = xin - (f64::from(ci) - t);
                let y = yin - (f64::from(cj) - t);
                out[index] += self.sum(ci, cj, x, y, g2) * amplitude;
                index += 1;
            }
        }
    }
}

/// `NoiseGeneratorPerlin`: octaves of simplex noise.
#[derive(Clone)]
pub struct PerlinNoise {
    octaves: Vec<SimplexNoise>,
}

impl PerlinNoise {
    pub fn new(random: &mut JavaRandom, count: usize) -> Self {
        Self {
            octaves: (0..count).map(|_| SimplexNoise::new(random)).collect(),
        }
    }

    /// `func_151601_a`: the noise at one point.
    pub fn value(&self, x: f64, z: f64) -> f64 {
        let mut sum = 0.0;
        let mut scale = 1.0;
        for octave in &self.octaves {
            sum += octave.value(x * scale, z * scale) / scale;
            scale /= 2.0;
        }
        sum
    }

    /// `func_151599_a`: a grid with the usual persistence of 0.5.
    pub fn grid(
        &self,
        out: &mut Vec<f64>,
        (x, z): (f64, f64),
        (width, depth): (usize, usize),
        (x_scale, z_scale): (f64, f64),
        lacunarity: f64,
    ) {
        self.grid_with(
            out,
            (x, z),
            (width, depth),
            (x_scale, z_scale),
            lacunarity,
            0.5,
        );
    }

    /// `func_151600_a`.
    pub fn grid_with(
        &self,
        out: &mut Vec<f64>,
        (x, z): (f64, f64),
        (width, depth): (usize, usize),
        (x_scale, z_scale): (f64, f64),
        lacunarity: f64,
        persistence: f64,
    ) {
        out.clear();
        out.resize(width * depth, 0.0);
        let mut amplitude = 1.0;
        let mut frequency = 1.0;
        for octave in &self.octaves {
            octave.add(
                out,
                (x, z),
                (width, depth),
                (
                    x_scale * frequency * amplitude,
                    z_scale * frequency * amplitude,
                ),
                0.55 / amplitude,
            );
            frequency *= lacunarity;
            amplitude *= persistence;
        }
    }
}
