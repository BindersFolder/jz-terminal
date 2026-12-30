#![allow(
    clippy::excessive_precision,
    clippy::approx_constant,
    clippy::neg_cmp_op_on_partial_ord,
    clippy::needless_range_loop,
    clippy::if_same_then_else,
    clippy::collapsible_if,
    clippy::eq_op,
    clippy::should_implement_trait,
    clippy::type_complexity
)]

pub mod jsjson;
pub mod json;
pub mod jsval;
pub mod maths;
pub mod series;

pub use maths::engine::Maths;
pub use maths::{Candle, Customs, JsVal, MathsError, NoCustoms};
