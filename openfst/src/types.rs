//! Labels, state ids and transitions: the integer types OpenFST uses for
//! `fst::StdArc`, as newtypes that can only hold the values it accepts
//! (never negative).

use std::fmt;

use crate::error::{Error, Result};
use crate::weight::Weight;

/// An arc label: OpenFST's `StdArc::Label`, a non-negative 32-bit integer.
/// `0` is epsilon ([`Label::EPSILON`]); bytes are `1..=255`; structural
/// symbols are larger.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct Label(i32);

impl Label {
    /// The epsilon label, `0`: consumes or emits nothing.
    pub const EPSILON: Label = Label(0);

    /// A label from its raw value; `None` when `raw` is negative.
    #[must_use]
    pub const fn from_raw(raw: i32) -> Option<Label> {
        if raw >= 0 {
            Some(Label(raw))
        } else {
            None
        }
    }

    /// The label of one byte (`0` is epsilon).
    #[must_use]
    pub const fn from_byte(byte: u8) -> Label {
        Label(byte as i32)
    }

    /// The raw value.
    #[must_use]
    pub const fn raw(self) -> i32 {
        self.0
    }

    /// True for [`Label::EPSILON`].
    #[must_use]
    pub const fn is_epsilon(self) -> bool {
        self.0 == 0
    }

    /// The label as a byte, when it is `0..=255`.
    #[must_use]
    pub const fn as_byte(self) -> Option<u8> {
        if 0 <= self.0 && self.0 <= 0xFF {
            // Range-checked just above.
            #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
            let byte = self.0 as u8;
            Some(byte)
        } else {
            None
        }
    }
}

impl fmt::Display for Label {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl From<u8> for Label {
    fn from(byte: u8) -> Label {
        Label(i32::from(byte))
    }
}

impl From<u16> for Label {
    fn from(value: u16) -> Label {
        Label(i32::from(value))
    }
}

impl From<Label> for i32 {
    fn from(label: Label) -> i32 {
        label.0
    }
}

impl From<Label> for i64 {
    fn from(label: Label) -> i64 {
        i64::from(label.0)
    }
}

impl From<Label> for u32 {
    fn from(label: Label) -> u32 {
        // The invariant `label.0 >= 0` makes the conversion exact.
        u32::try_from(label.0).unwrap_or(0)
    }
}

impl TryFrom<i32> for Label {
    type Error = Error;

    fn try_from(raw: i32) -> Result<Label> {
        Label::from_raw(raw).ok_or(Error::InvalidLabel {
            label: i64::from(raw),
        })
    }
}

impl TryFrom<i64> for Label {
    type Error = Error;

    fn try_from(raw: i64) -> Result<Label> {
        i32::try_from(raw)
            .ok()
            .and_then(Label::from_raw)
            .ok_or(Error::InvalidLabel { label: raw })
    }
}

impl TryFrom<u32> for Label {
    type Error = Error;

    fn try_from(raw: u32) -> Result<Label> {
        i32::try_from(raw)
            .map(Label)
            .map_err(|_| Error::InvalidLabel {
                label: i64::from(raw),
            })
    }
}

impl TryFrom<usize> for Label {
    type Error = Error;

    fn try_from(raw: usize) -> Result<Label> {
        i32::try_from(raw)
            .map(Label)
            .map_err(|_| Error::InvalidLabel {
                label: i64::try_from(raw).unwrap_or(i64::MAX),
            })
    }
}

/// A state id: OpenFST's `StdArc::StateId`, a non-negative 32-bit integer
/// indexing the states of one FST.
///
/// OpenFST's `kNoStateId` (`-1`) has no representation; the places it can
/// occur use `Option<StateId>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct StateId(i32);

impl StateId {
    /// A state id from its raw value; `None` when `raw` is negative.
    #[must_use]
    pub const fn from_raw(raw: i32) -> Option<StateId> {
        if raw >= 0 {
            Some(StateId(raw))
        } else {
            None
        }
    }

    /// The raw value.
    #[must_use]
    pub const fn raw(self) -> i32 {
        self.0
    }

    /// The id as an index into a state array.
    #[must_use]
    #[allow(clippy::cast_sign_loss)] // never negative
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

impl fmt::Display for StateId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl From<StateId> for i32 {
    fn from(state: StateId) -> i32 {
        state.0
    }
}

impl From<StateId> for u32 {
    fn from(state: StateId) -> u32 {
        // The invariant `state.0 >= 0` makes the conversion exact.
        u32::try_from(state.0).unwrap_or(0)
    }
}

impl From<StateId> for usize {
    fn from(state: StateId) -> usize {
        state.index()
    }
}

impl TryFrom<i32> for StateId {
    type Error = Error;

    fn try_from(raw: i32) -> Result<StateId> {
        StateId::from_raw(raw).ok_or(Error::InvalidStateId {
            raw: i64::from(raw),
        })
    }
}

impl TryFrom<u32> for StateId {
    type Error = Error;

    fn try_from(raw: u32) -> Result<StateId> {
        i32::try_from(raw)
            .map(StateId)
            .map_err(|_| Error::InvalidStateId {
                raw: i64::from(raw),
            })
    }
}

impl TryFrom<usize> for StateId {
    type Error = Error;

    fn try_from(raw: usize) -> Result<StateId> {
        i32::try_from(raw)
            .map(StateId)
            .map_err(|_| Error::InvalidStateId {
                raw: i64::try_from(raw).unwrap_or(i64::MAX),
            })
    }
}

/// One transition (OpenFST's `StdArc`): a label pair, a weight, and the
/// destination state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tr {
    /// Input label.
    pub ilabel: Label,
    /// Output label.
    pub olabel: Label,
    /// Transition weight.
    pub weight: Weight,
    /// Destination state.
    pub nextstate: StateId,
}

impl Tr {
    /// A transition with the given labels, weight and destination.
    #[must_use]
    pub const fn new(ilabel: Label, olabel: Label, weight: Weight, nextstate: StateId) -> Tr {
        Tr {
            ilabel,
            olabel,
            weight,
            nextstate,
        }
    }

    /// True when the transition consumes no input.
    #[must_use]
    pub const fn is_input_epsilon(self) -> bool {
        self.ilabel.is_epsilon()
    }

    /// True when the transition emits nothing.
    #[must_use]
    pub const fn is_output_epsilon(self) -> bool {
        self.olabel.is_epsilon()
    }

    /// True when both labels are epsilon.
    #[must_use]
    pub const fn is_epsilon(self) -> bool {
        self.ilabel.is_epsilon() && self.olabel.is_epsilon()
    }

    /// A transition from the bridge's representation; an error for a
    /// negative label or state, which no FST this crate accepts contains.
    pub(crate) fn try_from_ffi(arc: &openfst_sys::Arc) -> Result<Tr> {
        Ok(Tr {
            ilabel: Label::try_from(arc.ilabel)?,
            olabel: Label::try_from(arc.olabel)?,
            weight: Weight::new(arc.weight),
            nextstate: StateId::try_from(arc.nextstate)?,
        })
    }

    pub(crate) fn to_ffi(self) -> openfst_sys::Arc {
        openfst_sys::Arc {
            ilabel: self.ilabel.raw(),
            olabel: self.olabel.raw(),
            weight: self.weight.value(),
            nextstate: self.nextstate.raw(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Label, StateId};
    use crate::error::Error;

    #[test]
    fn labels_are_non_negative() {
        assert_eq!(Label::from_raw(-1), None);
        assert_eq!(Label::from_raw(7).map(Label::raw), Some(7));
        assert_eq!(Label::from_byte(0), Label::EPSILON);
        assert!(Label::EPSILON.is_epsilon());
        assert_eq!(Label::from(b'a').as_byte(), Some(b'a'));
        assert_eq!(Label::from(300u16).as_byte(), None);
        assert_eq!(
            Label::try_from(-5i32),
            Err(Error::InvalidLabel { label: -5 })
        );
        assert_eq!(
            Label::try_from(i64::from(i32::MAX) + 1),
            Err(Error::InvalidLabel {
                label: i64::from(i32::MAX) + 1
            })
        );
        assert_eq!(i64::from(Label::from(5u8)), 5);
        assert_eq!(Label::from(5u8).to_string(), "5");
    }

    #[test]
    fn state_ids_are_non_negative() {
        assert_eq!(StateId::from_raw(-1), None);
        assert_eq!(StateId::try_from(3usize).map(StateId::index), Ok(3));
        assert_eq!(
            StateId::try_from(-1i32),
            Err(Error::InvalidStateId { raw: -1 })
        );
        assert_eq!(usize::from(StateId::from_raw(9).unwrap()), 9);
    }
}
