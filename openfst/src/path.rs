//! Paths: the result of a shortest-path or n-best search.

use crate::error::{Error, Result};
use crate::{Arc, Label, Weight};

/// One successful path through an FST: its arcs in order plus the final
/// weight of the state it ends in.
///
/// Paths from [`shortest_paths`](crate::shortest_paths) with `n > 1` carry
/// three `(0, 0)` bookkeeping arcs from OpenFST's `NShortestPath` tree (one
/// from the start state per path, one for the reversed final weight, one to
/// the superfinal state), with weights that are part of the path total.
/// Paths from [`n_best`](crate::n_best) run `fst::Decode`, which folds the
/// trailing final-epsilon arc into `final_weight`, leaving two leading
/// `(0, 0)` arcs. [`arcs`](Path::arcs) and [`len`](Path::len) expose these
/// arcs; [`input_labels`](Path::input_labels),
/// [`output_labels`](Path::output_labels) filter every epsilon. Paths from
/// [`shortest_path`](crate::shortest_path) (`n = 1`) have no such arcs.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    arcs: Vec<Arc>,
    final_weight: Weight,
}

impl Path {
    /// Builds a path from its arcs and final weight.
    pub fn new(arcs: Vec<Arc>, final_weight: Weight) -> Path {
        Path { arcs, final_weight }
    }

    /// The arcs in path order. `nextstate` values refer to the FST the path
    /// was extracted from.
    pub fn arcs(&self) -> &[Arc] {
        &self.arcs
    }

    /// The final weight of the last state.
    pub fn final_weight(&self) -> Weight {
        self.final_weight
    }

    /// The path's total weight: the tropical product of every arc weight
    /// and the final weight.
    pub fn weight(&self) -> Weight {
        self.arcs
            .iter()
            .fold(self.final_weight, |total, arc| total.times(arc.weight))
    }

    /// `(input label, output label, weight)` for every arc, in order.
    pub fn triples(&self) -> impl Iterator<Item = (Label, Label, Weight)> + '_ {
        self.arcs
            .iter()
            .map(|arc| (arc.ilabel, arc.olabel, arc.weight))
    }

    /// The non-epsilon input labels, in order.
    pub fn input_labels(&self) -> impl Iterator<Item = Label> + '_ {
        self.arcs
            .iter()
            .map(|arc| arc.ilabel)
            .filter(|&label| label != crate::EPSILON)
    }

    /// The non-epsilon output labels, in order.
    pub fn output_labels(&self) -> impl Iterator<Item = Label> + '_ {
        self.arcs
            .iter()
            .map(|arc| arc.olabel)
            .filter(|&label| label != crate::EPSILON)
    }

    /// Number of arcs.
    pub fn len(&self) -> usize {
        self.arcs.len()
    }

    /// True for the empty path (start state is final, no arcs).
    pub fn is_empty(&self) -> bool {
        self.arcs.is_empty()
    }

    /// Decodes the bridge's flat path set. The offsets come from the
    /// bridge's own enumeration, so a bad one is an invariant violation,
    /// reported as an [`Error::Operation`] rather than a panic.
    pub(crate) fn from_set(set: openfst_sys::PathSet) -> Result<Vec<Path>> {
        let malformed = |what: &str| Error::Operation {
            operation: "path enumeration",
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
            let arcs = set
                .arcs
                .get(begin..end)
                .ok_or_else(|| malformed("offset out of range"))?
                .iter()
                .map(Arc::from_ffi)
                .collect();
            paths.push(Path::new(arcs, Weight::new(*final_weight)));
        }
        Ok(paths)
    }
}
