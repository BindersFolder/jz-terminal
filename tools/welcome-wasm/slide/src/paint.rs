//! Turning shapes into pixels.
//!
//! A frame is a backdrop and a list of shapes. The window is cut into bands of
//! rows; each processor core takes the next band, draws every shape that
//! touches it into plain numbers (red, green, blue, 0 to 255 with fractions),
//! and only then rounds to pixels, with a grain finer than one step of colour
//! so the dark gradients do not show rings.
//!
//! Most of a waiting slide stands still from one frame to the next. `Kept`
//! holds the last picture with a mark for each band that says what was drawn
//! there; a band whose mark is the same again is copied, not drawn.

use std::sync::{Mutex, OnceLock};

use crate::math::falloff;
use crate::path::Seg;

/// Rows in a band.
const BAND: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color(pub f32, pub f32, pub f32);

impl Color {
    pub const fn hex(v: u32) -> Self {
        Self(
            ((v >> 16) & 255) as f32,
            ((v >> 8) & 255) as f32,
            (v & 255) as f32,
        )
    }

    pub fn mix(self, o: Color, u: f32) -> Color {
        Color(
            self.0 + (o.0 - self.0) * u,
            self.1 + (o.1 - self.1) * u,
            self.2 + (o.2 - self.2) * u,
        )
    }
}

/// A soft pool of light under the pointer.
#[derive(Debug, Clone, Copy, Default)]
pub struct Light {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    /// 0 = off, 1 = full.
    pub on: f32,
}

impl Light {
    pub fn at(&self, x: f32, y: f32) -> f32 {
        if self.on <= 0.0 || self.r <= 0.0 {
            return 0.0;
        }
        let (dx, dy) = (x - self.x, y - self.y);
        self.on * falloff(dx * dx + dy * dy, self.r)
    }

    /// The columns of row `y` that it can reach, out of `w`.
    fn reach(&self, y: f32, w: usize) -> (usize, usize) {
        if self.on <= 0.0 || (y - self.y).abs() >= self.r {
            return (0, 0);
        }
        let from = ((self.x - self.r).max(0.0) as usize).min(w);
        let to = ((self.x + self.r).max(0.0).ceil() as usize).min(w);
        (from, to.max(from))
    }
}

/// What lies behind everything: a dark glow from the middle and a chart grid.
#[derive(Debug, Clone)]
pub struct Backdrop {
    pub inner: Color,
    pub outer: Color,
    pub grid: Color,
    pub lit: Color,
    pub grid_alpha: f32,
    /// Distance between grid lines, their width, and how far they are shifted.
    pub pitch: f32,
    pub hair: f32,
    pub shift: (f32, f32),
    pub light: Light,
}

pub enum Shape {
    /// A filled outline. `wipe` shows only what is left of an edge
    /// (its place, and how soft it is).
    Fill {
        segs: Vec<Seg>,
        color: Color,
        alpha: f32,
        wipe: Option<(f32, f32)>,
    },
    /// Lines with round ends, `half` wide to each side; where they cross they
    /// do not add up.
    Stroke {
        segs: Vec<Seg>,
        half: f32,
        color: Color,
        alpha: f32,
    },
    /// Light around lines, gone at distance `reach`.
    Halo {
        segs: Vec<Seg>,
        reach: f32,
        color: Color,
        alpha: f32,
    },
    Rect {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: Color,
        alpha: f32,
    },
    /// The logo's glow, laid so one of its cells is `cell` pixels wide.
    /// `light` makes the side near the pointer brighter, by up to `lift`.
    Glow {
        x: f32,
        y: f32,
        cell: f32,
        color: Color,
        alpha: f32,
        light: Light,
        lift: f32,
    },
}

/// A small picture of one number a cell, 0..1: the logo, blurred.
pub struct Soft {
    pub w: usize,
    pub h: usize,
    pub v: Vec<f32>,
}

impl Soft {
    /// Fills outlines (already in cells) into a new picture.
    pub fn fill(w: usize, h: usize, shapes: &[&[Seg]]) -> Soft {
        let mut v = vec![0.0f32; w * h];
        let mut acc = vec![0.0f32; (w + 2) * h];
        for segs in shapes {
            acc.fill(0.0);
            for s in *segs {
                add_line(&mut acc, w, h, *s);
            }
            for (row, out) in acc.chunks_exact(w + 2).zip(v.chunks_exact_mut(w)) {
                let mut sum = 0.0;
                for (a, o) in row.iter().zip(out) {
                    sum += a;
                    *o = f32::max(*o, f32::abs(sum).min(1.0));
                }
            }
        }
        Soft { w, h, v }
    }

    /// The same picture out of focus: a bell curve of width `sd` cells.
    pub fn blur(&self, sd: f32) -> Soft {
        let n = (sd * 3.0).ceil() as i64;
        let mut k: Vec<f32> = (-n..=n)
            .map(|i| (-(i * i) as f32 / (2.0 * sd * sd)).exp())
            .collect();
        let total: f32 = k.iter().sum();
        k.iter_mut().for_each(|x| *x /= total);
        let pass = |src: &[f32], along: bool| -> Vec<f32> {
            let mut out = vec![0.0; src.len()];
            for y in 0..self.h as i64 {
                for x in 0..self.w as i64 {
                    let mut sum = 0.0;
                    for (j, kv) in k.iter().enumerate() {
                        let d = j as i64 - n;
                        let (sx, sy) = if along { (x + d, y) } else { (x, y + d) };
                        if sx >= 0 && sy >= 0 && sx < self.w as i64 && sy < self.h as i64 {
                            sum += kv * src[sy as usize * self.w + sx as usize];
                        }
                    }
                    out[y as usize * self.w + x as usize] = sum;
                }
            }
            out
        };
        let once = pass(&self.v, true);
        Soft {
            w: self.w,
            h: self.h,
            v: pass(&once, false),
        }
    }
}

/// Everything one frame shows.
pub struct Frame<'a> {
    pub back: Backdrop,
    pub shapes: Vec<Shape>,
    pub glow: &'a Soft,
    /// The whole slide's own opacity: below 1 what lies beneath shows.
    pub opacity: f32,
}

/// The last picture drawn, and the mark of each of its bands.
#[derive(Default)]
pub struct Kept {
    size: (usize, usize),
    pixels: Vec<u32>,
    pub marks: Vec<u64>,
}

/// A band to draw: its number, its pixels, and where to keep a copy.
type Job<'a> = (usize, &'a mut [u32], Option<&'a mut [u32]>);

/// Copies rows of `w` pixels between pictures whose rows lie `to_row` and
/// `from_row` pixels apart.
fn copy(to: &mut [u32], to_row: usize, from: &[u32], from_row: usize, w: usize) {
    for (to, from) in to.chunks_mut(to_row).zip(from.chunks(from_row)) {
        to[..w].copy_from_slice(&from[..w]);
    }
}

/// Where a frame goes: `w` by `h` pixels, with `row` pixels from the start of
/// one row to the start of the next.
pub struct Canvas<'a> {
    pub out: &'a mut [u32],
    pub w: usize,
    pub h: usize,
    pub row: usize,
}

/// Draws a frame. Each pixel is
/// 0xAARRGGBB with the colours already multiplied by the opacity. With `kept`,
/// bands that look as they did last time are taken from there.
pub fn paint(frame: &Frame, to: Canvas, threads: usize, kept: Option<&mut Kept>) {
    let Canvas { out, w, h, row } = to;
    if w == 0 || h == 0 || row < w || out.len() < row * (h - 1) + w {
        return;
    }
    let boxes: Vec<Box4> = frame.shapes.iter().map(|s| bounds(s, frame.glow)).collect();
    let end = out.len().min(row * h);
    let bands = out[..end].chunks_mut(row * BAND).enumerate();
    let jobs: Vec<Job> = match kept {
        None => bands.map(|(i, rows)| (i, rows, None)).collect(),
        Some(k) => {
            let marks = marks(frame, &boxes, (w, h));
            if k.size != (w, h) {
                k.size = (w, h);
                k.pixels.clear();
                k.pixels.resize(w * h, 0);
                k.marks.clear();
            }
            let old = std::mem::replace(&mut k.marks, marks);
            let mut jobs = Vec::new();
            for ((i, rows), copy) in bands.zip(k.pixels.chunks_mut(w * BAND)) {
                if old.get(i) == Some(&k.marks[i]) {
                    self::copy(rows, row, copy, w, w);
                } else {
                    jobs.push((i, rows, Some(copy)));
                }
            }
            jobs
        }
    };
    if jobs.is_empty() {
        return;
    }
    let threads = threads.clamp(1, jobs.len());
    let columns = Columns::new(&frame.back, w);
    let work = Mutex::new(jobs.into_iter());
    let run = || {
        let mut band = Band::new(w);
        loop {
            // The lock is held only while the next band is taken.
            let next = work.lock().map(|mut it| it.next());
            let Ok(Some((i, rows, copy))) = next else {
                break;
            };
            band.start(i * BAND, BAND.min(h - i * BAND));
            band.backdrop(&frame.back, &columns, h);
            for (s, b) in frame.shapes.iter().zip(&boxes) {
                band.shape(s, b, frame.glow);
            }
            band.finish(rows, row, frame.opacity);
            if let Some(copy) = copy {
                self::copy(copy, w, rows, row, w);
            }
        }
    };
    std::thread::scope(|sc| {
        for _ in 1..threads {
            sc.spawn(run);
        }
        run();
    });
}

/// x0, y0, x1, y1.
type Box4 = [f32; 4];

/// Boils numbers down to one mark; other numbers give another mark.
#[derive(Clone, Copy)]
struct Mark(u64);

impl Mark {
    fn whole(&mut self, v: u64) {
        let h = (self.0.rotate_left(23) ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = h ^ (h >> 32);
    }

    fn of(&mut self, vs: &[f32]) {
        for v in vs {
            self.whole(v.to_bits() as u64);
        }
    }

    fn color(&mut self, c: &Color, alpha: f32) {
        self.of(&[c.0, c.1, c.2, alpha]);
    }

    fn light(&mut self, l: &Light) {
        let Light { x, y, r, on } = *l;
        // Switched off, it does not matter where it is.
        if on > 0.0 {
            self.of(&[x, y, r, on]);
        }
    }

    fn segs(&mut self, segs: &[Seg]) {
        self.whole(segs.len() as u64);
        for s in segs {
            self.of(s);
        }
    }

    /// Everything about a shape that can be seen.
    fn shape(s: &Shape) -> u64 {
        let mut m = Mark(0);
        match s {
            Shape::Fill {
                segs,
                color,
                alpha,
                wipe,
            } => {
                m.whole(1);
                m.segs(segs);
                m.color(color, *alpha);
                if let Some((edge, soft)) = wipe {
                    m.of(&[*edge, *soft]);
                }
            }
            Shape::Stroke {
                segs,
                half,
                color,
                alpha,
            } => {
                m.whole(2);
                m.segs(segs);
                m.of(&[*half]);
                m.color(color, *alpha);
            }
            Shape::Halo {
                segs,
                reach,
                color,
                alpha,
            } => {
                m.whole(3);
                m.segs(segs);
                m.of(&[*reach]);
                m.color(color, *alpha);
            }
            Shape::Rect {
                x0,
                y0,
                x1,
                y1,
                color,
                alpha,
            } => {
                m.whole(4);
                m.of(&[*x0, *y0, *x1, *y1]);
                m.color(color, *alpha);
            }
            Shape::Glow {
                x,
                y,
                cell,
                color,
                alpha,
                light,
                lift,
            } => {
                m.whole(5);
                m.of(&[*x, *y, *cell, *lift]);
                m.color(color, *alpha);
                m.light(light);
            }
        }
        m.0
    }
}

/// The mark of every band of a frame. The glow's own picture is not in it: a
/// slide has only one.
fn marks(frame: &Frame, boxes: &[Box4], (w, h): (usize, usize)) -> Vec<u64> {
    let Backdrop {
        inner,
        outer,
        grid,
        lit,
        grid_alpha,
        pitch,
        hair,
        shift,
        light,
    } = &frame.back;
    let mut all = Mark(0);
    all.whole(w as u64);
    all.whole(h as u64);
    all.of(&[frame.opacity]);
    all.color(inner, 0.0);
    all.color(outer, 0.0);
    all.color(grid, *grid_alpha);
    all.color(lit, 0.0);
    all.of(&[*pitch, *hair, shift.0, shift.1]);
    all.light(light);
    let mut marks = vec![all; h.div_ceil(BAND)];
    for (s, b) in frame.shapes.iter().zip(boxes) {
        if !(b[3] > 0.0 && b[1] < h as f32) {
            continue;
        }
        let one = Mark::shape(s);
        let from = b[1].max(0.0) as usize / BAND;
        let to = (b[3].ceil() as usize).div_ceil(BAND).min(marks.len());
        for m in &mut marks[from..to] {
            m.whole(one);
        }
    }
    marks.into_iter().map(|m| m.0).collect()
}

fn seg_box(segs: &[Seg], pad: f32) -> Box4 {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for s in segs {
        b[0] = b[0].min(s[0]).min(s[2]);
        b[1] = b[1].min(s[1]).min(s[3]);
        b[2] = b[2].max(s[0]).max(s[2]);
        b[3] = b[3].max(s[1]).max(s[3]);
    }
    [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad]
}

fn bounds(s: &Shape, glow: &Soft) -> Box4 {
    match s {
        Shape::Fill { segs, wipe, .. } => {
            let mut b = seg_box(segs, 0.0);
            if let Some((edge, _)) = wipe {
                b[2] = b[2].min(*edge);
            }
            b
        }
        Shape::Stroke { segs, half, .. } => seg_box(segs, half + 1.0),
        Shape::Halo { segs, reach, .. } => seg_box(segs, *reach),
        Shape::Rect { x0, y0, x1, y1, .. } => [*x0, *y0, *x1, *y1],
        Shape::Glow { x, y, cell, .. } => {
            [*x, *y, x + glow.w as f32 * cell, y + glow.h as f32 * cell]
        }
    }
}

/// What the backdrop needs of each column, the same for every row.
struct Columns {
    /// How much of it a grid line covers.
    grid: Vec<f32>,
    /// Its distance from the middle of the dark glow, squared.
    far: Vec<f32>,
}

/// How much of pixel `i` the repeating line covers.
fn hairline(i: usize, pitch: f32, shift: f32, hair: f32) -> f32 {
    let at = (i as f32 - shift).rem_euclid(pitch);
    let over = |from: f32| ((at + 1.0).min(from + hair) - at.max(from)).max(0.0);
    (over(0.0) + over(pitch)).min(1.0)
}

impl Columns {
    fn new(b: &Backdrop, w: usize) -> Self {
        let (cx, kx) = (w as f32 * 0.5, 1.0 / (w as f32 * 0.75));
        Self {
            grid: (0..w)
                .map(|x| hairline(x, b.pitch, b.shift.0, b.hair))
                .collect(),
            far: (0..w)
                .map(|x| ((x as f32 + 0.5 - cx) * kx).powi(2))
                .collect(),
        }
    }
}

/// One plane (red, green or blue) of a row of backdrop: from `inner` to
/// `outer` by `far`, then to `grid` by `line`.
fn ground(out: &mut [f32], far: &[f32], line: &[f32], [inner, outer, grid]: [f32; 3]) {
    for ((o, u), a) in out.iter_mut().zip(far).zip(line) {
        let c = inner + (outer - inner) * u;
        *o = c + (grid - c) * a;
    }
}

struct Band {
    w: usize,
    y: usize,
    rows: usize,
    r: Vec<f32>,
    g: Vec<f32>,
    b: Vec<f32>,
    /// Coverage of the shape being drawn, two columns wider than its box.
    cov: Vec<f32>,
}

/// The part of a shape's box inside a band: columns and rows (in the band).
struct Clip {
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
}

impl Band {
    fn new(w: usize) -> Self {
        let n = w * BAND;
        Self {
            w,
            y: 0,
            rows: 0,
            r: vec![0.0; n],
            g: vec![0.0; n],
            b: vec![0.0; n],
            cov: vec![0.0; (w + 2) * BAND],
        }
    }

    fn start(&mut self, y: usize, rows: usize) {
        self.y = y;
        self.rows = rows;
    }

    fn clip(&self, b: &Box4) -> Option<Clip> {
        let top = self.y as f32;
        if !(b[2] > 0.0
            && b[0] < self.w as f32
            && b[3] > top
            && b[1] < top + self.rows as f32
            && b[2] > b[0]
            && b[3] > b[1])
        {
            return None;
        }
        let c = Clip {
            x0: b[0].floor().max(0.0) as usize,
            x1: (b[2].ceil() as usize).min(self.w),
            y0: (b[1].floor() - top).max(0.0) as usize,
            y1: ((b[3].ceil() - top) as usize).min(self.rows),
        };
        (c.x0 < c.x1 && c.y0 < c.y1).then_some(c)
    }

    fn backdrop(&mut self, b: &Backdrop, columns: &Columns, h: usize) {
        let w = self.w;
        let (cy, ky) = (h as f32 * 0.46, 1.0 / (h as f32 * 0.75));
        let (far, line) = self.cov.split_at_mut(w);
        let line = &mut line[..w];
        for row in 0..self.rows {
            let y = (self.y + row) as f32 + 0.5;
            let ty = ((y - cy) * ky).powi(2);
            for (u, tx) in far.iter_mut().zip(&columns.far) {
                *u = (tx + ty).sqrt().min(1.0);
            }
            let across = hairline(self.y + row, b.pitch, b.shift.1, b.hair);
            for (a, col) in line.iter_mut().zip(&columns.grid) {
                *a = (col.max(across) * b.grid_alpha).min(1.0);
            }
            let at = row * w..(row + 1) * w;
            let (r, g, bl) = (
                &mut self.r[at.clone()],
                &mut self.g[at.clone()],
                &mut self.b[at],
            );
            ground(r, far, line, [b.inner.0, b.outer.0, b.grid.0]);
            ground(g, far, line, [b.inner.1, b.outer.1, b.grid.1]);
            ground(bl, far, line, [b.inner.2, b.outer.2, b.grid.2]);

            // Where the pointer's light falls, the same again with it.
            let (from, to) = b.light.reach(y, w);
            for x in from..to {
                let l = b.light.at(x as f32 + 0.5, y);
                let c = b.inner.mix(b.outer, far[x]).mix(b.lit, 0.07 * l);
                let a = columns.grid[x].max(across) * b.grid_alpha * (1.0 + 0.9 * l);
                let c = c.mix(b.grid.mix(b.lit, 0.35 * l), a.min(1.0));
                (r[x], g[x], bl[x]) = (c.0, c.1, c.2);
            }
        }
    }

    fn shape(&mut self, s: &Shape, b: &Box4, glow: &Soft) {
        let Some(c) = self.clip(b) else { return };
        match s {
            Shape::Fill {
                segs,
                color,
                alpha,
                wipe,
            } => {
                let (cw, ch) = (c.x1 - c.x0, c.y1 - c.y0);
                let cov = &mut self.cov[..(cw + 2) * ch];
                cov.fill(0.0);
                let (ox, oy) = (c.x0 as f32, (self.y + c.y0) as f32);
                for s in segs {
                    add_line(cov, cw, ch, [s[0] - ox, s[1] - oy, s[2] - ox, s[3] - oy]);
                }
                for row in cov.chunks_exact_mut(cw + 2) {
                    let mut sum = 0.0f32;
                    for (x, a) in row.iter_mut().enumerate() {
                        sum += *a;
                        *a = sum.abs().min(1.0);
                        if let Some((edge, soft)) = wipe {
                            *a *= ((edge - ox - x as f32) / soft).clamp(0.0, 1.0);
                        }
                    }
                }
                self.lay(&c, cw + 2, *color, *alpha);
            }
            Shape::Stroke {
                segs,
                half,
                color,
                alpha,
            } => {
                // A line thinner than a pixel is drawn a pixel wide, and
                // fainter.
                let edge = half.max(0.5) + 0.5;
                self.near(&c, segs, edge, |d2| (edge - d2.sqrt()).clamp(0.0, 1.0));
                self.lay(&c, c.x1 - c.x0, *color, alpha * (2.0 * half).min(1.0));
            }
            Shape::Halo {
                segs,
                reach,
                color,
                alpha,
            } => {
                let k = 1.0 / (reach * reach);
                self.near(&c, segs, *reach, |d2| {
                    let u = (1.0 - d2 * k).max(0.0);
                    u * u * u
                });
                self.lay(&c, c.x1 - c.x0, *color, *alpha);
            }
            Shape::Rect {
                x0,
                y0,
                x1,
                y1,
                color,
                alpha,
            } => {
                for row in c.y0..c.y1 {
                    let y = (self.y + row) as f32;
                    let cy = (y1.min(y + 1.0) - y0.max(y)).clamp(0.0, 1.0) * alpha;
                    for x in c.x0..c.x1 {
                        let px = x as f32;
                        let a = cy * (x1.min(px + 1.0) - x0.max(px)).clamp(0.0, 1.0);
                        self.mix(row * self.w + x, *color, a);
                    }
                }
            }
            Shape::Glow {
                x,
                y,
                cell,
                color,
                alpha,
                light,
                lift,
            } => {
                let k = 1.0 / cell;
                for row in c.y0..c.y1 {
                    let py = (self.y + row) as f32 + 0.5;
                    let v = ((py - y) * k - 0.5).clamp(0.0, glow.h as f32 - 1.001);
                    let (vi, vf) = (v as usize, v.fract());
                    let up = &glow.v[vi * glow.w..(vi + 1) * glow.w];
                    let dn = &glow.v[(vi + 1) * glow.w..(vi + 2) * glow.w];
                    for px in c.x0..c.x1 {
                        let fx = px as f32 + 0.5;
                        let u = ((fx - x) * k - 0.5).clamp(0.0, glow.w as f32 - 1.001);
                        let (ui, uf) = (u as usize, u.fract());
                        let a = up[ui] + (up[ui + 1] - up[ui]) * uf;
                        let b = dn[ui] + (dn[ui + 1] - dn[ui]) * uf;
                        let a = (a + (b - a) * vf) * alpha * (1.0 + lift * light.at(fx, py));
                        self.mix(row * self.w + px, *color, a.min(1.0));
                    }
                }
            }
        }
    }

    /// Fills the coverage with the strongest value of `f` (of the distance
    /// squared to the nearest line), looking no farther than `reach`.
    fn near(&mut self, c: &Clip, segs: &[Seg], reach: f32, f: impl Fn(f32) -> f32) {
        let (cw, ch) = (c.x1 - c.x0, c.y1 - c.y0);
        let cov = &mut self.cov[..cw * ch];
        cov.fill(0.0);
        let (ox, oy) = (c.x0 as f32, (self.y + c.y0) as f32);
        for s in segs {
            let [x0, y0, x1, y1] = [s[0] - ox, s[1] - oy, s[2] - ox, s[3] - oy];
            let (dx, dy) = (x1 - x0, y1 - y0);
            let len2 = (dx * dx + dy * dy).max(1e-9);
            let span = |a: f32, b: f32, n: usize| {
                let from = (a.min(b) - reach).floor().max(0.0) as usize;
                let to = (a.max(b) + reach).ceil().max(0.0) as usize;
                from..to.min(n)
            };
            let xs = span(x0, x1, cw);
            if xs.is_empty() {
                continue;
            }
            for y in span(y0, y1, ch) {
                let qy = y as f32 + 0.5 - y0;
                let row = &mut cov[y * cw + xs.start..y * cw + xs.end];
                for (i, v) in row.iter_mut().enumerate() {
                    let qx = (xs.start + i) as f32 + 0.5 - x0;
                    let t = ((qx * dx + qy * dy) / len2).clamp(0.0, 1.0);
                    let (ex, ey) = (qx - t * dx, qy - t * dy);
                    *v = v.max(f(ex * ex + ey * ey));
                }
            }
        }
    }

    /// Lays colour down by the coverage, whose rows are `stride` long.
    fn lay(&mut self, c: &Clip, stride: usize, color: Color, alpha: f32) {
        let n = c.x1 - c.x0;
        for row in 0..c.y1 - c.y0 {
            let at = (c.y0 + row) * self.w + c.x0;
            let cov = &self.cov[row * stride..row * stride + n];
            for (plane, ink) in [
                (&mut self.r, color.0),
                (&mut self.g, color.1),
                (&mut self.b, color.2),
            ] {
                for (p, a) in plane[at..at + n].iter_mut().zip(cov) {
                    *p += (ink - *p) * (a * alpha);
                }
            }
        }
    }

    #[inline]
    fn mix(&mut self, i: usize, c: Color, a: f32) {
        self.r[i] += (c.0 - self.r[i]) * a;
        self.g[i] += (c.1 - self.g[i]) * a;
        self.b[i] += (c.2 - self.b[i]) * a;
    }

    /// Rounds the band to pixels, into rows `stride` apart.
    fn finish(&self, out: &mut [u32], stride: usize, opacity: f32) {
        let k = opacity.clamp(0.0, 1.0);
        // No colour may be stronger than the pixel is solid.
        let most = (k * 255.0).round() as u32;
        let alpha = most << 24;
        let grain = grain();
        for (row, line) in out.chunks_mut(stride).take(self.rows).enumerate() {
            let line = &mut line[..self.w];
            let at = row * self.w;
            let noise = &grain[((self.y + row) % GRAIN) * GRAIN..][..GRAIN];
            let (r, g, b) = (
                self.r[at..at + self.w].chunks(GRAIN),
                self.g[at..at + self.w].chunks(GRAIN),
                self.b[at..at + self.w].chunks(GRAIN),
            );
            for (((line, r), g), b) in line.chunks_mut(GRAIN).zip(r).zip(g).zip(b) {
                for ((((px, r), g), b), n) in line.iter_mut().zip(r).zip(g).zip(b).zip(noise) {
                    let q = |v: &f32| ((v * k + n) as u32).min(most);
                    *px = alpha | (q(r) << 16) | (q(g) << 8) | q(b);
                }
            }
        }
    }
}

const GRAIN: usize = 64;

/// A fixed tile of random fractions, added before rounding down.
fn grain() -> &'static [f32] {
    static TILE: OnceLock<Vec<f32>> = OnceLock::new();
    TILE.get_or_init(|| {
        (0..(GRAIN * GRAIN) as i64)
            .map(|i| crate::math::hash(i + 90_001) * 0.996)
            .collect()
    })
}

/// Adds one edge of an outline to `acc` (rows of `w` + 2 numbers), so that a
/// running sum along a row gives how much of each pixel lies inside.
fn add_line(acc: &mut [f32], w: usize, h: usize, s: Seg) {
    let [mut x0, mut y0, mut x1, mut y1] = s;
    if y0 == y1 {
        return;
    }
    let dir = if y0 < y1 {
        1.0
    } else {
        (x0, y0, x1, y1) = (x1, y1, x0, y0);
        -1.0
    };
    if y1 <= 0.0 || y0 >= h as f32 {
        return;
    }
    let slope = (x1 - x0) / (y1 - y0);
    let (lo, hi) = (x0.min(x1), x0.max(x1));
    let from = y0.max(0.0) as usize;
    let to = (y1.ceil() as usize).min(h);
    for y in from..to {
        let top = y0.max(y as f32);
        let end = y1.min(y as f32 + 1.0);
        if end <= top {
            continue;
        }
        // Each row is worked out from the start of the edge, so that a band
        // drawn alone gives the same pixels as the whole.
        let a = (x0 + (top - y0) * slope).clamp(lo, hi);
        let b = (x0 + (end - y0) * slope).clamp(lo, hi);
        let row = &mut acc[y * (w + 2)..(y + 1) * (w + 2)];
        add_span(row, w as f32, a.min(b), a.max(b), (end - top) * dir);
    }
}

/// One edge within one row: from `xa` to `xb`, `d` of the row's height.
fn add_span(row: &mut [f32], w: f32, xa: f32, xb: f32, d: f32) {
    if xa >= w {
        return;
    }
    if xb <= 0.0 {
        row[0] += d;
        return;
    }
    if xa < 0.0 || xb > w {
        // Partly outside: what is left of the row covers all of it, what is
        // right of it covers nothing.
        let len = xb - xa;
        if xa < 0.0 {
            row[0] += d * (-xa / len);
        }
        let (ia, ib) = (xa.max(0.0), xb.min(w));
        inside(row, ia, ib, d * ((ib - ia) / len));
        return;
    }
    inside(row, xa, xb, d);
}

fn inside(row: &mut [f32], xa: f32, xb: f32, d: f32) {
    let first = xa.floor();
    let i = first as usize;
    let last = xb.ceil();
    let j = last as usize;
    if j <= i + 1 {
        let mid = 0.5 * (xa + xb) - first;
        row[i] += d - d * mid;
        row[i + 1] += d * mid;
        return;
    }
    let s = 1.0 / (xb - xa);
    let fa = xa - first;
    let a0 = 0.5 * s * (1.0 - fa) * (1.0 - fa);
    let fb = xb - last + 1.0;
    let am = 0.5 * s * fb * fb;
    row[i] += d * a0;
    if j == i + 2 {
        row[i + 1] += d * (1.0 - a0 - am);
    } else {
        let a1 = s * (1.5 - fa);
        row[i + 1] += d * (a1 - a0);
        for v in &mut row[i + 2..j - 1] {
            *v += d * s;
        }
        let a2 = a1 + (j - i - 3) as f32 * s;
        row[j - 1] += d * (1.0 - a2 - am);
    }
    row[j] += d * am;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::outline;

    fn covered(d: &str, w: usize, h: usize) -> Soft {
        Soft::fill(w, h, &[&outline(d)])
    }

    #[test]
    fn a_box_between_pixels_covers_its_share() {
        let s = covered("M1.25 1.5 H3.5 V3 H1.25 Z", 6, 5);
        let at = |x: usize, y: usize| s.v[y * 6 + x];
        assert!((at(1, 1) - 0.375).abs() < 1e-5);
        assert!((at(2, 1) - 0.5).abs() < 1e-5);
        assert!((at(2, 2) - 1.0).abs() < 1e-5);
        assert!((at(3, 2) - 0.5).abs() < 1e-5);
        assert!(at(4, 2).abs() < 1e-5 && at(0, 2).abs() < 1e-5 && at(2, 3).abs() < 1e-5);
    }

    #[test]
    fn a_box_running_off_every_side_fills_all() {
        let s = covered("M-10 -10 H30 V30 H-10 Z", 6, 5);
        assert!(s.v.iter().all(|v| (v - 1.0).abs() < 1e-5));
    }

    #[test]
    fn a_slope_past_the_left_edge_is_exact() {
        // A triangle through the left edge: area inside the picture is
        // known, (8*8 - 4*4)/2 cut at x = 0.
        let s = covered("M-4 8 L4 0 V8 Z", 4, 8);
        let area: f32 = s.v.iter().sum();
        assert!((area - 24.0).abs() < 1e-3, "{area}");
    }

    #[test]
    fn a_hole_stays_empty() {
        let s = covered("M0 0 H8 V8 H0 Z M2 2 V6 H6 V2 Z", 8, 8);
        assert!(s.v[4 * 8 + 4].abs() < 1e-5);
        let area: f32 = s.v.iter().sum();
        assert!((area - 48.0).abs() < 1e-3);
    }

    #[test]
    fn blurring_keeps_the_light() {
        let s = covered("M30 30 H40 V40 H30 Z", 70, 70);
        let before: f32 = s.v.iter().sum();
        let after: f32 = s.blur(4.0).v.iter().sum();
        assert!((before - after).abs() < 0.2, "{before} {after}");
    }

    #[test]
    fn a_grid_line_covers_its_width_once_a_pitch() {
        let total: f32 = (0..100).map(|i| hairline(i, 10.0, 3.3, 1.0)).sum();
        assert!((total - 10.0).abs() < 1e-3, "{total}");
    }

    #[test]
    fn a_line_leaves_as_much_ink_as_it_is_wide() {
        for half in [0.2, 0.36, 0.45, 0.5, 0.8, 1.7] {
            for step in 0..8 {
                let y = 10.0 + step as f32 / 8.0;
                let mut band = Band::new(9);
                band.start(0, BAND);
                let line = Shape::Stroke {
                    segs: vec![[-20.0, y, 30.0, y]],
                    half,
                    color: Color(1.0, 1.0, 1.0),
                    alpha: 1.0,
                };
                let glow = Soft::fill(1, 1, &[]);
                band.shape(&line, &bounds(&line, &glow), &glow);
                let ink: f32 = band.r.iter().skip(4).step_by(9).sum();
                assert!((ink - 2.0 * half).abs() < 0.02, "{ink} for {half} at {y}");
            }
        }
    }
}
