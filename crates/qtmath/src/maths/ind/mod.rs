pub mod averages;
pub mod momentum;
pub mod trend;
pub mod volume;

use super::registry::Calc;

pub fn calcs() -> Vec<(&'static str, Calc)> {
    let mut v = Vec::new();
    v.extend_from_slice(averages::CALCS);
    v.extend_from_slice(momentum::CALCS);
    v.extend_from_slice(trend::CALCS);
    v.extend_from_slice(volume::CALCS);
    v
}
