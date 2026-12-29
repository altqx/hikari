pub use libhss::types::{ArithmeticError, Checked, checked_add, checked_mul, checked_sub};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rounding {
    Floor,
    Ceil,
    NearestTiesAway,
}

/// Computes `round(a * b / (c * d))` using exact 128-bit intermediate arithmetic.
#[inline]
pub fn mul_div(a: i64, b: i64, c: i64, d: i64, rounding: Rounding) -> Checked<i64> {
    if c == 0 || d == 0 {
        return Err(ArithmeticError::DivisionByZero);
    }
    if c < 0 || d < 0 {
        return Err(ArithmeticError::InvalidRate);
    }
    let num = i128::from(a) * i128::from(b);
    let den = i128::from(c) * i128::from(d);
    let mut q = num / den;
    let r = num % den;
    if r != 0 {
        match rounding {
            Rounding::Floor => {
                if num < 0 {
                    q -= 1;
                }
            }
            Rounding::Ceil => {
                if num > 0 {
                    q += 1;
                }
            }
            Rounding::NearestTiesAway => {
                if r.unsigned_abs() * 2 >= den.unsigned_abs() {
                    q += if num < 0 { -1 } else { 1 };
                }
            }
        }
    }
    i64::try_from(q).map_err(|_| ArithmeticError::Overflow)
}
