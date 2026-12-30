//! Outlines: reading outline commands, and turning lines into ribbons.

use crate::math::P;

/// One straight piece of an outline: x0, y0, x1, y1.
pub type Seg = [f32; 4];

/// A scale and a shift, from logo units to pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xf {
    pub s: f32,
    pub x: f32,
    pub y: f32,
}

impl Xf {
    pub fn at(&self, p: P) -> P {
        (p.0 * self.s + self.x, p.1 * self.s + self.y)
    }

    pub fn mix(a: Xf, b: Xf, u: f32) -> Xf {
        use crate::math::lerp;
        Xf {
            s: lerp(a.s, b.s, u),
            x: lerp(a.x, b.x, u),
            y: lerp(a.y, b.y, u),
        }
    }

    pub fn shift(self, dx: f32, dy: f32) -> Xf {
        Xf {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
    }

    /// The same, grown by `k` about the logo point `c`, which stays put.
    pub fn grow(self, k: f32, c: P) -> Xf {
        let (cx, cy) = self.at(c);
        let s = self.s * k;
        Xf {
            s,
            x: cx - c.0 * s,
            y: cy - c.1 * s,
        }
    }

    pub fn segs(&self, segs: &[Seg]) -> Vec<Seg> {
        segs.iter()
            .map(|&[a, b, c, d]| {
                let (x0, y0) = self.at((a, b));
                let (x1, y1) = self.at((c, d));
                [x0, y0, x1, y1]
            })
            .collect()
    }
}

/// Reads outline commands (M L H V Q A Z, absolute, as the logo uses) into
/// closed runs of straight pieces. Arcs are circles; the logo has no others.
///
/// The text is this crate's own constant, so a fault in it is a bug and
/// panics; the tests read every outline there is.
pub fn outline(d: &str) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut it = Tokens::new(d);
    let (mut start, mut at): (P, P) = ((0.0, 0.0), (0.0, 0.0));
    let mut cmd = ' ';
    while let Some(c) = it.command_or_repeat(cmd) {
        cmd = c;
        match c {
            'M' => {
                close(&mut out, at, start);
                at = it.point();
                start = at;
                // More points after a move are lines.
                cmd = 'L';
            }
            'L' => {
                let p = it.point();
                line(&mut out, &mut at, p);
            }
            'H' => {
                let p = (it.number(), at.1);
                line(&mut out, &mut at, p);
            }
            'V' => {
                let p = (at.0, it.number());
                line(&mut out, &mut at, p);
            }
            'Q' => {
                let (c, p) = (it.point(), it.point());
                quad(&mut out, &mut at, c, p);
            }
            'A' => {
                let r = it.number();
                let _same_r = it.number();
                let _turn = it.number();
                let large = it.number() != 0.0;
                let sweep = it.number() != 0.0;
                let p = it.point();
                for q in arc(at, p, r, large, sweep) {
                    line(&mut out, &mut at, q);
                }
            }
            'Z' => {
                close(&mut out, at, start);
                at = start;
            }
            other => panic!("outline command {other:?} is not known"),
        }
    }
    close(&mut out, at, start);
    out
}

fn line(out: &mut Vec<Seg>, at: &mut P, p: P) {
    if *at != p {
        out.push([at.0, at.1, p.0, p.1]);
    }
    *at = p;
}

fn close(out: &mut Vec<Seg>, at: P, start: P) {
    if at != start {
        out.push([at.0, at.1, start.0, start.1]);
    }
}

fn quad(out: &mut Vec<Seg>, at: &mut P, c: P, p: P) {
    let a = *at;
    // How far the curve bends from its chord sets how many pieces it needs.
    let bend = ((a.0 - 2.0 * c.0 + p.0).hypot(a.1 - 2.0 * c.1 + p.1)) / 4.0;
    let n = ((bend / 0.02).sqrt().ceil() as usize).clamp(1, 24);
    for i in 1..=n {
        let u = i as f32 / n as f32;
        let v = 1.0 - u;
        let q = if i == n {
            p
        } else {
            (
                v * v * a.0 + 2.0 * v * u * c.0 + u * u * p.0,
                v * v * a.1 + 2.0 * v * u * c.1 + u * u * p.1,
            )
        };
        line(out, at, q);
    }
}

/// The points of a circle's arc from `a` to `b`, `a` left out.
pub fn arc(a: P, b: P, r: f32, large: bool, sweep: bool) -> Vec<P> {
    let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let (hx, hy) = ((b.0 - a.0) / 2.0, (b.1 - a.1) / 2.0);
    let half = hx.hypot(hy);
    let r = r.max(half);
    let lift = (r * r - half * half).max(0.0).sqrt() / half.max(1e-6);
    let side = if large == sweep { -1.0 } else { 1.0 };
    let (cx, cy) = (mx - side * hy * lift, my + side * hx * lift);
    let a0 = (a.1 - cy).atan2(a.0 - cx);
    let mut turn = (b.1 - cy).atan2(b.0 - cx) - a0;
    if sweep && turn <= 0.0 {
        turn += std::f32::consts::TAU;
    } else if !sweep && turn >= 0.0 {
        turn -= std::f32::consts::TAU;
    }
    let step = 2.0 * (1.0 - 0.02 / r.max(1.0)).acos();
    let n = ((turn.abs() / step).ceil() as usize).clamp(2, 128);
    (1..=n)
        .map(|i| {
            if i == n {
                return b;
            }
            let th = a0 + turn * i as f32 / n as f32;
            (cx + r * th.cos(), cy + r * th.sin())
        })
        .collect()
}

struct Tokens<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Tokens<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            s: s.as_bytes(),
            i: 0,
        }
    }

    fn skip(&mut self) {
        while self
            .s
            .get(self.i)
            .is_some_and(|c| c.is_ascii_whitespace() || *c == b',')
        {
            self.i += 1;
        }
    }

    /// The next command letter; with a number next, the last command again.
    fn command_or_repeat(&mut self, last: char) -> Option<char> {
        self.skip();
        let c = *self.s.get(self.i)? as char;
        if c.is_ascii_alphabetic() {
            self.i += 1;
            Some(c)
        } else {
            Some(last)
        }
    }

    fn number(&mut self) -> f32 {
        self.skip();
        let from = self.i;
        if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
            self.i += 1;
        }
        let mut dot = false;
        while let Some(&c) = self.s.get(self.i) {
            if c == b'.' && !dot {
                dot = true;
            } else if !c.is_ascii_digit() {
                break;
            }
            self.i += 1;
        }
        std::str::from_utf8(&self.s[from..self.i])
            .ok()
            .and_then(|t| t.parse().ok())
            .unwrap_or_else(|| panic!("a number was expected at {from}"))
    }

    fn point(&mut self) -> P {
        (self.number(), self.number())
    }
}

/// The two edges of a ribbon: matching points on one side and the other.
#[derive(Debug, Clone, Default)]
pub struct Ribbon {
    pub a: Vec<P>,
    pub b: Vec<P>,
}

impl Ribbon {
    /// A ribbon `half` wide to each side of a line, corners kept sharp.
    pub fn along(line: &[P], half: f32) -> Ribbon {
        let normal = |p: P, q: P| {
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let l = dx.hypot(dy).max(1e-6);
            (dy / l, -dx / l)
        };
        let mut r = Ribbon::default();
        if line.len() < 2 {
            return r;
        }
        for i in 0..line.len() {
            let before = (i > 0).then(|| normal(line[i - 1], line[i]));
            let after = (i + 1 < line.len()).then(|| normal(line[i], line[i + 1]));
            let (n1, n2) = match (before, after) {
                (Some(x), Some(y)) => (x, y),
                (Some(x), None) | (None, Some(x)) => (x, x),
                (None, None) => ((0.0, 0.0), (0.0, 0.0)),
            };
            // The corner's point, held back where the line all but doubles over.
            let k = half / (1.0 + n1.0 * n2.0 + n1.1 * n2.1).max(0.35);
            let (ox, oy) = ((n1.0 + n2.0) * k, (n1.1 + n2.1) * k);
            let p = line[i];
            r.a.push((p.0 + ox, p.1 + oy));
            r.b.push((p.0 - ox, p.1 - oy));
        }
        r
    }

    pub fn map(&self, f: impl Fn(P) -> P) -> Ribbon {
        Ribbon {
            a: self.a.iter().map(|p| f(*p)).collect(),
            b: self.b.iter().map(|p| f(*p)).collect(),
        }
    }

    /// The ribbon as an outline to fill: one four-sided piece a step, all
    /// turned the same way. Neighbours share an edge, which cancels out, so
    /// there is no seam; where the ribbon folds over itself it stays filled.
    pub fn segs(&self) -> Vec<Seg> {
        let mut out = Vec::with_capacity(self.a.len() * 4);
        for i in 1..self.a.len().min(self.b.len()) {
            let q = [self.a[i - 1], self.a[i], self.b[i], self.b[i - 1]];
            let area: f32 = (0..4)
                .map(|k| {
                    let (p, n) = (q[k], q[(k + 1) % 4]);
                    p.0 * n.1 - n.0 * p.1
                })
                .sum();
            for k in 0..4 {
                let (p, n) = if area >= 0.0 {
                    (q[k], q[(k + 1) % 4])
                } else {
                    (q[(4 - k) % 4], q[3 - k])
                };
                out.push([p.0, p.1, n.0, n.1]);
            }
        }
        out
    }

    /// The line down the middle.
    pub fn middle(&self) -> Vec<P> {
        self.a
            .iter()
            .zip(&self.b)
            .map(|(p, q)| ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0))
            .collect()
    }
}

/// The first `u` (0..1) of a line, by length.
pub fn first_part(line: &[P], u: f32) -> Vec<P> {
    let len = |p: P, q: P| (q.0 - p.0).hypot(q.1 - p.1);
    let total: f32 = line.windows(2).map(|w| len(w[0], w[1])).sum();
    let mut left = total * u.clamp(0.0, 1.0);
    let mut out: Vec<P> = line.first().copied().into_iter().collect();
    for w in line.windows(2) {
        let l = len(w[0], w[1]);
        if left >= l {
            out.push(w[1]);
            left -= l;
        } else {
            if left > 1e-3 {
                out.push(crate::math::lerp_p(w[0], w[1], left / l));
            }
            break;
        }
    }
    out
}

/// A line's points as separate pieces.
pub fn pieces(line: &[P]) -> Vec<Seg> {
    line.windows(2)
        .map(|w| [w[0].0, w[0].1, w[1].0, w[1].1])
        .collect()
}
