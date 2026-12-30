//! The scene: what is where, when, and how it answers the pointer.

use crate::art;
use crate::letters;
use crate::math::{P, Rng, ease_in_out, ease_out, falloff, hash, lerp, lerp_p, noise, progress};
use crate::paint::{Backdrop, Canvas, Color, Frame, Kept, Light, Shape, Soft, paint};
use crate::path::{Ribbon, Seg, Xf, arc, first_part, outline, pieces};

// ---------------------------------------------------------------- the times
//
// Seconds from the start. The intro is over, and a press opens the terminal,
// from READY on.

const RUSH_OUT: f32 = 0.72;
const CHART: f32 = 0.70;
const CHART_DRAWN: f32 = 1.95;
const FOLD: f32 = 2.05;
const FOLDED: f32 = 2.85;
const HOOK: f32 = 2.62;
const HOOKED: f32 = 3.02;
const MOVE: f32 = 3.10;
const MOVED: f32 = 3.72;
const NAME: f32 = 3.58;
const NAMED: f32 = 4.12;
const READY: f32 = 4.45;
const TYPED: f32 = 5.25;

/// How long the slide takes to clear away after the press that opens.
const LEAVE: f32 = 0.95;
/// The same when motion is to be kept down: a plain fade.
const LEAVE_STILL: f32 = 0.25;
/// A press during the intro runs what is left of it in this long.
const HURRY: f32 = 0.40;

// --------------------------------------------------------------- the colours

const ORANGE: Color = Color::hex(0xFF8E2B);
const SPARK: Color = Color::hex(0xFFD2A6);
const TEAL: Color = Color::hex(0x2FC6D9);
const GLOW: Color = Color::hex(0x35CDE0);
const INK: Color = Color::hex(0xFFFFFF);

/// Black sits flush with the terminal's own black screen; Navy is the logo
/// kit's other ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Black,
    Navy,
}

struct Palette {
    inner: Color,
    outer: Color,
    grid: Color,
    symbol: Color,
    down: Color,
    tape: Color,
    tape_line: Color,
    axis: Color,
    muted: Color,
    glow: f32,
}

impl Theme {
    fn palette(self) -> Palette {
        match self {
            Theme::Black => Palette {
                inner: Color::hex(0x0B0F16),
                outer: Color::hex(0x020305),
                grid: Color::hex(0x141D2A),
                symbol: Color::hex(0xB4BECE),
                down: Color::hex(0x4E5A72),
                tape: Color::hex(0x010203),
                tape_line: Color::hex(0x182130),
                axis: Color::hex(0x1B2636),
                muted: Color::hex(0x8593A8),
                glow: 0.80,
            },
            Theme::Navy => Palette {
                inner: Color::hex(0x12233D),
                outer: Color::hex(0x0B1626),
                grid: Color::hex(0x1E3250),
                symbol: Color::hex(0xC9D4E5),
                down: Color::hex(0x6C7FA6),
                tape: Color::hex(0x0A1322),
                tape_line: Color::hex(0x22385A),
                axis: Color::hex(0x27405F),
                muted: Color::hex(0x9FB0C8),
                glow: 0.95,
            },
        }
    }
}

// ------------------------------------------------------------- fixed shapes

/// The symbols that rush past and run along the tape: names only.
const SYMBOLS: [&str; 24] = [
    "ES", "NQ", "CL", "GC", "SI", "ZN", "RTY", "YM", "6E", "BTC", "ETH", "SPY", "QQQ", "IWM",
    "VIX", "DXY", "HG", "NG", "TLT", "GLD", "6J", "ZB", "KC", "PL",
];

const PROMPT: &str = "WELCOME";
const HINT: &str = "PRESS ANY KEY TO OPEN";
const TAP: &str = "TAP TO OPEN";

/// The glow picture: logo units a cell, and where its corner lies.
const GLOW_CELL: f32 = 3.0;
const GLOW_FROM: P = (-82.0, -40.0);
const GLOW_SIZE: (usize, usize) = (180, 160);

/// The middle of the monogram, in its own units.
const MARK_MID: P = (187.0, 200.0);
/// Where the name and its line sit in the logo's units.
const NAME_BOX: [f32; 4] = [357.9, 65.0, 938.8, 243.0];

const CANDLES: usize = 34;

struct Candle {
    open: f32,
    close: f32,
    high: f32,
    low: f32,
}

/// Shapes worked out once.
struct Shapes {
    z: Ribbon,
    j: Vec<Seg>,
    j_line: Vec<P>,
    word: Vec<Seg>,
    tag: Vec<Seg>,
    glow: Soft,
    /// The opening chart, 0 (low) to 1 (high), and its price line, one point
    /// for each point of the Z.
    candles: Vec<Candle>,
    line: Vec<f32>,
}

/// The Z as a ribbon: its two edges, point by point from the top left to the
/// bottom right, so that any other ribbon can turn into it.
fn z_ribbon() -> Ribbon {
    // (a from, a to, b from, b to, steps): along the top, round the corner,
    // down the slope, round the other corner, along the bottom.
    let runs: [(P, P, P, P, usize); 5] = [
        (
            (128.0, 60.0),
            (340.0, 60.0),
            (128.0, 104.0),
            (290.0, 104.0),
            18,
        ),
        (
            (340.0, 60.0),
            (340.0, 104.0),
            (290.0, 104.0),
            (290.0, 104.0),
            4,
        ),
        (
            (340.0, 104.0),
            (232.0, 296.0),
            (290.0, 104.0),
            (182.0, 296.0),
            22,
        ),
        (
            (232.0, 296.0),
            (232.0, 296.0),
            (182.0, 296.0),
            (182.0, 340.0),
            4,
        ),
        (
            (232.0, 296.0),
            (356.0, 296.0),
            (182.0, 340.0),
            (356.0, 340.0),
            14,
        ),
    ];
    let mut r = Ribbon::default();
    for (i, (a0, a1, b0, b1, n)) in runs.into_iter().enumerate() {
        for k in usize::from(i > 0)..=n {
            let u = k as f32 / n as f32;
            r.a.push(lerp_p(a0, a1, u));
            r.b.push(lerp_p(b0, b1, u));
        }
    }
    r
}

/// The line down the middle of the J, from its top to its hook's end.
fn j_middle() -> Vec<P> {
    let mut l = vec![(84.0, 136.0), (150.0, 136.0), (150.0, 255.0)];
    l.extend(arc((150.0, 255.0), (40.0, 255.0), 55.0, false, true));
    l.push((40.0, 236.0));
    l
}
const J_HALF: f32 = 22.0;

/// The opening chart: the same walk, from the same seed, as the logo
/// animation this slide grew out of.
fn chart(points: usize) -> (Vec<Candle>, Vec<f32>) {
    let mut r = Rng::new(2026);
    let mut p = 100.0f32;
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    let mut candles: Vec<Candle> = (0..CANDLES)
        .map(|c| {
            let open = p;
            let mut drift = 0.9;
            if c > 7 && c < 13 {
                drift -= 3.4;
            }
            if c > 21 && c < 26 {
                drift -= 3.0;
            }
            let close = open + (r.next() - 0.5) * 9.0 + drift;
            let high = open.max(close) + r.next() * 3.6;
            let low = open.min(close) - r.next() * 3.6;
            p = close;
            lo = lo.min(low);
            hi = hi.max(high);
            Candle {
                open,
                close,
                high,
                low,
            }
        })
        .collect();
    let mut e = candles[0].close + 5.0;
    let ema: Vec<f32> = candles
        .iter()
        .map(|c| {
            e += 0.34 * (c.close + 4.0 - e);
            e
        })
        .collect();
    let unit = |v: f32| (v - lo) / (hi - lo);
    let line = (0..points)
        .map(|j| {
            let u = j as f32 / (points - 1) as f32 * (CANDLES - 1) as f32;
            let i = u as usize;
            let next = (i + 1).min(CANDLES - 1);
            unit(lerp(ema[i], ema[next], u.fract())) + 0.052
        })
        .collect();
    for c in &mut candles {
        for v in [&mut c.open, &mut c.close, &mut c.high, &mut c.low] {
            *v = unit(*v);
        }
    }
    (candles, line)
}

impl Shapes {
    fn new() -> Self {
        let z = z_ribbon();
        let j = outline(art::J);
        let cells = Xf {
            s: 1.0 / GLOW_CELL,
            x: -GLOW_FROM.0 / GLOW_CELL,
            y: -GLOW_FROM.1 / GLOW_CELL,
        };
        let solid = Soft::fill(
            GLOW_SIZE.0,
            GLOW_SIZE.1,
            &[&cells.segs(&outline(art::Z)), &cells.segs(&j)],
        );
        // A wide faint glow with a tight bright one inside it.
        let mut glow = solid.blur(15.0 / GLOW_CELL);
        let tight = solid.blur(5.5 / GLOW_CELL);
        for (w, t) in glow.v.iter_mut().zip(&tight.v) {
            *w = 1.0 - (1.0 - 0.72 * *w) * (1.0 - 0.80 * t);
        }
        let (candles, line) = chart(z.a.len());
        let join = |parts: &[&str]| parts.iter().flat_map(|d| outline(d)).collect();
        Self {
            z,
            j,
            j_line: j_middle(),
            word: join(art::WORD),
            tag: join(art::TAG),
            glow,
            candles,
            line,
        }
    }
}

// ------------------------------------------------------------------- layout

/// Where everything goes for one window size, in pixels.
#[derive(Debug, Clone, PartialEq)]
struct Layout {
    w: f32,
    h: f32,
    /// Pixels to a point.
    dp: f32,
    /// The size of things that follow the window: 1 at 1920 by 1080 pixels.
    u: f32,
    /// The name stands below the monogram, not beside it.
    stacked: bool,
    /// The monogram where it forms, and where it ends up.
    hero: Xf,
    mark: Xf,
    name: Xf,
    /// The opening chart: left, top, right, bottom.
    chart: [f32; 4],
    /// The typed line: the left of its first letter, baseline, letter height.
    prompt: (f32, f32, f32),
    /// What the prompt says to do; empty where that does not fit.
    hint: &'static str,
    /// The live candles: top and bottom, and the room each has.
    field: (f32, f32),
    pitch: f32,
    /// The tape's top; the window's bottom where there is no room for one.
    tape: f32,
}

impl Layout {
    fn new(w: u32, h: u32, scale: f32, hint: &'static str) -> Self {
        let (w, h) = (w.max(1) as f32, h.max(1) as f32);
        let dp = if scale.is_finite() {
            scale.clamp(0.5, 8.0)
        } else {
            1.0
        };
        let u = (w / 1920.0)
            .min(h / 1080.0)
            .max((w / 1920.0).max(h / 1080.0) * 0.62);
        let u = u.min(w / 900.0);
        let middle_y = 0.40 * h;

        let hs = (0.39 * h / 280.0).min(0.50 * w / 338.0);
        let hero = Xf {
            s: hs,
            x: 0.5 * w - MARK_MID.0 * hs,
            y: 0.445 * h - MARK_MID.1 * hs,
        };

        let stacked = w / h < 1.15;
        let (mark, name, logo_bottom) = if stacked {
            // Monogram above, name below it.
            let (nw, nh) = (NAME_BOX[2] - NAME_BOX[0], NAME_BOX[3] - NAME_BOX[1]);
            let k = (0.72 * w / nw).min(0.48 * h / 476.0);
            let ms = 0.92 * k;
            let top = middle_y - 238.0 * k;
            let mark = Xf {
                s: ms,
                x: 0.5 * w - MARK_MID.0 * ms,
                y: top - 60.0 * ms,
            };
            let name = Xf {
                s: k,
                x: 0.5 * w - (NAME_BOX[0] + nw / 2.0) * k,
                y: top + (258.0 + 40.0 - NAME_BOX[1]) * k,
            };
            (mark, name, name.y + (NAME_BOX[1] + nh) * k)
        } else {
            // The logo as it is drawn in the kit; wider in a small window.
            let share = 0.62 + 0.22 * ((900.0 - w / dp) / 500.0).clamp(0.0, 1.0);
            let k = (share * w / 967.0).min(0.36 * h / 300.0);
            let name = Xf {
                s: k,
                x: 0.5 * w - 477.6 * k,
                y: middle_y - 150.0 * k,
            };
            let mark = Xf {
                s: 0.86 * k,
                x: name.x + 4.52 * k,
                y: name.y - 22.0 * k,
            };
            (mark, name, name.y + 270.0 * k)
        };

        let tape = if h > 420.0 * dp {
            h - (0.052 * h).clamp(30.0 * dp, 52.0 * dp)
        } else {
            h
        };
        let mut size = (0.0145 * h).clamp(8.0 * dp, 17.0 * dp);
        let chars = PROMPT.len() + hint.len() + 6;
        let fits = letters::width(chars, 7.0 * dp) < 0.94 * w;
        let (hint, shown) = if fits {
            (hint, chars)
        } else {
            ("", PROMPT.len() + 3)
        };
        while letters::width(shown, size) > 0.94 * w && size > 2.0 {
            size *= 0.95;
        }
        let base = logo_bottom + (0.095 * h).min(90.0 * dp) + size * 0.5;
        let prompt = (0.5 * (w - letters::width(shown, size)), base, size);
        Self {
            w,
            h,
            dp,
            u,
            stacked,
            hero,
            mark,
            name,
            chart: [0.135 * w, 0.27 * h, 0.865 * w, 0.74 * h],
            prompt,
            hint,
            field: ((base + 0.05 * h).min(tape - 0.12 * h), tape - 0.02 * h),
            pitch: (w / 62.0).clamp(12.0 * dp, 30.0 * dp),
            tape,
        }
    }
}

// -------------------------------------------------------------------- state

/// Where the slide is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The logo is forming. A press hurries it.
    Intro,
    /// The slide waits for a press.
    Waiting,
    /// A press has come; the slide is clearing away.
    Leaving,
    /// Nothing is left to show. The host can take the slide away.
    Done,
}

/// The welcome slide.
///
/// ```
/// use jz_welcome_slide::{Phase, Slide};
///
/// let mut slide = Slide::new();
/// slide.resize(640, 400, 1.0);
/// let mut pixels = vec![0u32; 640 * 400];
/// slide.advance(1.0 / 60.0);
/// slide.render(&mut pixels, 640);
/// assert_eq!(slide.phase(), Phase::Intro);
/// ```
pub struct Slide {
    shapes: Shapes,
    layout: Layout,
    size: (usize, usize),
    touch: bool,
    theme: Theme,
    still: bool,
    threads: usize,
    /// Seconds since the start, on the scene's own clock.
    t: f64,
    /// How much faster than real time the intro runs after a press.
    rate: f32,
    /// A second press during the intro: leave as soon as it is over.
    eager: bool,
    /// Seconds since the press that opened the terminal.
    leaving: Option<f32>,
    /// Where that press was.
    press: P,
    /// The pointer as it is, and as the scene follows it.
    pointer: Option<P>,
    follow: P,
    presence: f32,
    hover: f32,
    /// The last picture drawn while waiting.
    kept: Kept,
}

impl Default for Slide {
    fn default() -> Self {
        Self::new()
    }
}

impl Slide {
    pub fn new() -> Self {
        Self {
            shapes: Shapes::new(),
            layout: Layout::new(1, 1, 1.0, HINT),
            size: (1, 1),
            touch: false,
            theme: Theme::default(),
            still: false,
            threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
            t: 0.0,
            rate: 1.0,
            eager: false,
            leaving: None,
            press: (0.0, 0.0),
            pointer: None,
            follow: (0.0, 0.0),
            presence: 0.0,
            hover: 0.0,
            kept: Kept::default(),
        }
    }

    /// The window's size in pixels, and how many pixels make a point (2 on a
    /// Retina screen).
    pub fn resize(&mut self, w: u32, h: u32, scale: f32) {
        self.layout = Layout::new(w, h, scale, if self.touch { TAP } else { HINT });
        self.size = (w as usize, h as usize);
        self.follow = self.pointer.unwrap_or(self.middle());
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    pub fn theme(&self) -> Theme {
        self.theme
    }

    /// For people who ask their Mac to reduce motion: the logo is simply
    /// there, nothing drifts, and the slide leaves with a plain fade.
    pub fn set_still(&mut self, still: bool) {
        self.still = still;
    }

    /// For a screen that is tapped, with no keys: said before `resize`.
    pub fn set_touch(&mut self, touch: bool) {
        self.touch = touch;
    }

    /// How many processor cores may draw at once.
    pub fn set_threads(&mut self, n: usize) {
        self.threads = n.max(1);
    }

    /// Where the pointer is, in pixels from the top left; `None` when it has
    /// left the window.
    pub fn pointer(&mut self, at: Option<P>) {
        let at = at.filter(|p| p.0.is_finite() && p.1.is_finite());
        if let (Some(p), None) = (at, self.pointer)
            && self.presence < 0.02
        {
            // Coming in, the light appears where the pointer is.
            self.follow = p;
        }
        self.pointer = at;
    }

    /// A click or a key. During the intro it hurries the logo along; after
    /// that it opens the terminal.
    pub fn press(&mut self) {
        match self.phase() {
            Phase::Intro if self.rate > 1.0 => self.eager = true,
            Phase::Intro => {
                self.rate = ((READY - self.t as f32) / HURRY).max(1.0 + 1e-3);
            }
            Phase::Waiting => self.leave(),
            Phase::Leaving | Phase::Done => {}
        }
    }

    fn leave(&mut self) {
        self.leaving = Some(0.0);
        self.press = self.pointer.unwrap_or(self.middle());
    }

    /// Starts again from the first frame.
    pub fn replay(&mut self) {
        self.t = 0.0;
        self.rate = 1.0;
        self.eager = false;
        self.leaving = None;
    }

    pub fn phase(&self) -> Phase {
        let leave = if self.still { LEAVE_STILL } else { LEAVE };
        match self.leaving {
            Some(l) if l >= leave => Phase::Done,
            Some(_) => Phase::Leaving,
            None if self.still || self.t as f32 >= READY => Phase::Waiting,
            None => Phase::Intro,
        }
    }

    /// True while things move fast enough to want every frame the screen can
    /// show. When false, 25 to 30 a second are plenty.
    pub fn lively(&self) -> bool {
        let to = self.pointer.unwrap_or(self.follow);
        let moving = (to.0 - self.follow.0).hypot(to.1 - self.follow.1) > 0.5 * self.layout.dp;
        let fading = (self.presence - f32::from(self.pointer.is_some() as u8)).abs() > 0.02;
        matches!(self.phase(), Phase::Intro | Phase::Leaving)
            || (self.t as f32) < TYPED
            || moving
            || fading
    }

    fn middle(&self) -> P {
        (self.layout.w / 2.0, self.layout.h / 2.0)
    }

    /// Lets `dt` seconds pass.
    pub fn advance(&mut self, dt: f32) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        if let Some(l) = &mut self.leaving {
            *l += dt;
        }
        let ready = READY as f64;
        if self.t < ready {
            self.t += (dt * self.rate) as f64;
            if self.t >= ready && self.rate > 1.0 {
                // Back to the usual pace, without running on past the end.
                self.t = ready;
                self.rate = 1.0;
            }
        } else {
            self.t += dt as f64;
        }
        if self.eager && self.phase() == Phase::Waiting {
            self.eager = false;
            self.leave();
        }

        // The scene follows the pointer a little behind, at the same pace
        // whatever the frame rate, and comes to rest: then nothing has to be
        // drawn again on its account.
        let near = |rate: f32| 1.0 - (-rate * dt).exp();
        let ease = |from: f32, to: f32, rate: f32| {
            let v = lerp(from, to, near(rate));
            if (to - v).abs() < 0.002 { to } else { v }
        };
        if let Some(p) = self.pointer {
            let f = lerp_p(self.follow, p, near(14.0));
            let rest = (p.0 - f.0).hypot(p.1 - f.1) < 0.1 * self.layout.dp;
            self.follow = if rest { p } else { f };
        }
        self.presence = ease(
            self.presence,
            if self.pointer.is_some() { 1.0 } else { 0.0 },
            7.0,
        );
        let over = self.pointer.is_some_and(|p| {
            let c = self.layout.mark.at(MARK_MID);
            (p.0 - c.0).hypot(p.1 - c.1) < 185.0 * self.layout.mark.s
        });
        self.hover = ease(self.hover, if over { 1.0 } else { 0.0 }, 8.0);
    }

    /// Where to draw, if `out` has room for the window with `row` pixels from
    /// the start of one row to the start of the next.
    fn canvas<'a>(&self, out: &'a mut [u32], row: usize) -> Option<Canvas<'a>> {
        let (w, h) = self.size;
        let fits = w > 0 && h > 0 && row >= w && out.len() == row * h;
        fits.then_some(Canvas { out, w, h, row })
    }

    /// Draws the slide as it is now. `out` holds the window's pixels row by
    /// row from the top, `row` pixels from one row's start to the next (the
    /// window's width, or more where the screen wants its rows aligned). Each
    /// pixel is 0xAARRGGBB with the colours already multiplied by the alpha. A
    /// buffer that does not fit the window is left alone.
    pub fn render(&mut self, out: &mut [u32], row: usize) {
        let Some(to) = self.canvas(out, row) else {
            return;
        };
        // While everything moves, looking for what stood still is a waste.
        let mut kept = (!self.lively()).then(|| std::mem::take(&mut self.kept));
        // Little changes in a waiting frame, and there is time: two cores do.
        let threads = self
            .threads
            .min(if kept.is_some() { 2 } else { usize::MAX });
        paint(&self.frame(), to, threads, kept.as_mut());
        if let Some(kept) = kept {
            self.kept = kept;
        }
    }

    /// Draws a few lines of capitals on black in the slide's own lettering:
    /// what a preview shows where the terminal would be.
    pub fn render_note(&self, out: &mut [u32], row: usize, lines: &[&str]) {
        let Some(to) = self.canvas(out, row) else {
            return;
        };
        let l = &self.layout;
        let size = l.prompt.2;
        let black = Color(0.0, 0.0, 0.0);
        let shapes = lines
            .iter()
            .enumerate()
            .map(|(i, text)| {
                let mut segs = Vec::new();
                let x = 0.5 * (l.w - letters::width(text.chars().count(), size));
                letters::write(&mut segs, text, x, 0.5 * l.h + i as f32 * size * 3.0, size);
                Shape::Stroke {
                    segs,
                    half: (size * 0.06).max(0.6 * l.dp),
                    color: if i == 0 {
                        ORANGE
                    } else {
                        self.theme.palette().muted
                    },
                    alpha: 0.9,
                }
            })
            .collect();
        let frame = Frame {
            back: Backdrop {
                inner: black,
                outer: black,
                grid: black,
                lit: black,
                grid_alpha: 0.0,
                pitch: 100.0,
                hair: 1.0,
                shift: (0.0, 0.0),
                light: Light::default(),
            },
            shapes,
            glow: &self.shapes.glow,
            opacity: 1.0,
        };
        paint(&frame, to, self.threads, None);
    }

    // --------------------------------------------------------- the picture

    fn frame(&self) -> Frame<'_> {
        let l = &self.layout;
        let pal = self.theme.palette();
        // Standing still, the scene is the finished one.
        let t = if self.still { 60.0 } else { self.t as f32 };
        let out = self.leaving.unwrap_or(-1.0);
        let gone = |a: f32, b: f32| if self.still { 0.0 } else { progress(out, a, b) };

        // How far the pointer is from the middle, -1..1, for the lean.
        let lean = if self.still {
            (0.0, 0.0)
        } else {
            let k = self.presence * progress(t, FOLD, READY) * (1.0 - gone(0.0, 0.3));
            (
                (self.follow.0 / l.w * 2.0 - 1.0).clamp(-1.0, 1.0) * k,
                (self.follow.1 / l.h * 2.0 - 1.0).clamp(-1.0, 1.0) * k,
            )
        };
        let light = Light {
            x: self.follow.0,
            y: self.follow.1,
            r: (0.20 * l.w).clamp(120.0 * l.dp, 340.0 * l.dp),
            on: self.presence * (1.0 - gone(0.3, 0.8)),
        };

        let mut s = Vec::with_capacity(512);
        self.crosshair(&mut s, light);
        self.rush(&mut s, t, &pal);
        self.opening_chart(&mut s, t, &pal);
        self.field(&mut s, t, out, lean, light, &pal);
        self.tape(&mut s, t, &pal);
        // Below the monogram, the name is in the way of the unfolding Z.
        let clear = if l.stacked { 0.14 } else { 0.25 };
        self.name(&mut s, t, gone(0.0, clear), lean);
        self.mark(&mut s, t, out, lean, light, &pal);
        self.prompt(&mut s, t, gone(0.0, 0.18), &pal);

        let opacity = match self.leaving {
            Some(l) if self.still => 1.0 - progress(l, 0.0, LEAVE_STILL),
            Some(l) => 1.0 - progress(l, 0.62, LEAVE).powi(2),
            None => 1.0,
        };
        Frame {
            back: Backdrop {
                inner: pal.inner,
                outer: pal.outer,
                grid: pal.grid,
                lit: TEAL,
                grid_alpha: 0.85 * progress(t, 0.0, 0.6),
                pitch: (80.0 * l.u).max(28.0 * l.dp),
                hair: l.dp,
                shift: (
                    l.w * 0.5 - lean.0 * 5.0 * l.dp,
                    l.h * 0.445 - lean.1 * 5.0 * l.dp,
                ),
                light,
            },
            shapes: s,
            glow: &self.shapes.glow,
            opacity,
        }
    }

    /// Two dashed lines through the pointer, as on a chart.
    fn crosshair(&self, s: &mut Vec<Shape>, light: Light) {
        let l = &self.layout;
        if light.on < 0.01 {
            return;
        }
        let (dash, gap, thin) = (4.0 * l.dp, 7.0 * l.dp, l.dp);
        let mut lay = |along: f32, down: bool| {
            let from = along - dash / 2.0;
            let far = ((along - if down { light.y } else { light.x }).abs() / (1.6 * light.r))
                .clamp(0.0, 1.0);
            let alpha = light.on * lerp(0.42, 0.07, far);
            let (x0, y0, x1, y1) = if down {
                let x = light.x - thin / 2.0;
                (x, from, x + thin, from + dash)
            } else {
                let y = light.y - thin / 2.0;
                (from, y, from + dash, y + thin)
            };
            s.push(Shape::Rect {
                x0,
                y0,
                x1,
                y1,
                color: TEAL,
                alpha,
            });
        };
        let step = dash + gap;
        for i in 0..=(l.w / step) as usize {
            lay(i as f32 * step, false);
        }
        for i in 0..=(l.tape / step) as usize {
            lay(i as f32 * step, true);
        }
    }

    /// The opening: rows of symbols running both ways.
    fn rush(&self, s: &mut Vec<Shape>, t: f32, pal: &Palette) {
        let l = &self.layout;
        if t > RUSH_OUT + 0.7 {
            return;
        }
        const ROWS: usize = 7;
        let size = 31.0 * l.u;
        let step = size * letters::ADVANCE;
        for i in 0..ROWS {
            let d = i as f32 * 0.045;
            let alpha = 0.9
                * progress(t, 0.02 + d, 0.26 + d)
                * (1.0 - progress(t, RUSH_OUT + d * 0.6, RUSH_OUT + 0.42 + d * 0.6));
            if alpha <= 0.0 {
                continue;
            }
            let speed = (620.0 + ((i * 137) % 5) as f32 * 85.0) * 1.5 * l.u;
            let way = if i % 2 == 0 { -1.0 } else { 1.0 };
            let y = l.h * (0.139 + 0.125 * i as f32) + size * 0.3;
            let (mut pale, mut teal) = (Vec::new(), Vec::new());
            // Far enough to the left that a row running right never shows its end.
            let mut x = way * speed * t - if way > 0.0 { 1.4 * speed } else { 40.0 * l.u };
            let mut n = i * 7;
            while x < l.w {
                let name = SYMBOLS[(hash(n as i64 * 31 + 5) * SYMBOLS.len() as f32) as usize];
                if x + 4.0 * step > 0.0 {
                    let to = if n % 3 == 1 { &mut teal } else { &mut pale };
                    letters::write(to, name, x, y, size);
                }
                x += (name.len() as f32 + 2.2) * step;
                n += 1;
            }
            for (segs, color) in [(pale, pal.symbol), (teal, TEAL)] {
                s.push(Shape::Stroke {
                    segs,
                    half: size * 0.062,
                    color,
                    alpha,
                });
            }
        }
    }

    fn chart_at(&self, u: f32, v: f32) -> P {
        let [x0, y0, x1, y1] = self.layout.chart;
        (lerp(x0, x1, u), lerp(y1, y0, v))
    }

    /// The chart that draws itself, and lets its candles fall.
    fn opening_chart(&self, s: &mut Vec<Shape>, t: f32, pal: &Palette) {
        if !(CHART - 0.2..FOLD + 0.6).contains(&t) {
            return;
        }
        let l = &self.layout;
        let axis =
            0.9 * progress(t, CHART - 0.15, CHART + 0.2) * (1.0 - progress(t, FOLD, FOLD + 0.4));
        let thin = (1.5 * l.u).max(l.dp * 0.75);
        let (x0, x1) = (l.chart[0] - 0.02 * l.w, l.chart[2] + 0.02 * l.w);
        for k in 0..6 {
            let y = lerp(l.chart[1], l.chart[3], k as f32 / 5.0);
            let step = (12.0 * l.u).max(8.0 * l.dp);
            for i in 0..((x1 - x0) / step) as usize {
                let x = x0 + i as f32 * step;
                s.push(Shape::Rect {
                    x0: x,
                    y0: y,
                    x1: x + step * 0.28,
                    y1: y + thin,
                    color: pal.axis,
                    alpha: axis,
                });
            }
        }
        let room = (l.chart[2] - l.chart[0]) / (CANDLES - 1) as f32;
        let drop = progress(t, FOLD - 0.08, FOLD + 0.42);
        for (i, c) in self.shapes.candles.iter().enumerate() {
            let u = i as f32 / (CANDLES - 1) as f32;
            let start = lerp(CHART + 0.05, CHART_DRAWN - 0.22, u);
            let come = ease_out(progress(t, start, start + 0.22));
            // They let go one after another, left to right.
            let fall = progress(drop, 0.35 * u, 0.35 * u + 0.65);
            let alpha = come * (1.0 - fall);
            if alpha <= 0.0 {
                continue;
            }
            let dy = (lerp(18.0, 0.0, come) + fall * fall * 70.0) * l.u;
            let x = self.chart_at(u, 0.0).0;
            let y = |v: f32| self.chart_at(0.0, v).1 + dy;
            let color = if c.close >= c.open { TEAL } else { pal.down };
            candle(
                s,
                x,
                [
                    y(c.high),
                    y(c.open.max(c.close)),
                    y(c.open.min(c.close)),
                    y(c.low),
                ],
                room * 0.55,
                (3.0 * l.u).max(l.dp),
                color,
                alpha,
            );
        }
    }

    /// The height of the live chart at a place along it, 0..1. The number of
    /// the candle may be anything; nothing is stored.
    fn price(i: f64) -> f32 {
        0.42 * noise(i * 0.05) + 0.30 * noise(i * 0.17 + 400.0) + 0.28 * noise(i * 0.61 + 900.0)
    }

    /// Where a smooth line through the live chart runs at a place `x` of the
    /// window: the average of the candles around it.
    fn field_y(&self, x: f32) -> f32 {
        let l = &self.layout;
        let i = (x / l.pitch) as f64 + self.drift();
        const AROUND: i32 = 6;
        let (mut sum, mut all) = (0.0, 0.0);
        for k in -AROUND..=AROUND {
            let weight = falloff((k * k) as f32, AROUND as f32 + 1.0);
            sum += weight * Self::price(i + k as f64 * 0.5);
            all += weight;
        }
        lerp(l.field.1, l.field.0, 0.12 + 0.76 * sum / all)
    }

    /// How many candles the live chart has moved along.
    fn drift(&self) -> f64 {
        if self.still { 0.0 } else { self.t * 0.55 }
    }

    /// The live chart under the logo. Candles near the pointer rise and light.
    fn field(&self, s: &mut Vec<Shape>, t: f32, out: f32, lean: P, light: Light, pal: &Palette) {
        let l = &self.layout;
        let show = progress(t, MOVED - 0.35, READY + 0.35);
        let (top, bottom) = l.field;
        if show <= 0.0 || bottom - top < 24.0 * l.dp {
            return;
        }
        let drift = self.drift();
        let (first, part) = (drift.floor(), drift.fract() as f32);
        let shift = -lean.0 * 9.0 * l.dp;
        let count = (l.w / l.pitch) as i64 + 4;
        for n in -2..count {
            let i = first + n as f64;
            let x = (n as f32 - part + 0.5) * l.pitch + shift;
            let u = x / l.w;
            // It comes up from the middle outward, and thins to the sides.
            let rise = ease_out(progress(
                show,
                (u - 0.5).abs() * 0.9,
                (u - 0.5).abs() * 0.9 + 0.5,
            ));
            let side = progress(u, -0.02, 0.22).min(progress(1.0 - u, -0.02, 0.22));
            if rise * side <= 0.0 {
                continue;
            }
            let (a, b) = (Self::price(i), Self::price(i + 1.0));
            let wick = |k: i64| 0.02 + 0.09 * hash(i as i64 * 2 + k);
            let y = |v: f32| lerp(bottom, top, 0.12 + 0.76 * v);
            let mid = y((a + b) / 2.0);

            let (dx, dy) = (x - light.x, (mid - light.y) * 0.55);
            let mut near = light.on * falloff(dx * dx + dy * dy, light.r * 0.85);
            if out >= 0.0 && !self.still {
                // The press sends a wave out along the chart.
                let far = (x - self.press.0).hypot((mid - self.press.1) * 0.5);
                let front = out * 2.0 * l.w;
                let ring = falloff((far - front).powi(2), 0.16 * l.w);
                // It swells up, rather than being there at once.
                near = near.max(ring * progress(out, 0.0, 0.1).powi(2));
            }
            // With motion reduced they light up where they stand.
            let moved = if self.still { 0.0 } else { near };
            let lift = moved * 12.0 * l.dp - (1.0 - rise) * 22.0 * l.dp;
            let stretch = 1.0 + 0.45 * moved;
            let up = b >= a;
            let color = if up {
                TEAL
            } else {
                pal.down.mix(ORANGE, near * 0.85)
            };
            let alpha = rise * side * lerp(if up { 0.34 } else { 0.42 }, 1.0, near);
            let place = |v: f32| mid + (y(v) - mid) * stretch - lift;
            let half = ((y(a) - y(b)).abs() / 2.0).max(1.2 * l.dp) * stretch;
            candle(
                s,
                x,
                [
                    place(a.max(b) + wick(0)),
                    mid - half - lift,
                    mid + half - lift,
                    place(a.min(b) - wick(1)),
                ],
                l.pitch * 0.52,
                l.dp * 1.25,
                color,
                alpha,
            );
        }
    }

    /// The strip along the bottom: symbols, slowly passing.
    fn tape(&self, s: &mut Vec<Shape>, t: f32, pal: &Palette) {
        let l = &self.layout;
        let come = progress(t, CHART - 0.1, CHART + 0.5);
        if l.tape >= l.h || come <= 0.0 {
            return;
        }
        let room = l.h - l.tape;
        let top = l.tape + (1.0 - ease_out(come)) * room;
        s.push(Shape::Rect {
            x0: 0.0,
            y0: top,
            x1: l.w,
            y1: l.h + room,
            color: pal.tape,
            alpha: 0.85 * come,
        });
        s.push(Shape::Rect {
            x0: 0.0,
            y0: top,
            x1: l.w,
            y1: top + l.dp,
            color: pal.tape_line,
            alpha: come,
        });
        let size = room * 0.24;
        let step = size * letters::ADVANCE;
        let gap = 3.0;
        let loop_len: f32 = SYMBOLS.iter().map(|n| (n.len() as f32 + gap) * step).sum();
        let run = if self.still {
            // Not moving, it starts with a whole symbol.
            -f64::from(gap / 2.0 * step)
        } else {
            self.t * 26.0 * l.dp as f64
        };
        let mut x = -((run % loop_len as f64) as f32);
        let y = top + room / 2.0 + size / 2.0;
        let (mut names, mut dots) = (Vec::new(), Vec::new());
        'all: loop {
            for name in SYMBOLS {
                if x > l.w {
                    break 'all;
                }
                let next = x + (name.len() as f32 + gap) * step;
                if next > 0.0 {
                    letters::write(&mut names, name, x, y, size);
                    let mid = next - (gap / 2.0) * step - step * 0.17;
                    dots.push([mid, y - size / 2.0, mid, y - size / 2.0]);
                }
                x = next;
            }
        }
        s.push(Shape::Stroke {
            segs: names,
            half: (size * 0.065).max(0.55 * l.dp),
            color: pal.muted,
            alpha: 0.75 * come,
        });
        s.push(Shape::Stroke {
            segs: dots,
            half: size * 0.11,
            color: TEAL,
            alpha: 0.55 * come,
        });
    }

    /// The word and the line under it, wiped in behind a caret.
    fn name(&self, s: &mut Vec<Shape>, t: f32, gone: f32, lean: P) {
        let l = &self.layout;
        let come = progress(t, NAME, NAMED);
        let alpha = progress(t, NAME, NAME + 0.12) * (1.0 - gone);
        if alpha <= 0.0 {
            return;
        }
        let u = ease_out(come);
        let xf = l
            .name
            .shift((lean.0 * 5.0 - gone * 14.0) * l.dp, lean.1 * 4.0 * l.dp);
        let (left, right) = (NAME_BOX[0] - 14.0, NAME_BOX[2] + 10.0);
        let edge = xf.at((lerp(left, right, u), 0.0)).0;
        let slide = -30.0 * (1.0 - u) * xf.s;
        s.push(Shape::Fill {
            segs: xf.shift(slide, 0.0).segs(&self.shapes.word),
            color: INK,
            alpha,
            wipe: (come < 1.0).then_some((edge, 10.0 * xf.s)),
        });
        let caret = progress(t, NAME, NAME + 0.1) * (1.0 - progress(t, NAMED - 0.16, NAMED + 0.04));
        if caret > 0.0 {
            s.push(Shape::Rect {
                x0: edge,
                y0: xf.at((0.0, 66.0)).1,
                x1: edge + 16.0 * xf.s,
                y1: xf.at((0.0, 172.0)).1,
                color: ORANGE,
                alpha: caret,
            });
        }
        let tag = ease_out(progress(t, NAMED - 0.18, NAMED + 0.27));
        s.push(Shape::Fill {
            segs: xf
                .shift(0.0, 14.0 * (1.0 - tag) * xf.s)
                .segs(&self.shapes.tag),
            color: ORANGE,
            alpha: tag * (1.0 - gone),
            wipe: None,
        });
    }

    /// The monogram: the price line, the Z it folds into, the J and the glow.
    fn mark(&self, s: &mut Vec<Shape>, t: f32, out: f32, lean: P, light: Light, pal: &Palette) {
        let l = &self.layout;
        if t < CHART + 0.05 {
            return;
        }
        let leave = |a: f32, b: f32| if self.still { 0.0 } else { progress(out, a, b) };
        let settle = ease_in_out(progress(t, MOVE, MOVED));
        // The glow breathes, in steps too small to see.
        let breath = if self.still {
            0.0
        } else {
            ((t * 1.5).sin() * 6.0).round() / 6.0
        };
        let swell = if self.still { 0.0 } else { self.hover * settle };
        let xf = Xf::mix(l.hero, l.mark, settle)
            .shift(lean.0 * 11.0 * l.dp, lean.1 * 8.0 * l.dp)
            .grow(1.0 + 0.02 * swell, MARK_MID);
        let z = self.shapes.z.map(|p| xf.at(p));
        let points = z.a.len();
        let half = (3.0 * l.u).max(1.1 * l.dp);

        // The glow snaps on as the J meets the Z, then settles.
        let snap = ease_out(progress(t, HOOKED - 0.05, HOOKED + 0.10));
        let calm = lerp(1.25, 0.72, progress(t, HOOKED + 0.10, READY));
        let glow = snap
            * (calm + 0.06 * breath * settle + 0.30 * self.hover)
            * (1.0 - leave(0.0, 0.06))
            * pal.glow;
        if glow > 0.0 {
            let g = xf.shift(-lean.0 * 4.0 * l.dp, -lean.1 * 3.0 * l.dp);
            let (x, y) = g.at(GLOW_FROM);
            s.push(Shape::Glow {
                x,
                y,
                cell: GLOW_CELL * g.s,
                color: GLOW,
                alpha: glow,
                light,
                lift: 0.55 * settle,
            });
        }

        // The ribbon. First the price line, drawn point by point...
        let flat: Vec<P> = if out >= 0.0 {
            // ...at the end, the line across the live chart.
            (0..points)
                .map(|i| {
                    let x = l.w * (-0.04 + 1.08 * i as f32 / (points - 1) as f32);
                    (x, self.field_y(x) - 10.0 * l.dp)
                })
                .collect()
        } else {
            self.shapes
                .line
                .iter()
                .enumerate()
                .map(|(i, v)| self.chart_at(i as f32 / (points - 1) as f32, *v))
                .collect()
        };
        let line = Ribbon::along(&flat, half);
        // ...then each point goes to its place in the Z, the first ones first.
        let fold = |i: usize| {
            let u = i as f32 / (points - 1) as f32;
            let come = progress(t, FOLD + 0.22 * u, FOLDED - 0.22 * (1.0 - u));
            let go = leave(0.05 + 0.10 * (1.0 - u), 0.50 + 0.10 * (1.0 - u));
            ease_in_out(come) * (1.0 - ease_in_out(go))
        };
        let folded = fold(0).min(fold(points - 1));
        let drawn = progress(t, CHART + 0.1, CHART_DRAWN);
        let ribbon = if folded >= 1.0 {
            z
        } else if drawn < 1.0 {
            Ribbon::along(&first_part(&flat, drawn), half)
        } else {
            let turn = |from: &[P], to: &[P]| -> Vec<P> {
                (0..points)
                    .map(|i| lerp_p(from[i], to[i], fold(i)))
                    .collect()
            };
            Ribbon {
                a: turn(&line.a, &z.a),
                b: turn(&line.b, &z.b),
            }
        };
        let lit = (1.0 - folded) * progress(t, CHART + 0.1, CHART + 0.3);
        if lit > 0.0 {
            let mid = ribbon.middle();
            s.push(Shape::Halo {
                segs: pieces(&mid),
                reach: (30.0 * l.u).max(12.0 * l.dp),
                color: ORANGE,
                alpha: 0.42 * lit,
            });
        }
        if drawn >= 1.0 && folded < 1.0 {
            // Where the line's two edges swap sides on their way, they meet:
            // its middle keeps it whole.
            let mid = ribbon.middle();
            s.push(Shape::Stroke {
                segs: pieces(&mid[1..points - 1]),
                half,
                color: ORANGE,
                alpha: 1.0,
            });
        }
        s.push(Shape::Fill {
            segs: ribbon.segs(),
            color: ORANGE,
            alpha: 1.0,
            wipe: None,
        });
        // The bright point that draws the line rides on its tip.
        let dot =
            progress(t, CHART + 0.1, CHART + 0.2) * (1.0 - progress(t, FOLD - 0.1, FOLD + 0.2));
        if dot > 0.0
            && let Some(&(x, y)) = ribbon.middle().last()
        {
            let r = (9.0 * l.u).max(3.0 * l.dp);
            s.push(Shape::Halo {
                segs: vec![[x, y, x, y]],
                reach: r * 5.0,
                color: ORANGE,
                alpha: 0.8 * dot,
            });
            s.push(Shape::Stroke {
                segs: vec![[x, y, x, y]],
                half: r,
                color: SPARK,
                alpha: dot,
            });
        }

        // The J, drawn along its own middle.
        let hook = ease_in_out(progress(t, HOOK, HOOKED)) * (1.0 - ease_in_out(leave(0.0, 0.30)));
        let segs = if hook >= 1.0 {
            xf.segs(&self.shapes.j)
        } else if hook > 0.0 {
            let line: Vec<P> = first_part(&self.shapes.j_line, hook)
                .into_iter()
                .map(|p| xf.at(p))
                .collect();
            Ribbon::along(&line, J_HALF * xf.s).segs()
        } else {
            return;
        };
        s.push(Shape::Fill {
            segs,
            color: ORANGE,
            alpha: 1.0,
            wipe: None,
        });
    }

    /// The typed line: a prompt, a welcome, and what to do.
    fn prompt(&self, s: &mut Vec<Shape>, t: f32, gone: f32, pal: &Palette) {
        let l = &self.layout;
        let (x, y, size) = l.prompt;
        if t < READY - 0.25 || gone >= 1.0 {
            return;
        }
        let step = size * letters::ADVANCE;
        let half = (size * 0.06).max(0.6 * l.dp);
        let alpha = 1.0 - gone;
        let long = 2
            + PROMPT.len()
            + if l.hint.is_empty() {
                0
            } else {
                3 + l.hint.len()
            };
        let typed = (progress(t, READY - 0.05, TYPED) * long as f32) as usize;
        let mut put = |text: &str, from: usize, color: Color, a: f32| {
            let n = typed.saturating_sub(from).min(text.len());
            if n > 0 {
                let mut segs = Vec::new();
                letters::write(&mut segs, &text[..n], x + from as f32 * step, y, size);
                s.push(Shape::Stroke {
                    segs,
                    half,
                    color,
                    alpha: a * alpha,
                });
            }
        };
        put(">", 0, ORANGE, 1.0);
        put(PROMPT, 2, INK, 0.95);
        put(l.hint, 2 + PROMPT.len() + 3, pal.muted, 0.9);
        // The caret stays lit while it types, then blinks.
        let blink = self.still || t < TYPED || (t - TYPED) % 1.06 < 0.62;
        if blink {
            let cx = x + (typed as f32 + 0.25) * step;
            s.push(Shape::Rect {
                x0: cx,
                y0: y - size * 1.06,
                x1: cx + size * 0.62,
                y1: y + size * 0.08,
                color: ORANGE,
                alpha,
            });
        }
    }
}

/// One candle: `y` holds the top of the wick, the body's top and bottom, and
/// the bottom of the wick.
fn candle(s: &mut Vec<Shape>, x: f32, y: [f32; 4], body: f32, wick: f32, color: Color, alpha: f32) {
    let mut lay = |x0: f32, y0: f32, x1: f32, y1: f32| {
        if y1 > y0 {
            s.push(Shape::Rect {
                x0,
                y0,
                x1,
                y1,
                color,
                alpha,
            });
        }
    };
    // The wick stops at the body, so a faint candle has no darker middle.
    let (top, bottom) = (y[1], y[2].max(y[1] + 1.0));
    lay(x - wick / 2.0, y[0], x + wick / 2.0, top);
    lay(x - wick / 2.0, bottom, x + wick / 2.0, y[3]);
    lay(x - body / 2.0, top, x + body / 2.0, bottom);
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn slide(w: u32, h: u32, scale: f32) -> Slide {
        let mut s = Slide::new();
        s.resize(w, h, scale);
        s
    }

    fn run(s: &mut Slide, seconds: f32) {
        for _ in 0..(seconds / DT).round() as u32 {
            s.advance(DT);
        }
    }

    fn picture(s: &mut Slide) -> Vec<u32> {
        let mut out = vec![0; s.size.0 * s.size.1];
        s.render(&mut out, s.size.0);
        out
    }

    /// The same moment drawn from nothing, on one core.
    fn afresh(s: &Slide) -> Vec<u32> {
        let mut out = vec![0; s.size.0 * s.size.1];
        let to = s.canvas(&mut out, s.size.0);
        if let Some(to) = to {
            paint(&s.frame(), to, 1, None);
        }
        out
    }

    #[test]
    fn it_forms_waits_opens_and_goes() {
        let mut s = slide(640, 400, 1.0);
        assert_eq!(s.phase(), Phase::Intro);
        run(&mut s, READY + 0.1);
        assert_eq!(s.phase(), Phase::Waiting);
        run(&mut s, 600.0);
        assert_eq!(s.phase(), Phase::Waiting, "it never leaves by itself");
        s.press();
        assert_eq!(s.phase(), Phase::Leaving);
        s.press();
        run(&mut s, LEAVE + 0.1);
        assert_eq!(s.phase(), Phase::Done);
        assert!(picture(&mut s).iter().all(|p| *p == 0), "nothing is left");
        s.replay();
        assert_eq!(s.phase(), Phase::Intro);
        assert_eq!(picture(&mut s), picture(&mut slide(640, 400, 1.0)));
    }

    #[test]
    fn a_press_hurries_and_a_second_one_opens() {
        let mut s = slide(640, 400, 1.0);
        run(&mut s, 1.0);
        s.press();
        assert_eq!(s.phase(), Phase::Intro);
        run(&mut s, HURRY + 0.05);
        assert_eq!(s.phase(), Phase::Waiting);
        run(&mut s, 3.0);
        assert_eq!(s.phase(), Phase::Waiting, "one press only hurries");

        let mut s = slide(640, 400, 1.0);
        run(&mut s, 1.0);
        s.press();
        s.press();
        run(&mut s, HURRY + 0.05);
        assert_eq!(s.phase(), Phase::Leaving);
        run(&mut s, LEAVE);
        assert_eq!(s.phase(), Phase::Done);
    }

    #[test]
    fn a_press_at_any_moment_leads_on() {
        for i in 0..100 {
            let mut s = slide(64, 40, 1.0);
            run(&mut s, i as f32 * 0.05);
            s.press();
            run(&mut s, HURRY + 0.05);
            assert_ne!(s.phase(), Phase::Intro, "pressed at {}", i as f32 * 0.05);
        }
    }

    #[test]
    fn reused_bands_look_as_if_drawn_afresh() {
        let mut s = slide(480, 320, 1.0);
        let step = |s: &mut Slide, n: usize, what: &str| {
            for i in 0..n {
                s.advance(1.0 / 25.0);
                assert!(picture(s) == afresh(s), "{what}, frame {i}");
            }
        };
        step(&mut s, 130, "intro and on");
        s.pointer(Some((150.0, 130.0)));
        step(&mut s, 60, "pointer on the logo");
        s.set_theme(Theme::Navy);
        step(&mut s, 5, "other colours");
        s.pointer(None);
        step(&mut s, 60, "pointer gone");
        s.resize(320, 480, 1.0);
        step(&mut s, 30, "other shape, same number of pixels");
        s.set_still(true);
        step(&mut s, 5, "standing still");
        s.set_still(false);
        s.press();
        step(&mut s, 30, "leaving");
        s.replay();
        step(&mut s, 130, "again");
    }

    #[test]
    fn a_waiting_slide_redraws_little() {
        let mut s = slide(1440, 900, 1.0);
        run(&mut s, 10.0);
        let mut redrawn = 0;
        let mut all = 0;
        picture(&mut s);
        for _ in 0..100 {
            let before = s.kept.marks.clone();
            s.advance(1.0 / 25.0);
            picture(&mut s);
            all += before.len();
            redrawn += before
                .iter()
                .zip(&s.kept.marks)
                .filter(|(a, b)| a != b)
                .count();
        }
        assert!(redrawn * 2 < all, "{redrawn} of {all} bands");
    }

    #[test]
    fn any_number_of_cores_draws_the_same() {
        let mut s = slide(500, 333, 1.0);
        s.pointer(Some((200.0, 250.0)));
        for _ in 0..70 {
            run(&mut s, 0.1);
            s.set_threads(7);
            assert!(picture(&mut s) == afresh(&s));
        }
    }

    #[test]
    fn it_covers_the_window_until_it_leaves() {
        let mut s = slide(500, 333, 1.0);
        for _ in 0..60 {
            run(&mut s, 0.1);
            assert!(picture(&mut s).iter().all(|p| p >> 24 == 255));
        }
    }

    #[test]
    fn colours_never_outshine_their_alpha() {
        let mut s = slide(300, 200, 1.0);
        run(&mut s, 6.0);
        s.press();
        for _ in 0..60 {
            s.advance(DT);
            for p in picture(&mut s) {
                let a = p >> 24;
                assert!(
                    (p >> 16 & 255) <= a && (p >> 8 & 255) <= a && (p & 255) <= a,
                    "{p:08x}"
                );
            }
        }
    }

    #[test]
    fn odd_windows_are_no_trouble() {
        for (w, h, scale) in [
            (0, 0, 1.0),
            (0, 50, 1.0),
            (1, 1, 1.0),
            (1, 1200, 2.0),
            (1600, 1, 1.0),
            (7, 25, f32::NAN),
            (360, 240, 1.0),
            (200, 100, 0.0),
            (120, 90, 1e9),
        ] {
            let mut s = slide(w, h, scale);
            for at in [
                Some((1e9, -1e9)),
                Some((f32::NAN, 3.0)),
                Some((0.0, 0.0)),
                None,
            ] {
                s.replay();
                s.pointer(at);
                for i in 0..16 {
                    run(&mut s, 0.4);
                    picture(&mut s);
                    if i == 13 {
                        s.press();
                    }
                }
                let mut out = vec![0; s.size.0 * s.size.1];
                s.render_note(
                    &mut out,
                    s.size.0,
                    &["A", "LONGER LINE THAN FITS IN A SMALL WINDOW"],
                );
            }
        }
    }

    #[test]
    fn a_buffer_of_another_size_is_left_alone() {
        let mut s = slide(64, 40, 1.0);
        let mut out = vec![7; 64 * 39];
        s.render(&mut out, 64);
        s.render(&mut out, 0);
        s.render(&mut out, 63);
        assert!(out.iter().all(|p| *p == 7));
    }

    #[test]
    fn odd_times_are_no_trouble() {
        let mut s = slide(64, 40, 1.0);
        for dt in [f32::NAN, -1.0, 0.0, f32::INFINITY] {
            s.advance(dt);
        }
        assert_eq!(s.phase(), Phase::Intro);
        s.advance(1e6);
        assert_eq!(s.phase(), Phase::Waiting);
        picture(&mut s);
    }

    #[test]
    fn with_motion_reduced_it_is_simply_there() {
        let mut s = slide(480, 320, 1.0);
        s.set_still(true);
        assert_eq!(s.phase(), Phase::Waiting);
        let one = picture(&mut s);
        run(&mut s, 7.3);
        assert!(one == picture(&mut s), "nothing moves");
        s.press();
        run(&mut s, LEAVE_STILL + 0.05);
        assert_eq!(s.phase(), Phase::Done);
    }

    #[test]
    fn with_motion_reduced_the_pointer_moves_nothing() {
        // Where everything solid stands.
        let places = |s: &Slide| -> Vec<Vec<[f32; 4]>> {
            let place = |shape: &Shape| match shape {
                Shape::Fill { segs, .. } => Some(segs.clone()),
                Shape::Rect { x0, y0, x1, y1, .. } => Some(vec![[*x0, *y0, *x1, *y1]]),
                _ => None,
            };
            s.frame().shapes.iter().filter_map(place).collect()
        };
        let mut s = slide(1440, 900, 1.0);
        s.set_still(true);
        let before = places(&s);
        assert!(before.len() > 50);
        // On the logo, and on the chart.
        for at in [(430.0, 320.0), (720.0, 700.0)] {
            s.pointer(Some(at));
            run(&mut s, 1.0);
            // The light and the crosshair may come on top.
            let after = places(&s);
            for one in &before {
                assert!(after.contains(one), "{one:?} moved");
            }
        }
    }

    /// How strongly orange the strongest pixel of a column is, 0..255.
    fn orange(out: &[u32], w: usize, x: usize) -> u32 {
        let red_over_blue = |p: &u32| (p >> 16 & 255).saturating_sub(p & 255);
        out[x..]
            .iter()
            .step_by(w)
            .map(red_over_blue)
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn the_line_stays_whole_while_it_folds() {
        let mut s = slide(1440, 900, 1.0);
        run(&mut s, FOLD);
        while (s.t as f32) < FOLDED {
            let out = picture(&mut s);
            // The Z ends up between these; the line spans more at first.
            for x in 650..840 {
                let o = orange(&out, 1440, x);
                assert!(o > 180, "{o} at {x}, {} s", s.t);
            }
            s.advance(DT);
        }
    }

    #[test]
    fn nothing_leaps_when_the_terminal_opens() {
        let mut s = slide(1440, 900, 1.0);
        run(&mut s, 10.0);
        let before = picture(&mut s);
        s.press();
        s.advance(DT);
        let after = picture(&mut s);
        // Only the live chart: the logo and the prompt start to leave at once.
        let rows = 640 * 1440..840 * 1440;
        let far =
            |p: u32, q: u32| (0..3).any(|k| (p >> (8 * k) & 255).abs_diff(q >> (8 * k) & 255) > 40);
        let leapt = before[rows.clone()]
            .iter()
            .zip(&after[rows])
            .filter(|(p, q)| far(**p, **q))
            .count();
        assert!(leapt < 200, "{leapt} pixels");
    }

    #[test]
    fn longer_rows_hold_the_same_picture() {
        let mut s = slide(301, 211, 1.0);
        for _ in 0..70 {
            run(&mut s, 0.1);
            let mut out = vec![7; 320 * 211];
            s.render(&mut out, 320);
            let whole = afresh(&s);
            for (y, line) in out.chunks(320).enumerate() {
                assert!(line[..301] == whole[y * 301..(y + 1) * 301]);
                assert!(line[301..].iter().all(|p| *p == 7), "past the edge");
            }
        }
    }
}
