//! Paths: the result of a shortest-path or n-best search.

use crate::error::{Error, Operation, Result};
use crate::types::{Label, Tr};
use crate::weight::Weight;

/// One successful path through an FST: its transitions in order plus the
/// final weight of the state it ends in.
///
/// Paths from [`shortest_paths`](crate::shortest_paths) with `n > 1` carry
/// three `(0, 0)` bookkeeping transitions from OpenFST's `NShortestPath`
/// tree (one from the start state per path, one for the reversed final
/// weight, one to the superfinal state), with weights that are part of the
/// path total. Paths from [`n_best`](crate::n_best) run `fst::Decode`,
/// which folds the trailing final-epsilon transition into `final_weight`,
/// leaving two leading `(0, 0)` transitions. [`trs`](Path::trs) and
/// [`len`](Path::len) expose these; [`input_labels`](Path::input_labels)
/// and [`output_labels`](Path::output_labels) filter every epsilon. Paths
/// from [`shortest_path`](crate::shortest_path) (`n = 1`) have no such
/// transitions.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    trs: Vec<Tr>,
    final_weight: Weight,
}

impl Path {
    /// Builds a path from its transitions and final weight.
    #[must_use]
    pub fn new(trs: Vec<Tr>, final_weight: Weight) -> Path {
        Path { trs, final_weight }
    }

    /// The transitions in path order. `nextstate` values refer to the FST
    /// the path was extracted from.
    #[must_use]
    pub fn trs(&self) -> &[Tr] {
        &self.trs
    }

    /// The transitions, giving up the path.
    #[must_use]
    pub fn into_trs(self) -> Vec<Tr> {
        self.trs
    }

    /// The final weight of the last state.
    #[must_use]
    pub fn final_weight(&self) -> Weight {
        self.final_weight
    }

    /// The path's total weight: the tropical product of every transition
    /// weight and the final weight.
    #[must_use]
    pub fn weight(&self) -> Weight {
        self.trs
            .iter()
            .fold(self.final_weight, |total, tr| total.times(tr.weight))
    }

    /// The transitions in path order, as an iterator.
    pub fn iter(&self) -> std::slice::Iter<'_, Tr> {
        self.trs.iter()
    }

    /// `(input label, output label, weight)` for every transition, in
    /// order.
    pub fn triples(&self) -> impl Iterator<Item = (Label, Label, Weight)> + '_ {
        self.trs.iter().map(|tr| (tr.ilabel, tr.olabel, tr.weight))
    }

    /// The non-epsilon input labels, in order.
    pub fn input_labels(&self) -> impl Iterator<Item = Label> + '_ {
        self.trs
            .iter()
            .map(|tr| tr.ilabel)
            .filter(|label| !label.is_epsilon())
    }

    /// The non-epsilon output labels, in order.
    pub fn output_labels(&self) -> impl Iterator<Item = Label> + '_ {
        self.trs
            .iter()
            .map(|tr| tr.olabel)
            .filter(|label| !label.is_epsilon())
    }

    /// Number of transitions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.trs.len()
    }

    /// True for the empty path (start state is final, no transitions).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.trs.is_empty()
    }

    /// Decodes the bridge's flat path set. The offsets come from the
    /// bridge's own enumeration, so a bad one is an invariant violation,
    /// reported as an [`Error::Operation`] rather than a panic; a negative
    /// label or state is reported the same way.
    pub(crate) fn from_set(set: &openfst_sys::PathSet) -> Result<Vec<Path>> {
        let malformed = |what: &str| Error::Operation {
            operation: Operation::EnumeratePaths,
            message: format!("malformed path set from the bridge: {what}"),
        };
        if set.path_offsets.len() != set.final_weights.len() + 1 {
            return Err(malformed("offset count"));
        }
        // The offsets partition the whole arc buffer: first 0, last its
        // length, each slice below checked to be in range and non-inverted.
        if set.path_offsets.first() != Some(&0)
            || set.path_offsets.last().copied() != i64::try_from(set.arcs.len()).ok()
        {
            return Err(malformed("offsets do not cover the arcs"));
        }
        let mut paths = Vec::with_capacity(set.final_weights.len());
        for (index, final_weight) in set.final_weights.iter().enumerate() {
            let begin = usize::try_from(set.path_offsets[index])
                .map_err(|_| malformed("negative offset"))?;
            let end = usize::try_from(set.path_offsets[index + 1])
                .map_err(|_| malformed("negative offset"))?;
            let trs = set
                .arcs
                .get(begin..end)
                .ok_or_else(|| malformed("offset out of range"))?
                .iter()
                .map(Tr::try_from_ffi)
                .collect::<Result<Vec<Tr>>>()
                .map_err(|error| malformed(&error.to_string()))?;
            paths.push(Path::new(trs, Weight::new(*final_weight)));
        }
        Ok(paths)
    }
}

impl AsRef<[Tr]> for Path {
    fn as_ref(&self) -> &[Tr] {
        &self.trs
    }
}

impl IntoIterator for Path {
    type Item = Tr;
    type IntoIter = std::vec::IntoIter<Tr>;

    fn into_iter(self) -> Self::IntoIter {
        self.trs.into_iter()
    }
}

impl<'a> IntoIterator for &'a Path {
    type Item = &'a Tr;
    type IntoIter = std::slice::Iter<'a, Tr>;

    fn into_iter(self) -> Self::IntoIter {
        self.trs.iter()
    }
}
