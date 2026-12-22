//! Composition, shortest paths, and the encoded n-best recipe.

use crate::error::{Error, Result};
use crate::fst::{Fst, FstView};
use crate::path::Path;
use crate::Weight;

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
pub fn compose(left: &impl FstView, right: &impl FstView) -> Result<Fst> {
    openfst_sys::compose(left.handle(), right.handle())
        .map(Fst::from_handle)
        .map_err(|exception| Error::operation("compose", exception))
}

/// The single best path (`ShortestPath` with `n = 1`).
///
/// Run [`Fst::rm_epsilon`] first if the lattice may contain epsilon cycles;
/// the returned arcs include epsilon arcs otherwise.
///
/// # Errors
///
/// [`Error::NoPath`] when the FST accepts nothing, and [`Error::Operation`]
/// when the search fails.
pub fn shortest_path(fst: &impl FstView) -> Result<Path> {
    shortest_paths(fst, 1)?
        .into_iter()
        .next()
        .ok_or(Error::NoPath)
}

/// Up to `n` shortest paths as OpenFST's `ShortestPath` returns them
/// (`unique = false`: paths are distinct as paths, not necessarily as
/// label strings). For distinct label sequences use [`n_best`]. `n == 0`
/// returns no paths without touching the FST.
///
/// # Errors
///
/// [`Error::Operation`] when the search or the path enumeration fails.
pub fn shortest_paths(fst: &impl FstView, n: usize) -> Result<Vec<Path>> {
    if n == 0 {
        return Ok(Vec::new());
    }
    let n = i32::try_from(n).unwrap_or(i32::MAX);
    let tree = openfst_sys::shortest_path(fst.handle(), n, false)
        .map_err(|exception| Error::operation("shortest path", exception))?;
    let set = openfst_sys::enumerate_paths(&tree, 0)
        .map_err(|exception| Error::operation("path enumeration", exception))?;
    Path::from_set(set)
}

/// Every path of an acyclic FST in depth-first arc order, up to `limit`
/// paths (`None` for all of them; beware, the count can be exponential).
/// `Some(0)` returns no paths.
///
/// # Errors
///
/// [`Error::Operation`] when the FST is cyclic or the enumeration fails.
pub fn enumerate_paths(fst: &impl FstView, limit: Option<usize>) -> Result<Vec<Path>> {
    if limit == Some(0) {
        return Ok(Vec::new());
    }
    let limit = limit
        .map(|limit| i32::try_from(limit).unwrap_or(i32::MAX))
        .unwrap_or(0);
    let set = openfst_sys::enumerate_paths(fst.handle(), limit)
        .map_err(|exception| Error::operation("path enumeration", exception))?;
    Path::from_set(set)
}

/// Parameters of [`n_best`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NBestConfig {
    /// How many distinct label sequences to return at most.
    pub n: usize,
    /// Prune band: drop everything whose weight is worse than the best path
    /// by more than this before determinizing. `None` keeps the whole
    /// lattice.
    pub prune_threshold: Option<Weight>,
    /// Refuse (with [`Error::StateCapExceeded`]) when the lazy
    /// determinization creates more states than this.
    pub state_cap: usize,
    /// Weight quantization delta for determinization; OpenFST's
    /// `kShortestDelta` (`1e-6`), which is also pynini's default.
    pub delta: f32,
}

impl NBestConfig {
    /// `n` paths, no pruning, a 250,000-state cap, delta `1e-6`.
    pub fn new(n: usize) -> NBestConfig {
        NBestConfig {
            n,
            prune_threshold: None,
            state_cap: 250_000,
            delta: 1e-6,
        }
    }

    /// Sets the prune band.
    pub fn with_prune_threshold(mut self, threshold: Weight) -> NBestConfig {
        self.prune_threshold = Some(threshold);
        self
    }

    /// Sets the determinization state cap.
    pub fn with_state_cap(mut self, cap: usize) -> NBestConfig {
        self.state_cap = cap;
        self
    }

    /// Sets the determinization delta.
    pub fn with_delta(mut self, delta: f32) -> NBestConfig {
        self.delta = delta;
        self
    }
}

impl Default for NBestConfig {
    fn default() -> NBestConfig {
        NBestConfig::new(8)
    }
}

/// The `n` best *distinct* `(input, output)` label sequences of a lattice,
/// best first, with their input/output alignment intact.
///
/// The recipe, run in C++ on a copy of the lattice ([`NBestSearch`]):
/// `Prune(threshold)`, `RmEpsilon`, `Encode(labels)`, lazy `Determinize`
/// expanded breadth-first under `state_cap`, `ShortestPath(n)`, `Decode`,
/// then depth-first path enumeration in arc order. Epsilons are removed
/// before encoding because OpenFST's label encoder maps the pair `(0, 0)`
/// to a non-zero symbol, which would otherwise leave every epsilon in the
/// determinized machine.
///
/// Determinization redistributes weights along each path, so the arc
/// weights of the returned paths are not the lattice's arc weights; the
/// [`Path::weight`] totals are. `config.n == 0` returns no paths without
/// running the recipe.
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
/// [`Error::NoPath`] on an empty lattice, [`Error::StateCapExceeded`] when
/// the cap is hit (the sentence is refused, never silently pruned), and
/// [`Error::Operation`] when a step of the recipe fails.
pub fn n_best(lattice: &impl FstView, config: &NBestConfig) -> Result<Vec<Path>> {
    if config.n == 0 {
        return Ok(Vec::new());
    }
    NBestSearch::new(lattice, config)?.paths(config.n)
}

/// The [`n_best`] recipe up to its determinization, run once per lattice:
/// [`NBestSearch::paths`] runs the rest, so searching one lattice for more
/// paths determinizes it once. It takes `config`'s prune band, state cap
/// and delta, not its `n`.
pub struct NBestSearch {
    search: cxx::UniquePtr<openfst_sys::NBestSearch>,
    state_cap: usize,
}

impl NBestSearch {
    /// Prunes, removes epsilons, encodes and determinizes a copy of
    /// `lattice`.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when a step of the recipe fails.
    pub fn new(lattice: &impl FstView, config: &NBestConfig) -> Result<Self> {
        let state_cap = i32::try_from(config.state_cap).unwrap_or(i32::MAX);
        let threshold = config
            .prune_threshold
            .map(Weight::value)
            .unwrap_or(f32::INFINITY);
        let search =
            openfst_sys::n_best_search(lattice.handle(), threshold, state_cap, config.delta)
                .map_err(|exception| Error::operation("n-best", exception))?;
        Ok(NBestSearch {
            search,
            state_cap: config.state_cap,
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
            .map_err(|exception| Error::operation("n-best one-best", exception))?;
        Ok(Path::from_set(set)?.into_iter().next())
    }

    /// The `n` best distinct label sequences, as [`n_best`] returns them;
    /// none for `n == 0`.
    ///
    /// # Errors
    ///
    /// [`Error::NoPath`] when the lattice accepts nothing,
    /// [`Error::StateCapExceeded`] when determinization hits the cap, and
    /// [`Error::Operation`] when the search fails.
    pub fn paths(&self, n: usize) -> Result<Vec<Path>> {
        if n == 0 {
            return Ok(Vec::new());
        }
        let n = i32::try_from(n).unwrap_or(i32::MAX);
        let outcome = openfst_sys::n_best_paths(&self.search, n)
            .map_err(|exception| Error::operation("n-best", exception))?;
        if outcome.state_cap_exceeded {
            return Err(Error::StateCapExceeded {
                cap: self.state_cap,
                reached: usize::try_from(outcome.determinized_states).unwrap_or(0),
            });
        }
        let paths = Path::from_set(outcome.paths)?;
        if paths.is_empty() {
            return Err(Error::NoPath);
        }
        Ok(paths)
    }
}
