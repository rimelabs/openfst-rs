//! Tropical weights, the semiring of `fst::StdArc`.
//!
//! Implemented in Rust rather than through the bridge so that walking a path
//! does not cost one FFI call per arc. The semantics are those of OpenFST's
//! `TropicalWeight` (`float-weight.h`): `times` is addition, `plus` is `min`,
//! zero is `+inf`, one is `0.0`.

use std::fmt;

/// A tropical-semiring weight (a cost; lower is better).
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
#[repr(transparent)]
pub struct Weight(f32);

impl Weight {
    /// The semiring zero (`+inf`): no path.
    pub const ZERO: Weight = Weight(f32::INFINITY);
    /// The semiring one (`0.0`): a free transition.
    pub const ONE: Weight = Weight(0.0);

    /// Wraps a raw cost.
    pub const fn new(value: f32) -> Weight {
        Weight(value)
    }

    /// The raw cost.
    pub const fn value(self) -> f32 {
        self.0
    }

    /// True for [`Weight::ZERO`].
    pub fn is_zero(self) -> bool {
        self.0 == f32::INFINITY
    }

    /// Semiring product: the cost of following one transition after another.
    pub fn times(self, other: Weight) -> Weight {
        if self.is_zero() || other.is_zero() {
            Weight::ZERO
        } else {
            Weight(self.0 + other.0)
        }
    }

    /// Semiring sum: the better of two alternatives.
    pub fn plus(self, other: Weight) -> Weight {
        if self.0 <= other.0 {
            self
        } else {
            other
        }
    }

    /// OpenFST's `ApproxEqual`: equal within `delta`.
    pub fn approx_eq(self, other: Weight, delta: f32) -> bool {
        if self.is_zero() || other.is_zero() {
            self.is_zero() == other.is_zero()
        } else {
            (self.0 - other.0).abs() <= delta
        }
    }
}

impl fmt::Display for Weight {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_zero() {
            write!(formatter, "Infinity")
        } else {
            write!(formatter, "{}", self.0)
        }
    }
}

impl From<f32> for Weight {
    fn from(value: f32) -> Weight {
        Weight(value)
    }
}

impl From<Weight> for f32 {
    fn from(weight: Weight) -> f32 {
        weight.0
    }
}

#[cfg(test)]
mod tests {
    use super::Weight;

    #[test]
    fn tropical_algebra() {
        assert_eq!(Weight::new(1.5).times(Weight::new(2.0)), Weight::new(3.5));
        assert_eq!(Weight::new(1.5).plus(Weight::new(2.0)), Weight::new(1.5));
        assert_eq!(Weight::ZERO.times(Weight::new(2.0)), Weight::ZERO);
        assert_eq!(Weight::ZERO.plus(Weight::new(2.0)), Weight::new(2.0));
        assert_eq!(Weight::ONE.times(Weight::new(2.0)), Weight::new(2.0));
        assert!(Weight::new(1.0).approx_eq(Weight::new(1.0 + 1e-7), 1e-6));
        assert!(!Weight::new(1.0).approx_eq(Weight::new(1.1), 1e-6));
        assert!(Weight::ZERO.approx_eq(Weight::ZERO, 1e-6));
        assert_eq!(Weight::ZERO.to_string(), "Infinity");
    }
}
