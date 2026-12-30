//! Small numbers helpers: easing, a seeded random source, smooth noise.

pub type P = (f32, f32);

pub fn lerp(a: f32, b: f32, u: f32) -> f32 {
    a + (b - a) * u
}

pub fn lerp_p(a: P, b: P, u: f32) -> P {
    (lerp(a.0, b.0, u), lerp(a.1, b.1, u))
}

/// How far `t` has come from `a` to `b`, held to 0..1.
pub fn progress(t: f32, a: f32, b: f32) -> f32 {
    ((t - a) / (b - a)).clamp(0.0, 1.0)
}

pub fn ease_out(u: f32) -> f32 {
    1.0 - (1.0 - u).powi(3)
}

pub fn ease_in_out(u: f32) -> f32 {
    if u < 0.5 {
        4.0 * u * u * u
    } else {
        1.0 - (-2.0 * u + 2.0).powi(3) / 2.0
    }
}

/// 1 at the centre, 0 from distance `r` on, smooth between; takes the
/// distance squared, so no square root is needed.
pub fn falloff(d2: f32, r: f32) -> f32 {
    let k = (1.0 - d2 / (r * r)).max(0.0);
    k * k
}

/// The seeded random source of the original logo animation, kept so the chart
/// in the opening is the same chart.
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(seed)
    }

    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let s = self.0;
        let mut t = (s ^ (s >> 15)).wrapping_mul(1 | s);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        ((t ^ (t >> 14)) as f64 / 4_294_967_296.0) as f32
    }
}

/// A fixed random number, 0..1, for a whole number.
pub fn hash(i: i64) -> f32 {
    let mut h = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((h ^ (h >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}

/// Smooth noise, 0..1, along a line.
pub fn noise(x: f64) -> f32 {
    let i = x.floor();
    let f = (x - i) as f32;
    let u = f * f * (3.0 - 2.0 * f);
    lerp(hash(i as i64), hash(i as i64 + 1), u)
}
