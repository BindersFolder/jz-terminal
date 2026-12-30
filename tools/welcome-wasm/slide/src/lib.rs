//! The JZ Terminal welcome slide.
//!
//! The terminal's logo as a short moving scene: symbols rush past, a chart
//! draws itself, its price line folds into the Z, the J hooks on, the name
//! follows. Then it waits, alive: the logo leans to the pointer, the candles
//! under it rise and light up. A press opens the terminal; the Z unfolds back
//! into the price line and the slide clears away.
//!
//! Every pixel is worked out here. The crate has no dependencies, no unsafe
//! code, no pictures and no fonts, and knows nothing of windows: a host tells
//! it the size, the time that has passed and what the pointer does, and gets a
//! buffer of pixels back.
//!
//! No prices are shown, because none would be real: the chart is a drawing,
//! with no scale and no name on it, and the symbols carry no numbers.

#![forbid(unsafe_code)]

mod art;
mod letters;
mod math;
mod paint;
mod path;
mod scene;

pub use scene::{Phase, Slide, Theme};
