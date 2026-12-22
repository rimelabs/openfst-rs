//! The Tier-1 OpenFST algorithms beyond composition and shortest paths:
//! rational operations, set operations, optimization and equivalence,
//! transformation and mapping, search and sampling, each with the option
//! struct its OpenFST counterpart takes.
//!
//! Every option struct is `Copy`, built with `const fn` setters and read
//! with getters; the free functions take it by reference so that one
//! struct can drive many calls. Mutating variants are methods on [`Fst`];
//! the rest take any [`FstView`] and return an owned [`Fst`].

// Option structs and flag sets are small `Copy` types taken by reference
// everywhere for a uniform API; the lint would have each small one passed
// by value instead.
#![allow(clippy::trivially_copy_pass_by_ref)]

use std::fmt;

use crate::error::{Error, Operation, Result};
use crate::fst::{Fst, FstView};
use crate::symbol_table::SymbolTable;
use crate::types::{Label, StateId};
use crate::weight::Weight;

/// OpenFST's `kNoStateId`: no state threshold.
const NO_STATE_ID: i32 = -1;

/// OpenFST's `kShortestDelta`, the default convergence delta of the
/// shortest-distance algorithms and everything built on them.
const SHORTEST_DELTA: f32 = 1e-6;

/// `i32::MAX`, the longest path `RandGen` can be asked for.
const MAX_PATH_LENGTH: usize = 2_147_483_647;

/// `Ok` for a delta OpenFST accepts: positive and finite.
fn check_delta(delta: f32, operation: Operation) -> Result<()> {
    if delta > 0.0 && delta.is_finite() {
        Ok(())
    } else {
        Err(Error::Operation {
            operation,
            message: format!("delta {delta} must be positive and finite"),
        })
    }
}

/// A weight threshold as the bridge takes it: `+inf` (the semiring zero,
/// no pruning) or a member of the semiring.
fn weight_threshold_raw(threshold: Option<Weight>) -> Result<f32> {
    match threshold {
        Some(threshold) if !threshold.is_member() => Err(Error::InvalidWeight),
        Some(threshold) => Ok(threshold.value()),
        None => Ok(f32::INFINITY),
    }
}

/// A state threshold as the bridge takes it: `kNoStateId` or a count that
/// fits a state id.
fn state_threshold_raw(threshold: Option<usize>, operation: Operation) -> Result<i32> {
    match threshold {
        None => Ok(NO_STATE_ID),
        Some(threshold) => i32::try_from(threshold).map_err(|_| Error::Operation {
            operation,
            message: format!("state threshold {threshold} exceeds i32::MAX"),
        }),
    }
}

/// A count as the bridge takes it.
fn count_raw(count: usize, what: &str, operation: Operation) -> Result<i32> {
    i32::try_from(count).map_err(|_| Error::Operation {
        operation,
        message: format!("{what} {count} exceeds i32::MAX"),
    })
}

// --- rational operations ----------------------------------------------------

/// Which closure [`Fst::closure`] builds (OpenFST's `ClosureType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClosureType {
    /// Kleene star: zero or more repetitions; the empty string is accepted
    /// (`CLOSURE_STAR`).
    Star,
    /// Kleene plus: one or more repetitions (`CLOSURE_PLUS`).
    Plus,
}

impl Fst {
    /// Makes this FST accept the union of its language and `other`'s
    /// (OpenFST's `Union`): a new start state with epsilon transitions to
    /// both old start states. The symbol tables of both sides must be
    /// compatible (absent, or the same table).
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the symbol tables differ, either FST is in
    /// the error state, or OpenFST leaves the result in it.
    pub fn union(&mut self, other: &(impl FstView + ?Sized)) -> Result<()> {
        openfst_sys::fst_union(self.pin(), other.handle())
            .map_err(|exception| Error::operation(Operation::Union, &exception))
    }

    /// Makes this FST accept its language followed by `other`'s (OpenFST's
    /// `Concat`): every final state gains an epsilon transition to a copy
    /// of `other`. The symbol tables of both sides must be compatible.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the symbol tables differ, either FST is in
    /// the error state, or OpenFST leaves the result in it.
    pub fn concat(&mut self, other: &(impl FstView + ?Sized)) -> Result<()> {
        openfst_sys::fst_concat(self.pin(), other.handle())
            .map_err(|exception| Error::operation(Operation::Concat, &exception))
    }

    /// Makes this FST accept the Kleene star or plus of its language
    /// (OpenFST's `Closure`): every final state gains an epsilon transition
    /// back to the start state, and for [`ClosureType::Star`] a new final
    /// start state accepts the empty string.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the FST is in the error state or OpenFST
    /// leaves it there.
    pub fn closure(&mut self, closure_type: ClosureType) -> Result<()> {
        openfst_sys::fst_closure(self.pin(), closure_type == ClosureType::Plus)
            .map_err(|exception| Error::operation(Operation::Closure, &exception))
    }
}

/// The reverse of `fst` (OpenFST's `Reverse`): it accepts every string of
/// `fst` read backwards, with the same weight. The result always has a new
/// superinitial state (`require_superinitial = true`), with epsilon
/// transitions to the old final states carrying their final weights.
///
/// # Errors
///
/// [`Error::Operation`] when `fst` is in the error state or OpenFST leaves
/// the result in it.
pub fn reverse(fst: &(impl FstView + ?Sized)) -> Result<Fst> {
    openfst_sys::reverse(fst.handle())
        .map(Fst::from_handle)
        .map_err(|exception| Error::operation(Operation::Reverse, &exception))
}

// --- composition and set operations -----------------------------------------

/// The epsilon-handling filter of a composition (OpenFST's
/// `ComposeFilter` in `compose.h`). [`ComposeFilter::Auto`] picks one from
/// the properties of the operands and is right for almost every use; the
/// rest are for callers who know which epsilon paths they want kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ComposeFilter {
    /// Chosen from the operands' properties (`AUTO_FILTER`).
    Auto,
    /// The sequence filter: an output epsilon on the left is taken before
    /// an input epsilon on the right (`SEQUENCE_FILTER`).
    Sequence,
    /// The alternative sequence filter: the right side's epsilon first
    /// (`ALT_SEQUENCE_FILTER`).
    AltSequence,
    /// The match filter: epsilons on both sides are matched together when
    /// possible (`MATCH_FILTER`).
    Match,
    /// The no-match filter: epsilons on the two sides are never matched
    /// together (`NO_MATCH_FILTER`).
    NoMatch,
    /// The null filter: every epsilon path is kept, which can produce
    /// redundant paths (`NULL_FILTER`).
    Null,
    /// The trivial filter: epsilon paths are kept with no bookkeeping at
    /// all (`TRIVIAL_FILTER`).
    Trivial,
}

impl ComposeFilter {
    /// The discriminant the bridge maps onto `fst::ComposeFilter`.
    const fn code(self) -> u8 {
        match self {
            ComposeFilter::Auto => 0,
            ComposeFilter::Sequence => 1,
            ComposeFilter::AltSequence => 2,
            ComposeFilter::Match => 3,
            ComposeFilter::NoMatch => 4,
            ComposeFilter::Null => 5,
            ComposeFilter::Trivial => 6,
        }
    }
}

/// Parameters of [`compose_with_options`], [`intersect_with_options`] and
/// [`difference_with_options`] (OpenFST's `ComposeOptions`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ComposeOptions {
    connect: bool,
    filter: ComposeFilter,
}

impl ComposeOptions {
    /// Connect the result (drop states on no successful path), with the
    /// automatic filter.
    #[must_use]
    pub const fn new() -> ComposeOptions {
        ComposeOptions {
            connect: true,
            filter: ComposeFilter::Auto,
        }
    }

    /// Sets whether the result is connected afterwards.
    #[must_use]
    pub const fn with_connect(mut self, connect: bool) -> ComposeOptions {
        self.connect = connect;
        self
    }

    /// Sets the epsilon filter.
    #[must_use]
    pub const fn with_filter(mut self, filter: ComposeFilter) -> ComposeOptions {
        self.filter = filter;
        self
    }

    /// Whether the result is connected afterwards.
    #[must_use]
    pub const fn connect(&self) -> bool {
        self.connect
    }

    /// The epsilon filter.
    #[must_use]
    pub const fn filter(&self) -> ComposeFilter {
        self.filter
    }
}

impl Default for ComposeOptions {
    fn default() -> ComposeOptions {
        ComposeOptions::new()
    }
}

/// [`compose`](crate::compose) with explicit [`ComposeOptions`]: the
/// filter to use and whether to connect the result.
///
/// # Errors
///
/// [`Error::Operation`] when neither side is sorted on the matching
/// labels, either side is in the error state, or OpenFST leaves the result
/// in it.
pub fn compose_with_options(
    left: &(impl FstView + ?Sized),
    right: &(impl FstView + ?Sized),
    options: &ComposeOptions,
) -> Result<Fst> {
    openfst_sys::compose_with_options(
        left.handle(),
        right.handle(),
        options.connect,
        options.filter.code(),
    )
    .map(Fst::from_handle)
    .map_err(|exception| Error::operation(Operation::Compose, &exception))
}

/// The intersection of two acceptors (OpenFST's `Intersect`): the strings
/// both accept, each with the product of its two weights. Both sides must
/// be acceptors, and at least one must be arc-sorted
/// ([`SortOrder::InputLabel`](crate::SortOrder::InputLabel) on the right or
/// [`SortOrder::OutputLabel`](crate::SortOrder::OutputLabel) on the left).
///
/// # Errors
///
/// [`Error::Operation`] when a side is not an acceptor or not sorted,
/// either side is in the error state, or OpenFST leaves the result in it.
pub fn intersect(left: &(impl FstView + ?Sized), right: &(impl FstView + ?Sized)) -> Result<Fst> {
    intersect_with_options(left, right, &ComposeOptions::new())
}

/// [`intersect`] with explicit [`ComposeOptions`].
///
/// # Errors
///
/// As [`intersect`].
pub fn intersect_with_options(
    left: &(impl FstView + ?Sized),
    right: &(impl FstView + ?Sized),
    options: &ComposeOptions,
) -> Result<Fst> {
    openfst_sys::intersect(
        left.handle(),
        right.handle(),
        options.connect,
        options.filter.code(),
    )
    .map(Fst::from_handle)
    .map_err(|exception| Error::operation(Operation::Intersect, &exception))
}

/// The difference of two acceptors (OpenFST's `Difference`): the strings
/// `left` accepts and `right` does not, with `left`'s weights. `left` must
/// be an acceptor; `right` must be an unweighted, epsilon-free,
/// deterministic acceptor; and at least one side must be arc-sorted as for
/// [`intersect`].
///
/// # Errors
///
/// [`Error::Operation`] when a side does not meet its requirements, either
/// side is in the error state, or OpenFST leaves the result in it.
pub fn difference(left: &(impl FstView + ?Sized), right: &(impl FstView + ?Sized)) -> Result<Fst> {
    difference_with_options(left, right, &ComposeOptions::new())
}

/// [`difference`] with explicit [`ComposeOptions`].
///
/// # Errors
///
/// As [`difference`].
pub fn difference_with_options(
    left: &(impl FstView + ?Sized),
    right: &(impl FstView + ?Sized),
    options: &ComposeOptions,
) -> Result<Fst> {
    openfst_sys::difference(
        left.handle(),
        right.handle(),
        options.connect,
        options.filter.code(),
    )
    .map(Fst::from_handle)
    .map_err(|exception| Error::operation(Operation::Difference, &exception))
}

// --- optimization and equivalence ------------------------------------------

/// How [`determinize`] treats a transducer (OpenFST's `DeterminizeType`
/// in `determinize.h`); acceptors are unaffected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeterminizeType {
    /// The input is functional (one output per input string); an error
    /// when it is not (`DETERMINIZE_FUNCTIONAL`).
    Functional,
    /// The input may be non-functional: the result is an acceptor over
    /// label pairs, with the subsequential label on leftover output
    /// (`DETERMINIZE_NONFUNCTIONAL`).
    NonFunctional,
    /// The input may be non-functional: of equal-input paths, only the one
    /// with the best weight is kept (`DETERMINIZE_DISAMBIGUATE`).
    Disambiguate,
}

impl DeterminizeType {
    const fn code(self) -> u8 {
        match self {
            DeterminizeType::Functional => 0,
            DeterminizeType::NonFunctional => 1,
            DeterminizeType::Disambiguate => 2,
        }
    }
}

/// Parameters of [`determinize`] (OpenFST's `DeterminizeOptions`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeterminizeOptions {
    delta: f32,
    weight_threshold: Option<Weight>,
    state_threshold: Option<usize>,
    subsequential_label: Label,
    determinize_type: DeterminizeType,
    increment_subsequential_label: bool,
}

impl DeterminizeOptions {
    /// Delta `1e-6`, no pruning, epsilon as the subsequential label,
    /// [`DeterminizeType::Functional`], one subsequential label.
    #[must_use]
    pub const fn new() -> DeterminizeOptions {
        DeterminizeOptions {
            delta: SHORTEST_DELTA,
            weight_threshold: None,
            state_threshold: None,
            subsequential_label: Label::EPSILON,
            determinize_type: DeterminizeType::Functional,
            increment_subsequential_label: false,
        }
    }

    /// Sets the quantization delta of the subset weights.
    #[must_use]
    pub const fn with_delta(mut self, delta: f32) -> DeterminizeOptions {
        self.delta = delta;
        self
    }

    /// Prunes the result to the paths within `threshold` of the best.
    #[must_use]
    pub const fn with_weight_threshold(mut self, threshold: Weight) -> DeterminizeOptions {
        self.weight_threshold = Some(threshold);
        self
    }

    /// Prunes the result to at most `threshold` states.
    #[must_use]
    pub const fn with_state_threshold(mut self, threshold: usize) -> DeterminizeOptions {
        self.state_threshold = Some(threshold);
        self
    }

    /// Sets the label of the transitions that carry a non-functional
    /// transducer's leftover output.
    #[must_use]
    pub const fn with_subsequential_label(mut self, label: Label) -> DeterminizeOptions {
        self.subsequential_label = label;
        self
    }

    /// Sets how a transducer is determinized.
    #[must_use]
    pub const fn with_determinize_type(
        mut self,
        determinize_type: DeterminizeType,
    ) -> DeterminizeOptions {
        self.determinize_type = determinize_type;
        self
    }

    /// Sets whether each leftover-output transition of a
    /// [`DeterminizeType::NonFunctional`] determinization gets its own
    /// label, counting up from the subsequential label.
    #[must_use]
    pub const fn with_increment_subsequential_label(
        mut self,
        increment: bool,
    ) -> DeterminizeOptions {
        self.increment_subsequential_label = increment;
        self
    }

    /// The quantization delta.
    #[must_use]
    pub const fn delta(&self) -> f32 {
        self.delta
    }

    /// The weight threshold; `None` for no pruning.
    #[must_use]
    pub const fn weight_threshold(&self) -> Option<Weight> {
        self.weight_threshold
    }

    /// The state threshold; `None` for no pruning.
    #[must_use]
    pub const fn state_threshold(&self) -> Option<usize> {
        self.state_threshold
    }

    /// The subsequential label.
    #[must_use]
    pub const fn subsequential_label(&self) -> Label {
        self.subsequential_label
    }

    /// How a transducer is determinized.
    #[must_use]
    pub const fn determinize_type(&self) -> DeterminizeType {
        self.determinize_type
    }

    /// Whether leftover-output transitions get distinct labels.
    #[must_use]
    pub const fn increment_subsequential_label(&self) -> bool {
        self.increment_subsequential_label
    }
}

impl Default for DeterminizeOptions {
    fn default() -> DeterminizeOptions {
        DeterminizeOptions::new()
    }
}

/// A deterministic FST equivalent to `fst` (OpenFST's `Determinize`): no
/// state has two transitions with the same input label, and none has an
/// input epsilon. Weighted determinization terminates for every acyclic or
/// unweighted input, and for a cyclic weighted one only when it is
/// determinizable; OpenFST does not detect the other case and runs until
/// memory runs out. A transducer is handled as the options'
/// [`DeterminizeType`] says.
///
/// The result's weights are quantized by the delta, and its transition
/// weights are redistributed along each path; the path totals are kept.
///
/// ```
/// use openfst::{determinize, equivalent, shortest_path, DeterminizeOptions, Fst, FstView, Tr, Weight};
///
/// // "ab" by two paths, of weights 1 and 3.
/// let mut fst = Fst::new();
/// let s0 = fst.add_state();
/// let s1 = fst.add_state();
/// let s2 = fst.add_state();
/// let s3 = fst.add_state();
/// fst.set_start(s0)?;
/// fst.set_final(s3, Weight::ONE)?;
/// fst.add_arc(s0, Tr::new(b'a'.into(), b'a'.into(), Weight::new(1.0), s1))?;
/// fst.add_arc(s0, Tr::new(b'a'.into(), b'a'.into(), Weight::new(3.0), s2))?;
/// fst.add_arc(s1, Tr::new(b'b'.into(), b'b'.into(), Weight::ONE, s3))?;
/// fst.add_arc(s2, Tr::new(b'b'.into(), b'b'.into(), Weight::ONE, s3))?;
/// assert!(!fst.properties().is_input_deterministic());
///
/// let mut det = determinize(&fst, &DeterminizeOptions::new())?;
/// assert!(det.properties().is_input_deterministic());
/// assert_eq!(det.num_arcs_total(), 2, "one path, the better one");
/// assert_eq!(shortest_path(&det)?.expect("accepts ab").weight(), Weight::new(1.0));
///
/// // Minimizing keeps the language and the weights.
/// let before = det.clone();
/// det.minimize()?;
/// assert!(equivalent(&det, &before, 1e-6)?);
/// # Ok::<(), openfst::Error>(())
/// ```
///
/// # Errors
///
/// [`Error::InvalidWeight`] for a weight threshold that is not a member,
/// and [`Error::Operation`] for a delta that is not positive and finite, a
/// state threshold beyond `i32::MAX`, a non-functional transducer under
/// [`DeterminizeType::Functional`], shortest distances that do not converge
/// when pruning (a negative cycle), an input in the error state, or a
/// result that fails validation.
pub fn determinize(fst: &(impl FstView + ?Sized), options: &DeterminizeOptions) -> Result<Fst> {
    check_delta(options.delta, Operation::Determinize)?;
    let weight_threshold = weight_threshold_raw(options.weight_threshold)?;
    let state_threshold = state_threshold_raw(options.state_threshold, Operation::Determinize)?;
    openfst_sys::determinize(
        fst.handle(),
        options.delta,
        weight_threshold,
        state_threshold,
        options.subsequential_label.raw(),
        options.determinize_type.code(),
        options.increment_subsequential_label,
    )
    .map(Fst::from_handle)
    .map_err(|exception| Error::operation(Operation::Determinize, &exception))
}

/// Parameters of [`Fst::minimize_with`] (the arguments of OpenFST's
/// `Minimize`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimizeOptions {
    delta: f32,
    allow_nondet: bool,
}

impl MinimizeOptions {
    /// Delta `1e-6`; non-deterministic input refused.
    #[must_use]
    pub const fn new() -> MinimizeOptions {
        MinimizeOptions {
            delta: SHORTEST_DELTA,
            allow_nondet: false,
        }
    }

    /// Sets the quantization delta used when pushing a weighted FST's
    /// weights before minimizing.
    #[must_use]
    pub const fn with_delta(mut self, delta: f32) -> MinimizeOptions {
        self.delta = delta;
        self
    }

    /// Sets whether a non-deterministic FST is minimized too (by the
    /// Hopcroft algorithm, which only merges equivalent states of it) or
    /// refused.
    #[must_use]
    pub const fn with_allow_nondet(mut self, allow: bool) -> MinimizeOptions {
        self.allow_nondet = allow;
        self
    }

    /// The quantization delta.
    #[must_use]
    pub const fn delta(&self) -> f32 {
        self.delta
    }

    /// Whether non-deterministic input is accepted.
    #[must_use]
    pub const fn allow_nondet(&self) -> bool {
        self.allow_nondet
    }
}

impl Default for MinimizeOptions {
    fn default() -> MinimizeOptions {
        MinimizeOptions::new()
    }
}

impl Fst {
    /// Minimizes this deterministic FST in place (OpenFST's `Minimize`
    /// with its defaults): the smallest equivalent machine, by Revuz's
    /// algorithm for an acyclic input and Hopcroft's otherwise. A
    /// transducer is minimized as an acceptor over its label pairs with its
    /// weights and output labels pushed, so its transitions move; a weighted
    /// FST has its weights pushed towards the start state first.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the FST is not deterministic on its input
    /// labels (see [`Fst::minimize_with`]), is in the error state, or
    /// OpenFST leaves it there.
    pub fn minimize(&mut self) -> Result<()> {
        self.minimize_with(&MinimizeOptions::new())
    }

    /// [`Fst::minimize`] with explicit [`MinimizeOptions`].
    ///
    /// # Errors
    ///
    /// As [`Fst::minimize`], plus [`Error::Operation`] for a delta that is
    /// not positive and finite; a non-deterministic FST is an error unless
    /// [`MinimizeOptions::with_allow_nondet`] was set.
    pub fn minimize_with(&mut self, options: &MinimizeOptions) -> Result<()> {
        check_delta(options.delta, Operation::Minimize)?;
        openfst_sys::fst_minimize(self.pin(), options.delta, options.allow_nondet)
            .map_err(|exception| Error::operation(Operation::Minimize, &exception))
    }
}

/// Which way [`push`] moves weights and labels (OpenFST's `ReweightType`
/// in `reweight.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReweightType {
    /// Towards the start state (`REWEIGHT_TO_INITIAL`).
    ToInitial,
    /// Towards the final states (`REWEIGHT_TO_FINAL`).
    ToFinal,
}

/// Parameters of [`push`] (the `kPush*` flags and arguments of OpenFST's
/// `Push`).
#[derive(Clone, Copy, Debug, PartialEq)]
// Four independent switches, as OpenFST's flag byte has.
#[allow(clippy::struct_excessive_bools)]
pub struct PushOptions {
    push_weights: bool,
    push_labels: bool,
    reweight_type: ReweightType,
    delta: f32,
    remove_total_weight: bool,
    remove_common_affix: bool,
}

impl PushOptions {
    /// Push weights only, towards the start state, delta `1e-6`, keeping
    /// the total weight and the common affix.
    #[must_use]
    pub const fn new() -> PushOptions {
        PushOptions {
            push_weights: true,
            push_labels: false,
            reweight_type: ReweightType::ToInitial,
            delta: SHORTEST_DELTA,
            remove_total_weight: false,
            remove_common_affix: false,
        }
    }

    /// Sets whether weights are pushed (`kPushWeights`).
    #[must_use]
    pub const fn with_push_weights(mut self, push: bool) -> PushOptions {
        self.push_weights = push;
        self
    }

    /// Sets whether output labels are pushed (`kPushLabels`).
    #[must_use]
    pub const fn with_push_labels(mut self, push: bool) -> PushOptions {
        self.push_labels = push;
        self
    }

    /// Sets the direction.
    #[must_use]
    pub const fn with_reweight_type(mut self, reweight_type: ReweightType) -> PushOptions {
        self.reweight_type = reweight_type;
        self
    }

    /// Sets the convergence delta of the shortest distances pushing is
    /// based on.
    #[must_use]
    pub const fn with_delta(mut self, delta: f32) -> PushOptions {
        self.delta = delta;
        self
    }

    /// Sets whether the total weight is removed from the result
    /// (`kPushRemoveTotalWeight`), so that the best path has weight one.
    #[must_use]
    pub const fn with_remove_total_weight(mut self, remove: bool) -> PushOptions {
        self.remove_total_weight = remove;
        self
    }

    /// Sets whether the common prefix (or suffix, towards the final states)
    /// of the output labels is removed when pushing labels
    /// (`kPushRemoveCommonAffix`).
    #[must_use]
    pub const fn with_remove_common_affix(mut self, remove: bool) -> PushOptions {
        self.remove_common_affix = remove;
        self
    }

    /// Whether weights are pushed.
    #[must_use]
    pub const fn push_weights(&self) -> bool {
        self.push_weights
    }

    /// Whether output labels are pushed.
    #[must_use]
    pub const fn push_labels(&self) -> bool {
        self.push_labels
    }

    /// The direction.
    #[must_use]
    pub const fn reweight_type(&self) -> ReweightType {
        self.reweight_type
    }

    /// The convergence delta.
    #[must_use]
    pub const fn delta(&self) -> f32 {
        self.delta
    }

    /// Whether the total weight is removed.
    #[must_use]
    pub const fn remove_total_weight(&self) -> bool {
        self.remove_total_weight
    }

    /// Whether the common affix of the output labels is removed.
    #[must_use]
    pub const fn remove_common_affix(&self) -> bool {
        self.remove_common_affix
    }

    /// OpenFST's `kPush*` flag byte.
    const fn flags(&self) -> u8 {
        let mut flags = 0;
        if self.push_weights {
            flags |= 0x01; // kPushWeights
        }
        if self.push_labels {
            flags |= 0x02; // kPushLabels
        }
        if self.remove_total_weight {
            flags |= 0x04; // kPushRemoveTotalWeight
        }
        if self.remove_common_affix {
            flags |= 0x08; // kPushRemoveCommonAffix
        }
        flags
    }
}

impl Default for PushOptions {
    fn default() -> PushOptions {
        PushOptions::new()
    }
}

/// `fst` with its weights and/or output labels pushed towards the start
/// state or the final states (OpenFST's `Push<StdArc, REWEIGHT_TO_*>`): an
/// equivalent FST whose path weights are the same but sit as early (or as
/// late) as possible along each path. With neither weights nor labels
/// selected OpenFST warns and returns a plain copy.
///
/// # Errors
///
/// [`Error::Operation`] for a delta that is not positive and finite,
/// shortest distances that do not converge (a negative cycle), an input in
/// the error state, or a result that fails validation.
pub fn push(fst: &(impl FstView + ?Sized), options: &PushOptions) -> Result<Fst> {
    check_delta(options.delta, Operation::Push)?;
    openfst_sys::push(
        fst.handle(),
        options.flags(),
        options.reweight_type == ReweightType::ToFinal,
        options.delta,
    )
    .map(Fst::from_handle)
    .map_err(|exception| Error::operation(Operation::Push, &exception))
}

/// True when two epsilon-free deterministic acceptors accept the same
/// strings with the same weights, within `delta` (OpenFST's `Equivalent`).
/// Both must be epsilon-free, deterministic on their input labels, and
/// acceptors, with compatible symbol tables; [`determinize`] and
/// [`Fst::rm_epsilon`] get an FST there.
///
/// # Errors
///
/// [`Error::Operation`] for a delta that is not positive and finite, an
/// input that is not an epsilon-free deterministic acceptor, symbol tables
/// that differ, or an input in the error state.
pub fn equivalent(
    left: &(impl FstView + ?Sized),
    right: &(impl FstView + ?Sized),
    delta: f32,
) -> Result<bool> {
    check_delta(delta, Operation::Equivalent)?;
    openfst_sys::equivalent(left.handle(), right.handle(), delta)
        .map_err(|exception| Error::operation(Operation::Equivalent, &exception))
}

/// True when two FSTs have the same states and transitions up to a
/// renumbering of the states and a reordering of each state's transitions,
/// with weights equal within `delta` (OpenFST's `Isomorphic`). The inputs
/// should be deterministic when viewed as unweighted automata; for
/// non-deterministic ones OpenFST tries one matching only, so a `false`
/// may be wrong but a `true` never is.
///
/// # Errors
///
/// [`Error::Operation`] for a delta that is not positive and finite, an
/// input in the error state, or weights OpenFST cannot order.
pub fn isomorphic(
    left: &(impl FstView + ?Sized),
    right: &(impl FstView + ?Sized),
    delta: f32,
) -> Result<bool> {
    check_delta(delta, Operation::Isomorphic)?;
    openfst_sys::isomorphic(left.handle(), right.handle(), delta)
        .map_err(|exception| Error::operation(Operation::Isomorphic, &exception))
}

/// True when two FSTs are identical state by state and transition by
/// transition, in order, with weights equal within `delta` (OpenFST's
/// `Equal` with `kEqualFsts`). Symbol tables and stored properties are not
/// compared.
///
/// # Errors
///
/// [`Error::Operation`] for a delta that is not positive and finite or an
/// input in the error state.
pub fn equal(
    left: &(impl FstView + ?Sized),
    right: &(impl FstView + ?Sized),
    delta: f32,
) -> Result<bool> {
    check_delta(delta, Operation::Equal)?;
    openfst_sys::equal(left.handle(), right.handle(), delta)
        .map_err(|exception| Error::operation(Operation::Equal, &exception))
}

// --- transformation and mapping ---------------------------------------------

impl Fst {
    /// Swaps the input and output labels of every transition, and the
    /// symbol tables with them (OpenFST's `Invert`).
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the FST is in the error state or OpenFST
    /// leaves it there.
    pub fn invert(&mut self) -> Result<()> {
        openfst_sys::fst_invert(self.pin())
            .map_err(|exception| Error::operation(Operation::Invert, &exception))
    }

    /// Renumbers the states in topological order when the FST is acyclic
    /// (OpenFST's `TopSort`): `true` then, with every transition leading
    /// to a higher-numbered state; `false` for a cyclic FST, which is left
    /// as it was.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the FST is in the error state or OpenFST
    /// leaves it there.
    pub fn top_sort(&mut self) -> Result<bool> {
        openfst_sys::fst_top_sort(self.pin())
            .map_err(|exception| Error::operation(Operation::TopSort, &exception))
    }

    /// Renumbers the states (OpenFST's `StateSort`): state `i` becomes
    /// state `order[i]`. `order` must be a permutation of the state ids,
    /// one entry per state; it is checked in full before anything moves.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when `order` has the wrong length, names a
    /// state that does not exist, or names one twice, when the FST is in
    /// the error state, or when OpenFST leaves it there.
    pub fn state_sort(&mut self, order: &[StateId]) -> Result<()> {
        let num_states = self.num_states();
        if order.len() != num_states {
            return Err(Error::Operation {
                operation: Operation::StateSort,
                message: format!("order has {} entries for {num_states} states", order.len()),
            });
        }
        let mut seen = vec![false; num_states];
        for &state in order {
            let Some(slot) = seen.get_mut(state.index()) else {
                return Err(Error::InvalidState { state });
            };
            if *slot {
                return Err(Error::Operation {
                    operation: Operation::StateSort,
                    message: format!("state {state} appears twice in the order"),
                });
            }
            *slot = true;
        }
        let raw: Vec<i32> = order.iter().map(|state| state.raw()).collect();
        openfst_sys::fst_state_sort(self.pin(), &raw)
            .map_err(|exception| Error::operation(Operation::StateSort, &exception))
    }

    /// Replaces labels (OpenFST's `Relabel` by label pairs): every input
    /// label `from` in `input_pairs` becomes its `to`, likewise for output
    /// labels; labels not mentioned stay. The symbol tables are not
    /// touched.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the FST is in the error state or OpenFST
    /// leaves it there.
    pub fn relabel(
        &mut self,
        input_pairs: &[(Label, Label)],
        output_pairs: &[(Label, Label)],
    ) -> Result<()> {
        let convert = |pairs: &[(Label, Label)]| -> Vec<openfst_sys::LabelPair> {
            pairs
                .iter()
                .map(|&(from, to)| openfst_sys::LabelPair {
                    from: from.raw(),
                    to: to.raw(),
                })
                .collect()
        };
        openfst_sys::fst_relabel(self.pin(), &convert(input_pairs), &convert(output_pairs))
            .map_err(|exception| Error::operation(Operation::Relabel, &exception))
    }

    /// Relabels by symbol name (OpenFST's `Relabel(fst, new_isymbols,
    /// new_osymbols)`): on each side given a new table, every label is
    /// replaced by the label the new table gives the same name, and the
    /// new table is attached. A side given `None`, or on which the FST has
    /// no table of its own to read names from, is left alone. Every name
    /// of the old table must be in the new one; that is checked before
    /// anything changes.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when a name of an old table is missing from
    /// the new one, the FST is in the error state, or OpenFST leaves it
    /// there.
    pub fn relabel_with_tables(
        &mut self,
        new_input: Option<&SymbolTable>,
        new_output: Option<&SymbolTable>,
    ) -> Result<()> {
        let input = new_input.map(SymbolTable::to_data).unwrap_or_default();
        let output = new_output.map(SymbolTable::to_data).unwrap_or_default();
        openfst_sys::fst_relabel_with_tables(
            self.pin(),
            new_input.is_some(),
            &input,
            new_output.is_some(),
            &output,
        )
        .map_err(|exception| Error::operation(Operation::Relabel, &exception))
    }
}

/// What [`encode`] folds into the input labels (OpenFST's `kEncodeLabels`
/// and `kEncodeWeights`): the output labels, the weights, or both. An
/// encoded FST is an unweighted acceptor (over whatever was encoded) that
/// algorithms defined for acceptors, [`determinize`] and [`Fst::minimize`]
/// among them, can run on; [`decode`] with the same [`EncodeTable`]
/// restores it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EncodeFlags {
    labels: bool,
    weights: bool,
}

impl EncodeFlags {
    /// Encode the label pairs only.
    pub const LABELS: EncodeFlags = EncodeFlags::new(true, false);
    /// Encode the weights only.
    pub const WEIGHTS: EncodeFlags = EncodeFlags::new(false, true);
    /// Encode both.
    pub const BOTH: EncodeFlags = EncodeFlags::new(true, true);

    /// Flags for what is given; at least one must be set to encode.
    #[must_use]
    pub const fn new(labels: bool, weights: bool) -> EncodeFlags {
        EncodeFlags { labels, weights }
    }

    /// Whether the label pairs are encoded.
    #[must_use]
    pub const fn encode_labels(&self) -> bool {
        self.labels
    }

    /// Whether the weights are encoded.
    #[must_use]
    pub const fn encode_weights(&self) -> bool {
        self.weights
    }

    /// OpenFST's `kEncode*` flag byte.
    const fn bits(&self) -> u8 {
        let mut bits = 0;
        if self.labels {
            bits |= 0x01; // kEncodeLabels
        }
        if self.weights {
            bits |= 0x02; // kEncodeWeights
        }
        bits
    }

    const fn from_bits(bits: u8) -> EncodeFlags {
        EncodeFlags::new((bits & 0x01) != 0, (bits & 0x02) != 0)
    }
}

/// The table of one [`encode`] call (OpenFST's `EncodeMapper`): which
/// label pair and weight each encoded label stands for, and the symbol
/// tables the FST had. [`decode`] needs the table of the call that
/// encoded the FST.
///
/// `Send` but not `Sync`: OpenFST's mapper is only thread-compatible.
///
/// ```compile_fail
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<openfst::EncodeTable>();
/// ```
pub struct EncodeTable {
    inner: cxx::UniquePtr<openfst_sys::EncodeTable>,
}

// SAFETY: the table owns its `EncodeMapper` exclusively, nothing else
// holds a pointer into it, it has no thread affinity, and it is only read
// after the encoding step. Moving it to another thread is therefore fine;
// `!Sync` keeps use on one thread at a time.
unsafe impl Send for EncodeTable {}

impl EncodeTable {
    /// What the table encodes.
    #[must_use]
    pub fn flags(&self) -> EncodeFlags {
        EncodeFlags::from_bits(openfst_sys::encode_table_flags(&self.inner))
    }
}

impl fmt::Debug for EncodeTable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EncodeTable")
            .field("flags", &self.flags())
            .finish_non_exhaustive()
    }
}

impl Fst {
    /// Encodes this FST in place (OpenFST's `Encode`): each distinct
    /// label pair and/or weight becomes one input label (equal to the
    /// output label) of a weight-one transition, and the symbol tables
    /// move into the returned [`EncodeTable`]. Encoding weights adds a
    /// superfinal state the final weights are encoded onto. [`Fst::decode`]
    /// with the table restores the FST.
    ///
    /// ```
    /// use openfst::{EncodeFlags, Fst, FstView, Label, Tr, Weight};
    ///
    /// let mut fst = Fst::new();
    /// let start = fst.add_state();
    /// let end = fst.add_state();
    /// fst.set_start(start)?;
    /// fst.set_final(end, Weight::ONE)?;
    /// fst.add_arc(start, Tr::new(b'a'.into(), b'x'.into(), Weight::new(0.5), end))?;
    ///
    /// // Labels and weights folded into the input labels: an unweighted
    /// // acceptor that acceptor-only algorithms can run on.
    /// let table = fst.encode(EncodeFlags::BOTH)?;
    /// assert_eq!(table.flags(), EncodeFlags::BOTH);
    /// assert!(fst.properties().is_acceptor());
    /// assert!(fst.properties().is_unweighted());
    ///
    /// // And back again with the same table.
    /// fst.decode(&table)?;
    /// let arc = fst.arcs(start)?.next().expect("the arc is restored");
    /// assert_eq!(arc.ilabel, Label::from(b'a'));
    /// assert_eq!(arc.olabel, Label::from(b'x'));
    /// assert_eq!(arc.weight, Weight::new(0.5));
    /// # Ok::<(), openfst::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when neither flag is set, the FST is in the
    /// error state, or OpenFST leaves it there.
    pub fn encode(&mut self, flags: EncodeFlags) -> Result<EncodeTable> {
        openfst_sys::fst_encode(self.pin(), flags.bits())
            .map(|inner| EncodeTable { inner })
            .map_err(|exception| Error::operation(Operation::Encode, &exception))
    }

    /// Decodes this FST in place (OpenFST's `Decode`) with the table of
    /// the [`Fst::encode`] (or [`encode`]) call that produced its labels:
    /// the label pairs and weights come back, a superfinal state is
    /// folded into final weights, and the symbol tables are reattached.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when a label is not in the table (the FST was
    /// not encoded with it), the FST is in the error state, or the result
    /// fails validation.
    pub fn decode(&mut self, table: &EncodeTable) -> Result<()> {
        openfst_sys::fst_decode(self.pin(), &table.inner)
            .map_err(|exception| Error::operation(Operation::Decode, &exception))
    }
}

/// An encoded copy of `fst` and the table that decodes it; see
/// [`Fst::encode`].
///
/// # Errors
///
/// As [`Fst::encode`], plus [`Error::Operation`] when the copy fails.
pub fn encode(fst: &(impl FstView + ?Sized), flags: EncodeFlags) -> Result<(Fst, EncodeTable)> {
    let mut copy = fst.to_fst()?;
    let table = copy.encode(flags)?;
    Ok((copy, table))
}

/// A decoded copy of `fst`, which must have been encoded with `table`; see
/// [`Fst::decode`].
///
/// # Errors
///
/// As [`Fst::decode`], plus [`Error::Operation`] when the copy fails.
pub fn decode(fst: &(impl FstView + ?Sized), table: &EncodeTable) -> Result<Fst> {
    let mut copy = fst.to_fst()?;
    copy.decode(table)?;
    Ok(copy)
}

/// A transition-wise transformation (an OpenFST arc mapper from
/// `arc-map.h`) for [`arc_map`] and [`Fst::arc_map`]. Each applies to
/// every transition and, through a virtual transition to a superfinal
/// state, to every final weight.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ArcMapKind {
    /// Every transition unchanged (`IdentityArcMapper`).
    Identity,
    /// Each weight replaced by its semiring inverse, `one / weight`: the
    /// cost negated (`InvertWeightMapper`). Zero weights stay zero.
    InvertWeight,
    /// Each weight replaced by its semiring sum with the given one: the
    /// lower of the two costs (`PlusMapper`). Zero weights stay zero.
    Plus(Weight),
    /// Each weight replaced by its semiring product with the given one:
    /// the given cost added (`TimesMapper`). Zero weights stay zero.
    Times(Weight),
    /// Each weight raised to the given power: the cost multiplied by it
    /// (`PowerMapper`). A power of `0` makes every weight one.
    Power(f32),
    /// Each weight rounded to a multiple of the given delta
    /// (`QuantizeMapper`).
    Quantize(f32),
    /// Every non-zero weight replaced by one (`RmWeightMapper`): the
    /// unweighted FST.
    RmWeight,
    /// Final weights moved onto epsilon transitions to one new superfinal
    /// state of weight one (`SuperFinalMapper`).
    SuperFinal,
}

impl ArcMapKind {
    /// The discriminant and parameter the bridge takes.
    fn raw(self) -> Result<(u8, f32)> {
        let member = |weight: Weight| -> Result<f32> {
            if weight.is_member() {
                Ok(weight.value())
            } else {
                Err(Error::InvalidWeight)
            }
        };
        let raw = match self {
            ArcMapKind::Identity => (0, 0.0),
            ArcMapKind::InvertWeight => (1, 0.0),
            ArcMapKind::Plus(weight) => (2, member(weight)?),
            ArcMapKind::Times(weight) => (3, member(weight)?),
            ArcMapKind::Power(power) => {
                if !power.is_finite() {
                    return Err(Error::Operation {
                        operation: Operation::ArcMap,
                        message: format!("power {power} must be finite"),
                    });
                }
                (4, power)
            }
            ArcMapKind::Quantize(delta) => {
                check_delta(delta, Operation::ArcMap)?;
                (5, delta)
            }
            ArcMapKind::RmWeight => (6, 0.0),
            ArcMapKind::SuperFinal => (7, 0.0),
        };
        Ok(raw)
    }
}

impl Fst {
    /// Applies `mapper` to every transition and final weight in place
    /// (OpenFST's `ArcMap`), then validates the result, so a weight that
    /// left the semiring (a power that overflowed, say) is an error here
    /// rather than in the next algorithm.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidWeight`] for a [`ArcMapKind::Plus`] or
    /// [`ArcMapKind::Times`] weight that is not a member, and
    /// [`Error::Operation`] for a [`ArcMapKind::Power`] that is not finite,
    /// an [`ArcMapKind::Quantize`] delta that is not positive and finite,
    /// an FST in the error state, or a result that fails validation.
    pub fn arc_map(&mut self, mapper: ArcMapKind) -> Result<()> {
        let (kind, value) = mapper.raw()?;
        openfst_sys::fst_arc_map(self.pin(), kind, value)
            .map_err(|exception| Error::operation(Operation::ArcMap, &exception))
    }
}

/// A copy of `fst` with `mapper` applied; see [`Fst::arc_map`].
///
/// # Errors
///
/// As [`Fst::arc_map`], plus [`Error::Operation`] when the copy fails.
pub fn arc_map(fst: &(impl FstView + ?Sized), mapper: ArcMapKind) -> Result<Fst> {
    let (kind, value) = mapper.raw()?;
    let mut copy = fst.to_fst()?;
    openfst_sys::fst_arc_map(copy.pin(), kind, value)
        .map_err(|exception| Error::operation(Operation::ArcMap, &exception))?;
    Ok(copy)
}

// --- search and sampling -----------------------------------------------------

/// Parameters of [`shortest_path_fst`] (the arguments of OpenFST's
/// `ShortestPath`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShortestPathOptions {
    n: usize,
    unique: bool,
    delta: f32,
    weight_threshold: Option<Weight>,
    state_threshold: Option<usize>,
    first_path: bool,
}

impl ShortestPathOptions {
    /// One path, not necessarily unique, delta `1e-6`, no pruning, a full
    /// search.
    #[must_use]
    pub const fn new() -> ShortestPathOptions {
        ShortestPathOptions {
            n: 1,
            unique: false,
            delta: SHORTEST_DELTA,
            weight_threshold: None,
            state_threshold: None,
            first_path: false,
        }
    }

    /// Sets how many paths to find.
    #[must_use]
    pub const fn with_n(mut self, n: usize) -> ShortestPathOptions {
        self.n = n;
        self
    }

    /// Sets whether the paths must have distinct input label sequences
    /// (OpenFST then determinizes on the fly, so the input must be
    /// epsilon-free on the input side or determinizable).
    #[must_use]
    pub const fn with_unique(mut self, unique: bool) -> ShortestPathOptions {
        self.unique = unique;
        self
    }

    /// Sets the convergence delta of the shortest distances.
    #[must_use]
    pub const fn with_delta(mut self, delta: f32) -> ShortestPathOptions {
        self.delta = delta;
        self
    }

    /// Prunes the search to the paths within `threshold` of the best.
    #[must_use]
    pub const fn with_weight_threshold(mut self, threshold: Weight) -> ShortestPathOptions {
        self.weight_threshold = Some(threshold);
        self
    }

    /// Prunes the search to at most `threshold` states.
    #[must_use]
    pub const fn with_state_threshold(mut self, threshold: usize) -> ShortestPathOptions {
        self.state_threshold = Some(threshold);
        self
    }

    /// Sets whether a single-path search stops at the first final state
    /// reached; exact only for a tropical FST whose weights are all
    /// non-negative.
    #[must_use]
    pub const fn with_first_path(mut self, first_path: bool) -> ShortestPathOptions {
        self.first_path = first_path;
        self
    }

    /// How many paths to find.
    #[must_use]
    pub const fn n(&self) -> usize {
        self.n
    }

    /// Whether the paths must have distinct input label sequences.
    #[must_use]
    pub const fn unique(&self) -> bool {
        self.unique
    }

    /// The convergence delta.
    #[must_use]
    pub const fn delta(&self) -> f32 {
        self.delta
    }

    /// The weight threshold; `None` for no pruning.
    #[must_use]
    pub const fn weight_threshold(&self) -> Option<Weight> {
        self.weight_threshold
    }

    /// The state threshold; `None` for no pruning.
    #[must_use]
    pub const fn state_threshold(&self) -> Option<usize> {
        self.state_threshold
    }

    /// Whether a single-path search stops at the first final state.
    #[must_use]
    pub const fn first_path(&self) -> bool {
        self.first_path
    }
}

impl Default for ShortestPathOptions {
    fn default() -> ShortestPathOptions {
        ShortestPathOptions::new()
    }
}

/// The `n` shortest paths of `fst` as an FST (OpenFST's `ShortestPath`
/// with every option): a tree whose `i`th transition from the start state
/// begins the `i`th best path. [`shortest_paths`](crate::shortest_paths)
/// returns them as [`Path`](crate::Path)s instead. `n == 0` yields an
/// empty FST.
///
/// # Errors
///
/// [`Error::InvalidWeight`] for a weight threshold that is not a member,
/// and [`Error::Operation`] for a count or state threshold beyond
/// `i32::MAX`, a delta that is not positive and finite, an input in the
/// error state, shortest distances that do not converge, or a result that
/// fails validation.
pub fn shortest_path_fst(
    fst: &(impl FstView + ?Sized),
    options: &ShortestPathOptions,
) -> Result<Fst> {
    let n = count_raw(options.n, "path count", Operation::ShortestPath)?;
    check_delta(options.delta, Operation::ShortestPath)?;
    let weight_threshold = weight_threshold_raw(options.weight_threshold)?;
    let state_threshold = state_threshold_raw(options.state_threshold, Operation::ShortestPath)?;
    openfst_sys::shortest_path_with_options(
        fst.handle(),
        n,
        options.unique,
        options.delta,
        weight_threshold,
        state_threshold,
        options.first_path,
    )
    .map(Fst::from_handle)
    .map_err(|exception| Error::operation(Operation::ShortestPath, &exception))
}

/// Parameters of [`shortest_distance`] (the arguments of OpenFST's
/// `ShortestDistance`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShortestDistanceOptions {
    reverse: bool,
    delta: f32,
    first_path: bool,
}

impl ShortestDistanceOptions {
    /// Distances from the start state, delta `1e-6`, a full computation.
    #[must_use]
    pub const fn new() -> ShortestDistanceOptions {
        ShortestDistanceOptions {
            reverse: false,
            delta: SHORTEST_DELTA,
            first_path: false,
        }
    }

    /// Sets whether the distances are from each state to the final states
    /// (`reverse`) rather than from the start state to each state.
    #[must_use]
    pub const fn with_reverse(mut self, reverse: bool) -> ShortestDistanceOptions {
        self.reverse = reverse;
        self
    }

    /// Sets the convergence delta.
    #[must_use]
    pub const fn with_delta(mut self, delta: f32) -> ShortestDistanceOptions {
        self.delta = delta;
        self
    }

    /// Sets whether the computation stops at the first final state
    /// reached; exact only for a tropical FST whose weights are all
    /// non-negative, and then only the distances to the states on the way
    /// are meaningful.
    #[must_use]
    pub const fn with_first_path(mut self, first_path: bool) -> ShortestDistanceOptions {
        self.first_path = first_path;
        self
    }

    /// Whether the distances are to the final states.
    #[must_use]
    pub const fn reverse(&self) -> bool {
        self.reverse
    }

    /// The convergence delta.
    #[must_use]
    pub const fn delta(&self) -> f32 {
        self.delta
    }

    /// Whether the computation stops at the first final state.
    #[must_use]
    pub const fn first_path(&self) -> bool {
        self.first_path
    }
}

impl Default for ShortestDistanceOptions {
    fn default() -> ShortestDistanceOptions {
        ShortestDistanceOptions::new()
    }
}

/// The shortest distance from the start state to every state, or with
/// [`ShortestDistanceOptions::with_reverse`] from every state to the final
/// states (OpenFST's `ShortestDistance`): one weight per state, indexed by
/// state id, [`Weight::ZERO`] for a state no path reaches. An FST without
/// a start state has every distance zero.
///
/// ```
/// use openfst::{shortest_distance, Fst, ShortestDistanceOptions, Tr, Weight};
///
/// // 0 -a/1-> 1 -b/3-> 2, with 2 final.
/// let mut fst = Fst::new();
/// let s0 = fst.add_state();
/// let s1 = fst.add_state();
/// let s2 = fst.add_state();
/// fst.set_start(s0)?;
/// fst.set_final(s2, Weight::ONE)?;
/// fst.add_arc(s0, Tr::new(b'a'.into(), b'a'.into(), Weight::new(1.0), s1))?;
/// fst.add_arc(s1, Tr::new(b'b'.into(), b'b'.into(), Weight::new(3.0), s2))?;
///
/// let from_start = shortest_distance(&fst, &ShortestDistanceOptions::new())?;
/// assert_eq!(from_start, [Weight::ONE, Weight::new(1.0), Weight::new(4.0)]);
/// let to_final = shortest_distance(&fst, &ShortestDistanceOptions::new().with_reverse(true))?;
/// assert_eq!(to_final, [Weight::new(4.0), Weight::new(3.0), Weight::ONE]);
/// # Ok::<(), openfst::Error>(())
/// ```
///
/// # Errors
///
/// [`Error::Operation`] for a delta that is not positive and finite, an
/// input in the error state, or distances that do not converge (a negative
/// cycle).
pub fn shortest_distance(
    fst: &(impl FstView + ?Sized),
    options: &ShortestDistanceOptions,
) -> Result<Vec<Weight>> {
    check_delta(options.delta, Operation::ShortestDistance)?;
    openfst_sys::shortest_distance(
        fst.handle(),
        options.reverse,
        options.delta,
        options.first_path,
    )
    .map(|distances| distances.into_iter().map(Weight::new).collect())
    .map_err(|exception| Error::operation(Operation::ShortestDistance, &exception))
}

/// Parameters of [`Fst::prune_with`] and [`prune`] (OpenFST's
/// `PruneOptions`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PruneOptions {
    weight_threshold: Option<Weight>,
    state_threshold: Option<usize>,
    delta: f32,
}

impl PruneOptions {
    /// No thresholds (nothing pruned but states on no successful path),
    /// delta `1e-6`.
    #[must_use]
    pub const fn new() -> PruneOptions {
        PruneOptions {
            weight_threshold: None,
            state_threshold: None,
            delta: SHORTEST_DELTA,
        }
    }

    /// Keeps only the paths whose weight is within `threshold` of the
    /// best path's.
    #[must_use]
    pub const fn with_weight_threshold(mut self, threshold: Weight) -> PruneOptions {
        self.weight_threshold = Some(threshold);
        self
    }

    /// Keeps at most `threshold` states, the best-reachable first.
    #[must_use]
    pub const fn with_state_threshold(mut self, threshold: usize) -> PruneOptions {
        self.state_threshold = Some(threshold);
        self
    }

    /// Sets the convergence delta of the shortest distances.
    #[must_use]
    pub const fn with_delta(mut self, delta: f32) -> PruneOptions {
        self.delta = delta;
        self
    }

    /// The weight threshold; `None` for none.
    #[must_use]
    pub const fn weight_threshold(&self) -> Option<Weight> {
        self.weight_threshold
    }

    /// The state threshold; `None` for none.
    #[must_use]
    pub const fn state_threshold(&self) -> Option<usize> {
        self.state_threshold
    }

    /// The convergence delta.
    #[must_use]
    pub const fn delta(&self) -> f32 {
        self.delta
    }
}

impl Default for PruneOptions {
    fn default() -> PruneOptions {
        PruneOptions::new()
    }
}

impl Fst {
    /// [`Fst::prune`] with every option (OpenFST's `Prune`): removes the
    /// states and transitions on no path within the weight threshold of
    /// the best path, and beyond the state threshold. The shortest
    /// distances are computed and checked first, so an FST whose distances
    /// do not converge is an error rather than an undefined pruning.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidWeight`] for a weight threshold that is not a
    /// member, and [`Error::Operation`] for a state threshold beyond
    /// `i32::MAX`, a delta that is not positive and finite, distances that
    /// do not converge (a negative cycle), an FST in the error state, or
    /// one OpenFST leaves there.
    pub fn prune_with(&mut self, options: &PruneOptions) -> Result<()> {
        let weight_threshold = weight_threshold_raw(options.weight_threshold)?;
        let state_threshold = state_threshold_raw(options.state_threshold, Operation::Prune)?;
        check_delta(options.delta, Operation::Prune)?;
        openfst_sys::fst_prune_with(self.pin(), weight_threshold, state_threshold, options.delta)
            .map_err(|exception| Error::operation(Operation::Prune, &exception))
    }
}

/// A pruned copy of `fst`; see [`Fst::prune_with`].
///
/// # Errors
///
/// As [`Fst::prune_with`], plus [`Error::Operation`] when the copy fails.
pub fn prune(fst: &(impl FstView + ?Sized), options: &PruneOptions) -> Result<Fst> {
    let mut copy = fst.to_fst()?;
    copy.prune_with(options)?;
    Ok(copy)
}

/// Parameters of [`Fst::rm_epsilon_with`] (the arguments of OpenFST's
/// `RmEpsilon`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RmEpsilonOptions {
    connect: bool,
    weight_threshold: Option<Weight>,
    state_threshold: Option<usize>,
    delta: f32,
}

impl RmEpsilonOptions {
    /// Connect the result, no pruning, delta `1e-6`.
    #[must_use]
    pub const fn new() -> RmEpsilonOptions {
        RmEpsilonOptions {
            connect: true,
            weight_threshold: None,
            state_threshold: None,
            delta: SHORTEST_DELTA,
        }
    }

    /// Sets whether the result is connected afterwards. OpenFST treats
    /// `connect` as set whenever a threshold is.
    #[must_use]
    pub const fn with_connect(mut self, connect: bool) -> RmEpsilonOptions {
        self.connect = connect;
        self
    }

    /// Prunes the result as [`PruneOptions::with_weight_threshold`] would.
    #[must_use]
    pub const fn with_weight_threshold(mut self, threshold: Weight) -> RmEpsilonOptions {
        self.weight_threshold = Some(threshold);
        self
    }

    /// Prunes the result as [`PruneOptions::with_state_threshold`] would.
    #[must_use]
    pub const fn with_state_threshold(mut self, threshold: usize) -> RmEpsilonOptions {
        self.state_threshold = Some(threshold);
        self
    }

    /// Sets the convergence delta of the epsilon-closure distances (and of
    /// the pruning).
    #[must_use]
    pub const fn with_delta(mut self, delta: f32) -> RmEpsilonOptions {
        self.delta = delta;
        self
    }

    /// Whether the result is connected afterwards.
    #[must_use]
    pub const fn connect(&self) -> bool {
        self.connect
    }

    /// The weight threshold; `None` for no pruning.
    #[must_use]
    pub const fn weight_threshold(&self) -> Option<Weight> {
        self.weight_threshold
    }

    /// The state threshold; `None` for no pruning.
    #[must_use]
    pub const fn state_threshold(&self) -> Option<usize> {
        self.state_threshold
    }

    /// The convergence delta.
    #[must_use]
    pub const fn delta(&self) -> f32 {
        self.delta
    }
}

impl Default for RmEpsilonOptions {
    fn default() -> RmEpsilonOptions {
        RmEpsilonOptions::new()
    }
}

impl Fst {
    /// [`Fst::rm_epsilon`] with every option: removes the epsilon
    /// transitions, connects the result unless told not to, and prunes it
    /// as [`Fst::prune_with`] would when a threshold is set (the pruning
    /// is this crate's checked one, run after the removal, rather than
    /// OpenFST's internal unchecked one).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidWeight`] for a weight threshold that is not a
    /// member, and [`Error::Operation`] for a state threshold beyond
    /// `i32::MAX`, a delta that is not positive and finite, distances that
    /// do not converge, an FST in the error state, or a result that fails
    /// validation.
    pub fn rm_epsilon_with(&mut self, options: &RmEpsilonOptions) -> Result<()> {
        let weight_threshold = weight_threshold_raw(options.weight_threshold)?;
        let state_threshold = state_threshold_raw(options.state_threshold, Operation::RmEpsilon)?;
        check_delta(options.delta, Operation::RmEpsilon)?;
        openfst_sys::fst_rm_epsilon_with(
            self.pin(),
            options.connect,
            weight_threshold,
            state_threshold,
            options.delta,
        )
        .map_err(|exception| Error::operation(Operation::RmEpsilon, &exception))
    }
}

/// How [`rand_gen`] picks the transition to follow at each state (OpenFST's
/// arc selectors in `randgen.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RandArcSelector {
    /// Every transition (and stopping at a final state) equally likely
    /// (`UniformArcSelector`).
    Uniform,
    /// Each transition with probability proportional to `exp(-cost)`, as
    /// the tropical weights are negative log probabilities
    /// (`LogProbArcSelector`).
    LogProb,
}

/// Parameters of [`rand_gen`] (OpenFST's `RandGenOptions` and the
/// selector's seed).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RandGenOptions {
    max_length: usize,
    npath: usize,
    weighted: bool,
    remove_total_weight: bool,
    seed: u64,
    selector: RandArcSelector,
}

impl RandGenOptions {
    /// Paths of any length up to `i32::MAX`, one path, an unweighted
    /// result, seed `0`, the uniform selector.
    #[must_use]
    pub const fn new() -> RandGenOptions {
        RandGenOptions {
            max_length: MAX_PATH_LENGTH,
            npath: 1,
            weighted: false,
            remove_total_weight: false,
            seed: 0,
            selector: RandArcSelector::Uniform,
        }
    }

    /// Sets the longest path generated; a walk that long stops there.
    #[must_use]
    pub const fn with_max_length(mut self, max_length: usize) -> RandGenOptions {
        self.max_length = max_length;
        self
    }

    /// Sets how many paths to generate.
    #[must_use]
    pub const fn with_npath(mut self, npath: usize) -> RandGenOptions {
        self.npath = npath;
        self
    }

    /// Sets whether the result is weighted by how often each path was
    /// generated (a tree with one transition per distinct prefix and the
    /// negative log of the path counts as weights) or is an unweighted
    /// tree with one branch per path.
    #[must_use]
    pub const fn with_weighted(mut self, weighted: bool) -> RandGenOptions {
        self.weighted = weighted;
        self
    }

    /// Sets whether, for a weighted result, the total weight is removed so
    /// that the weights are the paths' probabilities rather than counts.
    #[must_use]
    pub const fn with_remove_total_weight(mut self, remove: bool) -> RandGenOptions {
        self.remove_total_weight = remove;
        self
    }

    /// Sets the seed of the selector's random generator; the same seed on
    /// the same FST generates the same paths.
    #[must_use]
    pub const fn with_seed(mut self, seed: u64) -> RandGenOptions {
        self.seed = seed;
        self
    }

    /// Sets how transitions are picked.
    #[must_use]
    pub const fn with_selector(mut self, selector: RandArcSelector) -> RandGenOptions {
        self.selector = selector;
        self
    }

    /// The longest path generated.
    #[must_use]
    pub const fn max_length(&self) -> usize {
        self.max_length
    }

    /// How many paths are generated.
    #[must_use]
    pub const fn npath(&self) -> usize {
        self.npath
    }

    /// Whether the result is weighted by path counts.
    #[must_use]
    pub const fn weighted(&self) -> bool {
        self.weighted
    }

    /// Whether the total weight is removed from a weighted result.
    #[must_use]
    pub const fn remove_total_weight(&self) -> bool {
        self.remove_total_weight
    }

    /// The random seed.
    #[must_use]
    pub const fn seed(&self) -> u64 {
        self.seed
    }

    /// How transitions are picked.
    #[must_use]
    pub const fn selector(&self) -> RandArcSelector {
        self.selector
    }
}

impl Default for RandGenOptions {
    fn default() -> RandGenOptions {
        RandGenOptions::new()
    }
}

/// Random paths of `fst` as an FST (OpenFST's `RandGen`): a tree of
/// `npath` walks from the start state, each picking transitions with the
/// selector until it stops at a final state or reaches the maximum length,
/// as [`RandGenOptions`] says. A walk that ends at a non-final state (the
/// length limit, or a state with no way on) yields no path.
///
/// # Errors
///
/// [`Error::Operation`] for a length or path count beyond `i32::MAX`, an
/// input in the error state, or a result that fails validation.
pub fn rand_gen(fst: &(impl FstView + ?Sized), options: &RandGenOptions) -> Result<Fst> {
    let max_length = count_raw(options.max_length, "maximum length", Operation::RandGen)?;
    let npath = count_raw(options.npath, "path count", Operation::RandGen)?;
    openfst_sys::rand_gen(
        fst.handle(),
        max_length,
        npath,
        options.weighted,
        options.remove_total_weight,
        options.seed,
        options.selector == RandArcSelector::LogProb,
    )
    .map(Fst::from_handle)
    .map_err(|exception| Error::operation(Operation::RandGen, &exception))
}
