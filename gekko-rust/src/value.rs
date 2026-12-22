//! Values of parameters and variables, and the record of what changed.
//!
//! Only values that changed since the last solve are written to the data
//! file, so each value keeps track of whether all of it, some of it or
//! none of it was set.

use std::ops::Deref;

use crate::num::Num;

/// A number or an array of numbers given as a value.
///
/// Made from a number, a `Vec`, a slice or an array. An array of integers
/// is written to the data file without decimal points, as Python writes a
/// list of `int`.
#[derive(Clone, Debug)]
pub struct Series {
    pub(crate) data: Vec<f64>,
    pub(crate) scalar: bool,
    pub(crate) int: bool,
}

impl Series {
    fn from_numbers<T: Into<Num>>(items: impl IntoIterator<Item = T>) -> Series {
        let mut int = true;
        let data: Vec<f64> = items
            .into_iter()
            .map(|item| {
                let n: Num = item.into();
                int &= n.is_int();
                n.as_f64()
            })
            .collect();
        Series { data, scalar: false, int }
    }
}

macro_rules! series_from_scalar {
    ($($t:ty),*) => {$(
        impl From<$t> for Series {
            fn from(v: $t) -> Series {
                let n = Num::from(v);
                Series { data: vec![n.as_f64()], scalar: true, int: n.is_int() }
            }
        }
    )*};
}
series_from_scalar!(Num, f64, f32, i8, i16, i32, i64, u8, u16, u32, usize, bool);

impl<T: Into<Num>> From<Vec<T>> for Series {
    fn from(v: Vec<T>) -> Series {
        Series::from_numbers(v)
    }
}

impl<T: Into<Num> + Copy> From<&Vec<T>> for Series {
    fn from(v: &Vec<T>) -> Series {
        Series::from_numbers(v.iter().copied())
    }
}

impl<T: Into<Num> + Copy> From<&[T]> for Series {
    fn from(v: &[T]) -> Series {
        Series::from_numbers(v.iter().copied())
    }
}

impl<T: Into<Num>, const N: usize> From<[T; N]> for Series {
    fn from(v: [T; N]) -> Series {
        Series::from_numbers(v)
    }
}

impl<T: Into<Num> + Copy, const N: usize> From<&[T; N]> for Series {
    fn from(v: &[T; N]) -> Series {
        Series::from_numbers(v.iter().copied())
    }
}

/// Which part of a value was set since it was last written to the data file.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Change {
    No,
    All,
    Some(Vec<usize>),
}

/// The value of a parameter, variable or intermediate.
///
/// Reads as a slice of `f64`: `m[x].value[0]`, `m[x].value.len()`,
/// `m[x].value.to_vec()`. A value that was never set reads as one zero.
#[derive(Clone, Debug)]
pub struct Value {
    pub(crate) data: Vec<f64>,
    pub(crate) scalar: bool,
    pub(crate) int: bool,
    pub(crate) change: Change,
}

impl Value {
    /// The default: 0, not written to the data file.
    pub(crate) fn unset() -> Value {
        Value { data: vec![0.0], scalar: true, int: true, change: Change::No }
    }

    pub(crate) fn new(series: Option<Series>) -> Value {
        match series {
            Some(s) => Value { data: s.data, scalar: s.scalar, int: s.int, change: Change::All },
            None => Value::unset(),
        }
    }

    /// Replace the whole value. It is written to the data file at the next solve.
    pub fn set(&mut self, value: impl Into<Series>) {
        let s: Series = value.into();
        self.data = s.data;
        self.scalar = s.scalar;
        self.int = s.int;
        self.change = Change::All;
    }

    /// Set one element. Only the elements set this way are written to the
    /// data file at the next solve; the others keep the solver's values.
    ///
    /// # Panics
    /// If `index` is past the end.
    pub fn set_at(&mut self, index: usize, value: impl Into<Num>) {
        let n: Num = value.into();
        self.data[index] = n.as_f64();
        self.int &= n.is_int();
        match &mut self.change {
            Change::No => self.change = Change::Some(vec![index]),
            Change::Some(list) => list.push(index),
            Change::All => {}
        }
    }

    /// True for a single number, false for an array.
    pub fn is_scalar(&self) -> bool {
        self.scalar
    }

    /// The first element, or NaN for an empty value.
    pub fn first(&self) -> f64 {
        self.data.first().copied().unwrap_or(f64::NAN)
    }

    /// The last element, or NaN for an empty value.
    pub fn last(&self) -> f64 {
        self.data.last().copied().unwrap_or(f64::NAN)
    }

    /// True when the value was set and not yet written to the data file.
    pub fn changed(&self) -> bool {
        self.change != Change::No
    }

    /// The single number as Python prints it (`1` or `1.0`).
    pub(crate) fn scalar_num(&self) -> Num {
        let v = self.first();
        if self.int {
            Num::Int(v as i64)
        } else {
            Num::Float(v)
        }
    }

    /// Text of element `i` as numpy prints it in the data file.
    pub(crate) fn cell(&self, i: usize) -> String {
        if self.int {
            (self.data[i] as i64).to_string()
        } else {
            crate::num::float_repr(self.data[i])
        }
    }

    /// Make the value an array of `length` copies of its single number,
    /// as `numpy.ones(length)*value` does.
    pub(crate) fn expand(&mut self, length: usize) {
        let v = self.first();
        self.data = vec![v; length];
        self.scalar = false;
        self.int = false;
    }

    /// Store values read from a solution.
    pub(crate) fn load(&mut self, data: Vec<f64>) {
        self.data = data;
        self.scalar = false;
        self.int = false;
        self.change = Change::No;
    }
}

impl Deref for Value {
    type Target = [f64];
    fn deref(&self) -> &[f64] {
        &self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_that_was_not_set_is_zero_and_unchanged() {
        let v = Value::unset();
        assert_eq!(v[0], 0.0);
        assert!(!v.changed());
        assert_eq!(v.scalar_num().py(), "0");
    }

    #[test]
    fn integers_and_floats_keep_their_form() {
        assert_eq!(Value::new(Some(5.into())).scalar_num().py(), "5");
        assert_eq!(Value::new(Some(5.0.into())).scalar_num().py(), "5.0");
        let ints = Value::new(Some(vec![0, 1, 1].into()));
        assert_eq!(ints.cell(1), "1");
        let floats = Value::new(Some([0.0, 0.33].into()));
        assert_eq!(floats.cell(0), "0.0");
        assert!(!floats.is_scalar());
    }

    #[test]
    fn single_elements_are_tracked() {
        let mut v = Value::new(Some(vec![1.0, 2.0, 3.0].into()));
        v.change = Change::No;
        v.set_at(2, 9.0);
        v.set_at(0, 8.0);
        assert_eq!(v.change, Change::Some(vec![2, 0]));
        v.set(4.0);
        assert_eq!(v.change, Change::All);
        assert!(v.is_scalar());
    }
}
