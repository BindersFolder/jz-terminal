pub fn margin_interest(borrowed: f64, rate: f64, nights: f64) -> f64 {
    if borrowed <= 0.0 {
        return 0.0;
    }
    borrowed * rate / 360.0 * nights
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_weekend_loan() {
        assert!((margin_interest(1000.0, 0.055, 3.0) - 0.458_333_333).abs() < 1e-6);
        assert_eq!(margin_interest(-5.0, 0.055, 1.0), 0.0);
    }
}
