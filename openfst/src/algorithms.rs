//! Composition, shortest paths, and the encoded n-best recipe.

use std::fmt;

use crate::error::{Error, Operation, Result};
use crate::fst::{Fst, FstView};
use crate::path::Path;
use crate::weight::Weight;

/// Plain composition `left ∘ right` expanded into an owned [`Fst`].
///
/// At least one side must be arc-sorted on the matching labels: `left` by
/// output label or `right` by input label ([`SortOrder`](crate::SortOrder)).
/// A grammar loaded as a [`SortedFst`](crate::SortedFst) with
/// `SortOrder::InputLabel` is the usual right-hand side; linear input built
/// with [`LinearFst`](crate::LinearFst) needs no sorting.
///
/// No lookahead matcher is used: the output keeps the plain alignment
/// between input and output labels.
///
/// # Errors
///
/// [`Error::Operation`] when neither side is sorted on the matching labels
/// or OpenFST leaves the result in the error state.
pub fn compose(left: &(impl FstView + ?Sized), right: &(impl FstView + ?Sized)) -> Result<Fst> {
    openfst_sys::compose(left.handle(), right.handle())
        .map(Fst::from_handle)
        .map_err(|exception| Error::operation(Operation::Compose, &exception))
}

/// The single best path (`ShortestPath` with `n = 1`), or `None` when the
/// FST accepts nothing.
///
/// Run [`Fst::rm_epsilon`] first if the lattice may contain epsilon cycles;
/// the returned transitions include epsilon transitions otherwise.
///
/// # Errors
///
/// [`Error::Operation`] when the search fails.
pub fn shortest_path(fst: &(impl FstView + ?Sized)) -> Result<Option<Path>> {
    Ok(shortest_paths(fst, 1)?.into_iter().next())
}

/// Up to `n` shortest paths as OpenFST's `ShortestPath` returns them
/// (`unique = false`: paths are distinct as paths, not necessarily as
/// label strings). For distinct label sequences use [`n_best`]. `n == 0`
/// returns no paths without touching the FST.
///
/// # Errors
///
/// [`Error::Operation`] when `n` exceeds `i32::MAX` or the search or the
/// path enumeration fails.
pub fn shortest_paths(fst: &(impl FstView + ?Sized), n: usize) -> Result<Vec<Path>> {
    if n == 0 {
        return Ok(Vec::new());
    }
    let n = i32::try_from(n).map_err(|_| Error::Operation {
        operation: Operation::ShortestPath,
        message: format!("path count {n} exceeds i32::MAX"),
    })?;
    let tree = openfst_sys::shortest_path(fst.handle(), n, false)
        .map_err(|exception| Error::operation(Operation::ShortestPath, &exception))?;
    let set = openfst_sys::enumerate_paths(&tree, 0)
        .map_err(|exception| Error::operation(Operation::EnumeratePaths, &exception))?;
    Path::from_set(&set)
}

/// Every path of an acyclic FST in depth-first arc order, up to `limit`
/// paths (`None` for all of them; beware, the count can be exponential).
/// `Some(0)` returns no paths.
///
/// # Errors
///
/// [`Error::Operation`] when `limit` exceeds `i32::MAX`, the FST is cyclic
/// or in the error state, or the enumeration fails.
pub fn enumerate_paths(fst: &(impl FstView + ?Sized), limit: Option<usize>) -> Result<Vec<Path>> {
    if limit == Some(0) {
        return Ok(Vec::new());
    }
    let limit = match limit {
        None => 0,
        Some(limit) => i32::try_from(limit).map_err(|_| Error::Operation {
            operation: Operation::EnumeratePaths,
            message: format!("path limit {limit} exceeds i32::MAX"),
        })?,
    };
    let set = openfst_sys::enumerate_paths(fst.handle(), limit)
        .map_err(|exception| Error::operation(Operation::EnumeratePaths, &exception))?;
    Path::from_set(&set)
}

/// Parameters of [`n_best`] and [`NBestSearch`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NBestOptions {
    prune_threshold: Option<Weight>,
    state_cap: usize,
    delta: f32,
}

impl NBestOptions {
    /// No pruning, a 250,000-state cap, delta `1e-6`.
    #[must_use]
    pub const fn new() -> NBestOptions {
        NBestOptions {
            prune_threshold: None,
            state_cap: 250_000,
            delta: 1e-6,
        }
    }

    /// Sets the prune band: everything whose weight is worse than the best
    /// path by more than `threshold` is dropped before determinizing.
    #[must_use]
    pub const fn with_prune_threshold(mut self, threshold: Weight) -> NBestOptions {
        self.prune_threshold = Some(threshold);
        self
    }

    /// Sets the determinization state cap: the search is refused with
    /// [`Error::StateCapExceeded`] when lazy determinization creates more
    /// states than this.
    #[must_use]
    pub const fn with_state_cap(mut self, cap: usize) -> NBestOptions {
        self.state_cap = cap;
        self
    }

    /// Sets the weight quantization delta for pruning and determinization.
    /// The default is OpenFST's `kShortestDelta` (`1e-6`), which is also
    /// pynini's default.
    #[must_use]
    pub const fn with_delta(mut self, delta: f32) -> NBestOptions {
        self.delta = delta;
        self
    }

    /// The prune band; `None` keeps the whole lattice.
    #[must_use]
    pub const fn prune_threshold(&self) -> Option<Weight> {
        self.prune_threshold
    }

    /// The determinization state cap.
    #[must_use]
    pub const fn state_cap(&self) -> usize {
        self.state_cap
    }

    /// The weight quantization delta.
    #[must_use]
    pub const fn delta(&self) -> f32 {
        self.delta
    }
}

impl Default for NBestOptions {
    fn default() -> NBestOptions {
        NBestOptions::new()
    }
}

/// The `n` best *distinct* `(input, output)` label sequences of a lattice,
/// best first, with their input/output alignment intact.
///
/// The recipe, run in C++ on a copy of the lattice ([`NBestSearch`]):
/// `Prune(threshold)`, `RmEpsilon`, `Encode(labels)`, lazy `Determinize`
/// expanded breadth-first under the state cap, `ShortestPath(n)`,
/// `Decode`, then depth-first path enumeration in arc order. Epsilons are
/// removed before encoding because OpenFST's label encoder maps the pair
/// `(0, 0)` to a non-zero symbol, which would otherwise leave every epsilon
/// in the determinized machine.
///
/// Determinization redistributes weights along each path, so the
/// transition weights of the returned paths are not the lattice's; the
/// [`Path::weight`] totals are. `n == 0` or an empty lattice returns no
/// paths.
///
/// Paths come back in non-decreasing weight order, but the order *among
/// equal-weight paths*, and which of them make the cut at the `n`
/// boundary, depends on the C++ standard library OpenFST was built with
/// (hash iteration and sort stability differ between libstdc++ and libc++).
/// Tests and fixtures should compare the set of `(labels, weight)` pairs,
/// not positions or arc counts.
///
/// # Errors
///
/// [`Error::InvalidWeight`] for a prune threshold that is not a semiring
/// member, [`Error::StateCapExceeded`] when the cap is hit (the sentence is
/// refused, never silently pruned), and [`Error::Operation`] for a delta
/// that is not positive and finite, a count or cap beyond `i32::MAX`, or a
/// step of the recipe that fails.
pub fn n_best(
    lattice: &(impl FstView + ?Sized),
    n: usize,
    options: &NBestOptions,
) -> Result<Vec<Path>> {
    if n == 0 {
        return Ok(Vec::new());
    }
    NBestSearch::try_new(lattice, options)?.paths(n)
}

/// The [`n_best`] recipe up to its determinization, run once per lattice:
/// [`NBestSearch::paths`] runs the rest, so searching one lattice for more
/// paths determinizes it once.
///
/// `Send` but not `Sync`: the determinized lattice is read by every search,
/// but OpenFST's `VectorFst` is only thread-compatible.
///
/// ```compile_fail
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<openfst::NBestSearch>();
/// ```
pub struct NBestSearch {
    search: cxx::UniquePtr<openfst_sys::NBestSearch>,
    state_cap: usize,
}

// SAFETY: the search owns its two `VectorFst`s and its `EncodeMapper`
// exclusively (nothing else holds a pointer into them), none of them has
// thread affinity, and the mapper is only read after construction. Moving
// the whole to another thread is therefore fine; `!Sync` keeps concurrent
// use on one thread at a time.
unsafe impl Send for NBestSearch {}

impl NBestSearch {
    /// Prunes, removes epsilons, encodes and determinizes a copy of
    /// `lattice`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidWeight`] for a prune threshold that is not a
    /// semiring member, and [`Error::Operation`] for a delta that is not
    /// positive and finite, a state cap beyond `i32::MAX`, or a step of the
    /// recipe that fails.
    pub fn try_new(lattice: &(impl FstView + ?Sized), options: &NBestOptions) -> Result<Self> {
        let state_cap = i32::try_from(options.state_cap).map_err(|_| Error::Operation {
            operation: Operation::NBest,
            message: format!("state cap {} exceeds i32::MAX", options.state_cap),
        })?;
        let threshold = match options.prune_threshold {
            Some(threshold) if !threshold.is_member() => return Err(Error::InvalidWeight),
            Some(threshold) => threshold.value(),
            None => f32::INFINITY,
        };
        if !(options.delta > 0.0 && options.delta.is_finite()) {
            return Err(Error::Operation {
                operation: Operation::NBest,
                message: format!("delta {} must be positive and finite", options.delta),
            });
        }
        let search =
            openfst_sys::n_best_search(lattice.handle(), threshold, state_cap, options.delta)
                .map_err(|exception| Error::operation(Operation::NBest, &exception))?;
        Ok(NBestSearch {
            search,
            state_cap: options.state_cap,
        })
    }

    /// The lattice's best path, the one [`shortest_path`] returns after
    /// [`Fst::rm_epsilon`](crate::Fst::rm_epsilon), the same of the paths
    /// that tie; `None` when it accepts nothing.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the search fails.
    pub fn best(&self) -> Result<Option<Path>> {
        let set = openfst_sys::n_best_one_best(&self.search)
            .map_err(|exception| Error::operation(Operation::NBestBest, &exception))?;
        Ok(Path::from_set(&set)?.into_iter().next())
    }

    /// The `n` best distinct label sequences, as [`n_best`] returns them;
    /// none for `n == 0` or a lattice that accepts nothing.
    ///
    /// # Errors
    ///
    /// [`Error::StateCapExceeded`] when determinization hit the cap, and
    /// [`Error::Operation`] when `n` exceeds `i32::MAX` or the search
    /// fails.
    pub fn paths(&self, n: usize) -> Result<Vec<Path>> {
        if n == 0 {
            return Ok(Vec::new());
        }
        let n = i32::try_from(n).map_err(|_| Error::Operation {
            operation: Operation::NBest,
            message: format!("path count {n} exceeds i32::MAX"),
        })?;
        let outcome = openfst_sys::n_best_paths(&self.search, n)
            .map_err(|exception| Error::operation(Operation::NBest, &exception))?;
        if outcome.state_cap_exceeded {
            return Err(Error::StateCapExceeded {
                cap: self.state_cap,
                reached: usize::try_from(outcome.determinized_states).unwrap_or(0),
            });
        }
        Path::from_set(&outcome.paths)
    }
}

impl fmt::Debug for NBestSearch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NBestSearch")
            .field("state_cap", &self.state_cap)
            .field(
                "state_cap_exceeded",
                &openfst_sys::n_best_state_cap_exceeded(&self.search),
            )
            .field(
                "determinized_states",
                &openfst_sys::n_best_determinized_states(&self.search),
            )
            .finish_non_exhaustive()
    }
}
