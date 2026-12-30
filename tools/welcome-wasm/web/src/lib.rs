//! The welcome slide for a web page: plain functions a script can call, and a
//! picture in the byte order a canvas takes.

use jz_welcome_slide::{Phase, Slide};
use std::cell::RefCell;

struct State {
    slide: Slide,
    w: usize,
    drawn: Vec<u32>,
    shown: Vec<u8>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with<R: Default>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with_borrow_mut(|s| s.as_mut().map(f).unwrap_or_default())
}

/// `still`: the reader asked for less motion.
#[unsafe(no_mangle)]
pub extern "C" fn start(still: u32) {
    let mut slide = Slide::new();
    slide.set_threads(1);
    slide.set_touch(true);
    slide.set_still(still != 0);
    STATE.set(Some(State {
        slide,
        w: 0,
        drawn: vec![],
        shown: vec![],
    }));
}

/// The picture's size in pixels and how many make a point. Gives where its
/// bytes will be, `w * h * 4` of them: red, green, blue, alpha.
#[unsafe(no_mangle)]
pub extern "C" fn size(w: u32, h: u32, scale: f32) -> *const u8 {
    let (w, h) = (w.clamp(1, 4096), h.clamp(1, 4096));
    STATE.with_borrow_mut(|s| {
        let Some(s) = s else {
            return std::ptr::null();
        };
        s.slide.resize(w, h, scale);
        s.w = w as usize;
        s.drawn = vec![0; (w * h) as usize];
        s.shown = vec![0; (w * h * 4) as usize];
        s.shown.as_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pointer(x: f32, y: f32, on: u32) {
    with(|s| s.slide.pointer((on != 0).then_some((x, y))));
}

#[unsafe(no_mangle)]
pub extern "C" fn press() {
    with(|s| s.slide.press());
}

/// Lets `dt` seconds pass and draws. 0 intro, 1 waiting, 2 leaving, 3 done.
#[unsafe(no_mangle)]
pub extern "C" fn frame(dt: f32) -> u32 {
    with(|s| {
        s.slide.advance(dt);
        let phase = s.slide.phase();
        if phase != Phase::Done && s.w > 0 {
            s.slide.render(&mut s.drawn, s.w);
            to_canvas(&s.drawn, &mut s.shown);
        }
        match phase {
            Phase::Intro => 0,
            Phase::Waiting => 1,
            Phase::Leaving => 2,
            Phase::Done => 3,
        }
    })
}

/// 0xAARRGGBB with the colours multiplied by the alpha, to the bytes red,
/// green, blue, alpha with them not.
fn to_canvas(from: &[u32], to: &mut [u8]) {
    for (p, out) in from.iter().zip(to.as_chunks_mut::<4>().0) {
        let [b, g, r, a] = p.to_le_bytes();
        let up = |c: u8| match a {
            255 | 0 => c,
            _ => ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8,
        };
        *out = [up(r), up(g), up(b), a];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_go_in_the_order_a_canvas_takes() {
        let mut out = [9; 12];
        to_canvas(&[0xFF11_2233, 0x8010_2040, 0], &mut out);
        assert_eq!(out, [0x11, 0x22, 0x33, 0xFF, 32, 64, 128, 0x80, 0, 0, 0, 0]);
    }

    #[test]
    fn it_plays_waits_leaves_and_ends() {
        start(0);
        assert!(!size(195, 422, 0.5).is_null());
        assert_eq!(frame(0.1), 0);
        let mut t = 0;
        while frame(0.1) == 0 {
            t += 1;
            assert!(t < 100);
        }
        assert_eq!(frame(0.1), 1);
        with(|s| {
            assert!(
                s.shown
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[0] > 200 && p[3] == 255)
            )
        });
        press();
        assert_eq!(frame(0.1), 2);
        assert_eq!(frame(5.0), 3);
    }

    #[test]
    fn before_a_start_nothing_happens() {
        std::thread::spawn(|| {
            press();
            pointer(1.0, 1.0, 1);
            assert_eq!(frame(1.0), 0);
            assert!(size(10, 10, 1.0).is_null());
        })
        .join()
        .unwrap();
    }
}
