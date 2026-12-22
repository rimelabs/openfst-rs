//! Tropical weights, the semiring of `fst::StdArc`.
//!
//! Implemented in Rust rather than through the bridge so that walking a path
//! does not cost one FFI call per arc. The semantics are those of OpenFST's
//! `TropicalWeight` (`float-weight.h`): `times` is addition, `plus` is `min`,
//! zero is `+inf`, one is `0.0`, and every value except `NaN` and `-inf` is
//! a member of the semiring.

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
    /// OpenFST's `NoWeight` (`NaN`): the result of an operation on a
    /// non-member.
    pub const NO_WEIGHT: Weight = Weight(f32::NAN);

    /// Wraps a raw cost.
    #[must_use]
    pub const fn new(value: f32) -> Weight {
        Weight(value)
    }

    /// The raw cost.
    #[must_use]
    pub const fn value(self) -> f32 {
        self.0
    }

    /// True for a member of the semiring: anything but `NaN` and `-inf`.
    #[must_use]
    pub const fn is_member(self) -> bool {
        f32::NEG_INFINITY < self.0
    }

    /// True for [`Weight::ZERO`].
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.0 == f32::INFINITY
    }

    /// True for [`Weight::ONE`].
    #[must_use]
    pub const fn is_one(self) -> bool {
        self.0 == 0.0
    }

    /// True for a finite cost (neither infinite nor `NaN`).
    #[must_use]
    pub const fn is_finite(self) -> bool {
        // `f32::is_finite` is not `const` on the MSRV (1.88); the
        // comparisons are, and are false for `NaN`.
        f32::NEG_INFINITY < self.0 && self.0 < f32::INFINITY
    }

    /// Semiring sum: the better of two alternatives; [`Weight::NO_WEIGHT`]
    /// when either is not a member.
    #[must_use]
    pub const fn plus(self, other: Weight) -> Weight {
        if !self.is_member() || !other.is_member() {
            Weight::NO_WEIGHT
        } else if self.0 < other.0 {
            self
        } else {
            other
        }
    }

    /// Semiring product: the cost of following one transition after
    /// another; [`Weight::NO_WEIGHT`] when either is not a member.
    #[must_use]
    pub const fn times(self, other: Weight) -> Weight {
        if !self.is_member() || !other.is_member() {
            Weight::NO_WEIGHT
        } else {
            Weight(self.0 + other.0)
        }
    }

    /// Semiring division; [`Weight::NO_WEIGHT`] when either is not a member
    /// or `other` is zero.
    #[must_use]
    pub const fn divide(self, other: Weight) -> Weight {
        if !self.is_member() || !other.is_member() || other.is_zero() {
            Weight::NO_WEIGHT
        } else {
            Weight(self.0 - other.0)
        }
    }

    /// OpenFST's `Quantize`: the cost rounded to a multiple of `delta`.
    /// Non-members and zero are returned unchanged; a `delta` that is not
    /// positive and finite yields [`Weight::NO_WEIGHT`].
    #[must_use]
    pub fn quantize(self, delta: f32) -> Weight {
        if !self.is_member() || self.is_zero() {
            self
        } else if !(delta > 0.0 && delta.is_finite()) {
            Weight::NO_WEIGHT
        } else {
            Weight((self.0 / delta + 0.5).floor() * delta)
        }
    }

    /// OpenFST's `ApproxEqual`: equal within `delta`. Equal infinities are
    /// approximately equal; `NaN` is approximately equal to nothing.
    #[must_use]
    pub const fn approx_eq(self, other: Weight, delta: f32) -> bool {
        delta >= 0.0 && self.0 <= other.0 + delta && other.0 <= self.0 + delta
    }
}

impl fmt::Display for Weight {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == f32::INFINITY {
            formatter.write_str("Infinity")
        } else if self.0 == f32::NEG_INFINITY {
            formatter.write_str("-Infinity")
        } else if self.0.is_nan() {
            formatter.write_str("BadNumber")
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
        assert_eq!(Weight::new(3.0).divide(Weight::new(1.0)), Weight::new(2.0));
        assert!(!Weight::new(1.0).divide(Weight::ZERO).is_member());
        assert!(Weight::ONE.is_one());
        assert!(Weight::new(-0.0).is_one());
    }

    #[test]
    fn membership() {
        assert!(Weight::ZERO.is_member());
        assert!(Weight::ONE.is_member());
        assert!(Weight::new(-3.0).is_member());
        assert!(!Weight::NO_WEIGHT.is_member());
        assert!(!Weight::new(f32::NEG_INFINITY).is_member());
        assert!(!Weight::NO_WEIGHT.times(Weight::ONE).is_member());
        assert!(!Weight::new(f32::NEG_INFINITY).plus(Weight::ONE).is_member());
        assert!(Weight::new(1.0).is_finite());
        assert!(!Weight::ZERO.is_finite());
    }

    #[test]
    fn approx_eq_matches_openfst() {
        assert!(Weight::new(1.0).approx_eq(Weight::new(1.0 + 1e-7), 1e-6));
        assert!(!Weight::new(1.0).approx_eq(Weight::new(1.1), 1e-6));
        assert!(Weight::ZERO.approx_eq(Weight::ZERO, 1e-6));
        assert!(Weight::new(f32::NEG_INFINITY).approx_eq(Weight::new(f32::NEG_INFINITY), 1e-6));
        assert!(!Weight::ZERO.approx_eq(Weight::ONE, 1e-6));
        assert!(!Weight::NO_WEIGHT.approx_eq(Weight::NO_WEIGHT, 1e-6));
        assert!(!Weight::ONE.approx_eq(Weight::ONE, -1.0));
    }

    #[test]
    fn quantize() {
        assert_eq!(Weight::new(1.26).quantize(0.5), Weight::new(1.5));
        assert_eq!(Weight::ZERO.quantize(0.5), Weight::ZERO);
        assert!(!Weight::new(1.0).quantize(0.0).is_member());
        assert!(!Weight::new(1.0).quantize(f32::INFINITY).is_member());
    }

    #[test]
    fn display() {
        assert_eq!(Weight::ZERO.to_string(), "Infinity");
        assert_eq!(Weight::new(f32::NEG_INFINITY).to_string(), "-Infinity");
        assert_eq!(Weight::NO_WEIGHT.to_string(), "BadNumber");
        assert_eq!(Weight::new(1.5).to_string(), "1.5");
    }
}
