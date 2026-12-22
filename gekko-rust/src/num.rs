//! Numbers as Python writes them.
//!
//! GEKKO writes numbers into the APMonitor files with Python's `str()`.
//! An integer prints as `5` and a float as `5.0`, so the two are kept
//! apart here to produce the same text.

use std::fmt;

/// A number that remembers whether it was given as an integer or a float.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Num {
    /// Written without a decimal point, as Python writes an `int`.
    Int(i64),
    /// Written as Python's `repr` of a `float`.
    Float(f64),
}

impl Num {
    /// The value as a float.
    pub fn as_f64(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
        }
    }

    /// True for a number given as an integer.
    pub fn is_int(self) -> bool {
        matches!(self, Num::Int(_))
    }

    /// The text Python's `str()` gives for this number.
    pub fn py(self) -> String {
        match self {
            Num::Int(i) => i.to_string(),
            Num::Float(f) => float_repr(f),
        }
    }
}

impl fmt::Display for Num {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.py())
    }
}

macro_rules! num_from_int {
    ($($t:ty),*) => {$(
        impl From<$t> for Num {
            fn from(v: $t) -> Num { Num::Int(v as i64) }
        }
    )*};
}
num_from_int!(i8, i16, i32, i64, u8, u16, u32, usize);

impl From<f64> for Num {
    fn from(v: f64) -> Num {
        Num::Float(v)
    }
}

impl From<f32> for Num {
    fn from(v: f32) -> Num {
        Num::Float(v as f64)
    }
}

impl From<bool> for Num {
    fn from(v: bool) -> Num {
        Num::Int(v as i64)
    }
}

/// Python's `repr` of a float: the shortest digits that read back to the
/// same value, in scientific form when the exponent is below -4 or at
/// least 16.
pub fn float_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_string();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0" } else { "0.0" }.to_string();
    }
    let sci = format!("{:e}", x);
    let (mantissa, exponent) = sci.split_once('e').expect("exponent form");
    let exponent: i32 = exponent.parse().expect("exponent");
    let digits: String = mantissa.chars().filter(|c| c.is_ascii_digit()).collect();
    let count = digits.len() as i32;
    let mut out = String::new();
    if x < 0.0 {
        out.push('-');
    }
    if !(-4..16).contains(&exponent) {
        out.push_str(&digits[..1]);
        if count > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if exponent < 0 { '-' } else { '+' });
        out.push_str(&format!("{:02}", exponent.abs()));
    } else if exponent < 0 {
        out.push_str("0.");
        for _ in 0..(-exponent - 1) {
            out.push('0');
        }
        out.push_str(&digits);
    } else if count <= exponent + 1 {
        out.push_str(&digits);
        for _ in 0..(exponent + 1 - count) {
            out.push('0');
        }
        out.push_str(".0");
    } else {
        let split = (exponent + 1) as usize;
        out.push_str(&digits[..split]);
        out.push('.');
        out.push_str(&digits[split..]);
    }
    out
}

/// Evenly spaced values from `start` to `stop`, both included, as
/// `numpy.linspace` computes them.
pub fn linspace(start: f64, stop: f64, count: usize) -> Vec<f64> {
    match count {
        0 => Vec::new(),
        1 => vec![start],
        _ => {
            let step = (stop - start) / (count - 1) as f64;
            let mut out: Vec<f64> = (0..count).map(|i| start + i as f64 * step).collect();
            out[count - 1] = stop;
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_print_as_python_prints_them() {
        let cases: [(f64, &str); 22] = [
            (1.0, "1.0"),
            (0.5, "0.5"),
            (0.1, "0.1"),
            (-2.5, "-2.5"),
            (40.0, "40.0"),
            (100000.0, "100000.0"),
            (123456789.125, "123456789.125"),
            (1e-6, "1e-06"),
            (1.5e-7, "1.5e-07"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (1e15, "1000000000000000.0"),
            (1e16, "1e+16"),
            (1e20, "1e+20"),
            (-1e20, "-1e+20"),
            (1.23456789e-40, "1.23456789e-40"),
            (0.6000000000000001, "0.6000000000000001"),
            (0.1 + 0.2, "0.30000000000000004"),
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
        ];
        for (value, text) in cases {
            assert_eq!(float_repr(value), text);
        }
        assert_eq!(float_repr(f64::NAN), "nan");
    }

    #[test]
    fn integers_print_without_a_decimal_point() {
        assert_eq!(Num::from(5).py(), "5");
        assert_eq!(Num::from(-3).py(), "-3");
        assert_eq!(Num::from(5.0).py(), "5.0");
    }

    #[test]
    fn linspace_matches_numpy() {
        assert_eq!(linspace(0.0, 1.0, 6)[3], 0.6000000000000001);
        assert_eq!(linspace(0.0, 20.0, 11), vec![0.0, 2.0, 4.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0]);
        assert_eq!(linspace(2.0, 3.0, 1), vec![2.0]);
        assert!(linspace(0.0, 1.0, 0).is_empty());
    }
}
