//! Owned FSTs: the mutable [`Fst`] (`VectorFst`) and the immutable,
//! arc-sorted, shareable [`SortedFst`] (`ConstFst`).

use std::ffi::c_void;
use std::fmt;
use std::path::Path;
use std::pin::Pin;

use cxx::UniquePtr;

use crate::error::{Error, Operation, Result};
use crate::io::path_for;
use crate::symbol_table::SymbolTable;
use crate::types::{Label, StateId, Tr};
use crate::weight::Weight;

/// Which side of the arcs an [`ArcSort`](Fst::arc_sort) orders by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SortOrder {
    /// Sort arcs by input label: the right-hand side of a composition.
    InputLabel,
    /// Sort arcs by output label: the left-hand side of a composition.
    OutputLabel,
}

/// Which label side [`Fst::project`] keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProjectType {
    /// Copy input labels onto the output side.
    Input,
    /// Copy output labels onto the input side.
    Output,
}

/// A set of OpenFST property bits (`fst/properties.h`), as a snapshot of
/// what is known about an FST or as a mask to ask about.
///
/// Three bits are *binary* and fixed by the FST's type: [`EXPANDED`],
/// [`MUTABLE`] and [`ERROR`]. The rest come in *trinary* pairs such as
/// [`ACCEPTOR`] / [`NOT_ACCEPTOR`]: one of the pair set means the property
/// is known to hold or known not to; neither set means it has not been
/// computed. [`FstView::properties`] computes every pair;
/// [`FstView::known_properties`] reports only what is already known.
///
/// [`EXPANDED`]: Properties::EXPANDED
/// [`MUTABLE`]: Properties::MUTABLE
/// [`ERROR`]: Properties::ERROR
/// [`ACCEPTOR`]: Properties::ACCEPTOR
/// [`NOT_ACCEPTOR`]: Properties::NOT_ACCEPTOR
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Properties(u64);

impl Properties {
    /// No bits.
    pub const EMPTY: Properties = Properties(0);
    /// Every bit below: OpenFST's `kFstProperties`.
    pub const ALL: Properties = Properties(0x0000_FFFF_FFFF_0007);

    /// The FST's states can be counted and indexed (`kExpanded`).
    pub const EXPANDED: Properties = Properties(0x0000_0000_0000_0001);
    /// The FST can be modified in place (`kMutable`).
    pub const MUTABLE: Properties = Properties(0x0000_0000_0000_0002);
    /// An operation failed on this FST (`kError`).
    pub const ERROR: Properties = Properties(0x0000_0000_0000_0004);

    /// Input and output labels are equal on every arc (`kAcceptor`).
    pub const ACCEPTOR: Properties = Properties(0x0000_0000_0001_0000);
    /// Some arc has different input and output labels (`kNotAcceptor`).
    pub const NOT_ACCEPTOR: Properties = Properties(0x0000_0000_0002_0000);
    /// No state has two arcs with the same input label, and no input
    /// epsilons (`kIDeterministic`).
    pub const INPUT_DETERMINISTIC: Properties = Properties(0x0000_0000_0004_0000);
    /// Some state has two arcs with the same input label
    /// (`kNonIDeterministic`).
    pub const NON_INPUT_DETERMINISTIC: Properties = Properties(0x0000_0000_0008_0000);
    /// No state has two arcs with the same output label, and no output
    /// epsilons (`kODeterministic`).
    pub const OUTPUT_DETERMINISTIC: Properties = Properties(0x0000_0000_0010_0000);
    /// Some state has two arcs with the same output label
    /// (`kNonODeterministic`).
    pub const NON_OUTPUT_DETERMINISTIC: Properties = Properties(0x0000_0000_0020_0000);
    /// Some arc has both labels epsilon (`kEpsilons`).
    pub const EPSILONS: Properties = Properties(0x0000_0000_0040_0000);
    /// No arc has both labels epsilon (`kNoEpsilons`).
    pub const NO_EPSILONS: Properties = Properties(0x0000_0000_0080_0000);
    /// Some arc has an epsilon input label (`kIEpsilons`).
    pub const INPUT_EPSILONS: Properties = Properties(0x0000_0000_0100_0000);
    /// No arc has an epsilon input label (`kNoIEpsilons`).
    pub const NO_INPUT_EPSILONS: Properties = Properties(0x0000_0000_0200_0000);
    /// Some arc has an epsilon output label (`kOEpsilons`).
    pub const OUTPUT_EPSILONS: Properties = Properties(0x0000_0000_0400_0000);
    /// No arc has an epsilon output label (`kNoOEpsilons`).
    pub const NO_OUTPUT_EPSILONS: Properties = Properties(0x0000_0000_0800_0000);
    /// Arcs of every state are sorted by input label (`kILabelSorted`).
    pub const INPUT_LABEL_SORTED: Properties = Properties(0x0000_0000_1000_0000);
    /// Arcs of some state are not sorted by input label
    /// (`kNotILabelSorted`).
    pub const NOT_INPUT_LABEL_SORTED: Properties = Properties(0x0000_0000_2000_0000);
    /// Arcs of every state are sorted by output label (`kOLabelSorted`).
    pub const OUTPUT_LABEL_SORTED: Properties = Properties(0x0000_0000_4000_0000);
    /// Arcs of some state are not sorted by output label
    /// (`kNotOLabelSorted`).
    pub const NOT_OUTPUT_LABEL_SORTED: Properties = Properties(0x0000_0000_8000_0000);
    /// Some arc or final weight is neither zero nor one (`kWeighted`).
    pub const WEIGHTED: Properties = Properties(0x0000_0001_0000_0000);
    /// Every arc and final weight is zero or one (`kUnweighted`).
    pub const UNWEIGHTED: Properties = Properties(0x0000_0002_0000_0000);
    /// The FST has a cycle (`kCyclic`).
    pub const CYCLIC: Properties = Properties(0x0000_0004_0000_0000);
    /// The FST has no cycles (`kAcyclic`).
    pub const ACYCLIC: Properties = Properties(0x0000_0008_0000_0000);
    /// The start state is on a cycle (`kInitialCyclic`).
    pub const INITIAL_CYCLIC: Properties = Properties(0x0000_0010_0000_0000);
    /// The start state is on no cycle (`kInitialAcyclic`).
    pub const INITIAL_ACYCLIC: Properties = Properties(0x0000_0020_0000_0000);
    /// States are numbered in topological order (`kTopSorted`).
    pub const TOP_SORTED: Properties = Properties(0x0000_0040_0000_0000);
    /// States are not numbered in topological order (`kNotTopSorted`).
    pub const NOT_TOP_SORTED: Properties = Properties(0x0000_0080_0000_0000);
    /// Every state is reachable from the start state (`kAccessible`).
    pub const ACCESSIBLE: Properties = Properties(0x0000_0100_0000_0000);
    /// Some state is unreachable from the start state (`kNotAccessible`).
    pub const NOT_ACCESSIBLE: Properties = Properties(0x0000_0200_0000_0000);
    /// Every state can reach a final state (`kCoAccessible`).
    pub const COACCESSIBLE: Properties = Properties(0x0000_0400_0000_0000);
    /// Some state cannot reach a final state (`kNotCoAccessible`).
    pub const NOT_COACCESSIBLE: Properties = Properties(0x0000_0800_0000_0000);
    /// One final state and a single path from the start state to it, no
    /// epsilons in the way (`kString`).
    pub const STRING: Properties = Properties(0x0000_1000_0000_0000);
    /// Not a single string (`kNotString`).
    pub const NOT_STRING: Properties = Properties(0x0000_2000_0000_0000);
    /// Some cycle has a weight other than one (`kWeightedCycles`).
    pub const WEIGHTED_CYCLES: Properties = Properties(0x0000_4000_0000_0000);
    /// Every cycle has weight one (`kUnweightedCycles`).
    pub const UNWEIGHTED_CYCLES: Properties = Properties(0x0000_8000_0000_0000);

    const NAMES: [(Properties, &'static str); 35] = [
        (Self::EXPANDED, "EXPANDED"),
        (Self::MUTABLE, "MUTABLE"),
        (Self::ERROR, "ERROR"),
        (Self::ACCEPTOR, "ACCEPTOR"),
        (Self::NOT_ACCEPTOR, "NOT_ACCEPTOR"),
        (Self::INPUT_DETERMINISTIC, "INPUT_DETERMINISTIC"),
        (Self::NON_INPUT_DETERMINISTIC, "NON_INPUT_DETERMINISTIC"),
        (Self::OUTPUT_DETERMINISTIC, "OUTPUT_DETERMINISTIC"),
        (Self::NON_OUTPUT_DETERMINISTIC, "NON_OUTPUT_DETERMINISTIC"),
        (Self::EPSILONS, "EPSILONS"),
        (Self::NO_EPSILONS, "NO_EPSILONS"),
        (Self::INPUT_EPSILONS, "INPUT_EPSILONS"),
        (Self::NO_INPUT_EPSILONS, "NO_INPUT_EPSILONS"),
        (Self::OUTPUT_EPSILONS, "OUTPUT_EPSILONS"),
        (Self::NO_OUTPUT_EPSILONS, "NO_OUTPUT_EPSILONS"),
        (Self::INPUT_LABEL_SORTED, "INPUT_LABEL_SORTED"),
        (Self::NOT_INPUT_LABEL_SORTED, "NOT_INPUT_LABEL_SORTED"),
        (Self::OUTPUT_LABEL_SORTED, "OUTPUT_LABEL_SORTED"),
        (Self::NOT_OUTPUT_LABEL_SORTED, "NOT_OUTPUT_LABEL_SORTED"),
        (Self::WEIGHTED, "WEIGHTED"),
        (Self::UNWEIGHTED, "UNWEIGHTED"),
        (Self::CYCLIC, "CYCLIC"),
        (Self::ACYCLIC, "ACYCLIC"),
        (Self::INITIAL_CYCLIC, "INITIAL_CYCLIC"),
        (Self::INITIAL_ACYCLIC, "INITIAL_ACYCLIC"),
        (Self::TOP_SORTED, "TOP_SORTED"),
        (Self::NOT_TOP_SORTED, "NOT_TOP_SORTED"),
        (Self::ACCESSIBLE, "ACCESSIBLE"),
        (Self::NOT_ACCESSIBLE, "NOT_ACCESSIBLE"),
        (Self::COACCESSIBLE, "COACCESSIBLE"),
        (Self::NOT_COACCESSIBLE, "NOT_COACCESSIBLE"),
        (Self::STRING, "STRING"),
        (Self::NOT_STRING, "NOT_STRING"),
        (Self::WEIGHTED_CYCLES, "WEIGHTED_CYCLES"),
        (Self::UNWEIGHTED_CYCLES, "UNWEIGHTED_CYCLES"),
    ];

    /// The raw OpenFST property bits (`fst/properties.h`).
    #[must_use]
    pub const fn bits(self) -> u64 {
        self.0
    }

    /// A set from raw bits, kept as given (bits OpenFST does not define
    /// included; see [`Properties::from_bits_truncate`]).
    #[must_use]
    pub const fn from_bits(bits: u64) -> Properties {
        Properties(bits)
    }

    /// A set from raw bits, keeping only the bits OpenFST defines
    /// ([`Properties::ALL`]).
    #[must_use]
    pub const fn from_bits_truncate(bits: u64) -> Properties {
        Properties(bits & Self::ALL.0)
    }

    /// True when every bit of `other` is set.
    #[must_use]
    pub const fn contains(self, other: Properties) -> bool {
        self.0 & other.0 == other.0
    }

    /// True when some bit of `other` is set.
    #[must_use]
    pub const fn intersects(self, other: Properties) -> bool {
        self.0 & other.0 != 0
    }

    /// True when no bit is set.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The bits of either set.
    #[must_use]
    pub const fn union(self, other: Properties) -> Properties {
        Properties(self.0 | other.0)
    }

    /// The bits of both sets.
    #[must_use]
    pub const fn intersection(self, other: Properties) -> Properties {
        Properties(self.0 & other.0)
    }

    /// The bits of this set that are not in `other`.
    #[must_use]
    pub const fn difference(self, other: Properties) -> Properties {
        Properties(self.0 & !other.0)
    }

    /// The states can be counted and indexed ([`Properties::EXPANDED`]).
    #[must_use]
    pub const fn is_expanded(self) -> bool {
        self.intersects(Self::EXPANDED)
    }

    /// The FST can be modified in place ([`Properties::MUTABLE`]).
    #[must_use]
    pub const fn is_mutable(self) -> bool {
        self.intersects(Self::MUTABLE)
    }

    /// An operation failed on this FST ([`Properties::ERROR`]).
    #[must_use]
    pub const fn has_error(self) -> bool {
        self.intersects(Self::ERROR)
    }

    /// Input and output labels are equal on every arc
    /// ([`Properties::ACCEPTOR`]).
    #[must_use]
    pub const fn is_acceptor(self) -> bool {
        self.intersects(Self::ACCEPTOR)
    }

    /// Some arc has different input and output labels
    /// ([`Properties::NOT_ACCEPTOR`]).
    #[must_use]
    pub const fn is_not_acceptor(self) -> bool {
        self.intersects(Self::NOT_ACCEPTOR)
    }

    /// Deterministic on input labels ([`Properties::INPUT_DETERMINISTIC`]).
    #[must_use]
    pub const fn is_input_deterministic(self) -> bool {
        self.intersects(Self::INPUT_DETERMINISTIC)
    }

    /// Deterministic on output labels
    /// ([`Properties::OUTPUT_DETERMINISTIC`]).
    #[must_use]
    pub const fn is_output_deterministic(self) -> bool {
        self.intersects(Self::OUTPUT_DETERMINISTIC)
    }

    /// Some arc has both labels epsilon ([`Properties::EPSILONS`]).
    #[must_use]
    pub const fn has_epsilons(self) -> bool {
        self.intersects(Self::EPSILONS)
    }

    /// No arc has both labels epsilon ([`Properties::NO_EPSILONS`]).
    #[must_use]
    pub const fn has_no_epsilons(self) -> bool {
        self.intersects(Self::NO_EPSILONS)
    }

    /// Some arc has an epsilon input label ([`Properties::INPUT_EPSILONS`]).
    #[must_use]
    pub const fn has_input_epsilons(self) -> bool {
        self.intersects(Self::INPUT_EPSILONS)
    }

    /// No arc has an epsilon input label
    /// ([`Properties::NO_INPUT_EPSILONS`]).
    #[must_use]
    pub const fn has_no_input_epsilons(self) -> bool {
        self.intersects(Self::NO_INPUT_EPSILONS)
    }

    /// Some arc has an epsilon output label
    /// ([`Properties::OUTPUT_EPSILONS`]).
    #[must_use]
    pub const fn has_output_epsilons(self) -> bool {
        self.intersects(Self::OUTPUT_EPSILONS)
    }

    /// No arc has an epsilon output label
    /// ([`Properties::NO_OUTPUT_EPSILONS`]).
    #[must_use]
    pub const fn has_no_output_epsilons(self) -> bool {
        self.intersects(Self::NO_OUTPUT_EPSILONS)
    }

    /// Arcs of every state are sorted by input label
    /// ([`Properties::INPUT_LABEL_SORTED`]).
    #[must_use]
    pub const fn is_input_label_sorted(self) -> bool {
        self.intersects(Self::INPUT_LABEL_SORTED)
    }

    /// Arcs of every state are sorted by output label
    /// ([`Properties::OUTPUT_LABEL_SORTED`]).
    #[must_use]
    pub const fn is_output_label_sorted(self) -> bool {
        self.intersects(Self::OUTPUT_LABEL_SORTED)
    }

    /// Some weight is neither zero nor one ([`Properties::WEIGHTED`]).
    #[must_use]
    pub const fn is_weighted(self) -> bool {
        self.intersects(Self::WEIGHTED)
    }

    /// Every weight is zero or one ([`Properties::UNWEIGHTED`]).
    #[must_use]
    pub const fn is_unweighted(self) -> bool {
        self.intersects(Self::UNWEIGHTED)
    }

    /// The FST has a cycle ([`Properties::CYCLIC`]).
    #[must_use]
    pub const fn is_cyclic(self) -> bool {
        self.intersects(Self::CYCLIC)
    }

    /// The FST has no cycles ([`Properties::ACYCLIC`]).
    #[must_use]
    pub const fn is_acyclic(self) -> bool {
        self.intersects(Self::ACYCLIC)
    }

    /// The start state is on a cycle ([`Properties::INITIAL_CYCLIC`]).
    #[must_use]
    pub const fn is_initial_cyclic(self) -> bool {
        self.intersects(Self::INITIAL_CYCLIC)
    }

    /// The start state is on no cycle ([`Properties::INITIAL_ACYCLIC`]).
    #[must_use]
    pub const fn is_initial_acyclic(self) -> bool {
        self.intersects(Self::INITIAL_ACYCLIC)
    }

    /// States are numbered in topological order
    /// ([`Properties::TOP_SORTED`]).
    #[must_use]
    pub const fn is_top_sorted(self) -> bool {
        self.intersects(Self::TOP_SORTED)
    }

    /// Every state is reachable from the start state
    /// ([`Properties::ACCESSIBLE`]).
    #[must_use]
    pub const fn is_accessible(self) -> bool {
        self.intersects(Self::ACCESSIBLE)
    }

    /// Every state can reach a final state ([`Properties::COACCESSIBLE`]).
    #[must_use]
    pub const fn is_coaccessible(self) -> bool {
        self.intersects(Self::COACCESSIBLE)
    }

    /// A single path, start to one final state ([`Properties::STRING`]).
    #[must_use]
    pub const fn is_string(self) -> bool {
        self.intersects(Self::STRING)
    }

    /// Some cycle has a weight other than one
    /// ([`Properties::WEIGHTED_CYCLES`]).
    #[must_use]
    pub const fn has_weighted_cycles(self) -> bool {
        self.intersects(Self::WEIGHTED_CYCLES)
    }

    /// Every cycle has weight one ([`Properties::UNWEIGHTED_CYCLES`]).
    #[must_use]
    pub const fn has_unweighted_cycles(self) -> bool {
        self.intersects(Self::UNWEIGHTED_CYCLES)
    }
}

impl std::ops::BitOr for Properties {
    type Output = Properties;

    fn bitor(self, other: Properties) -> Properties {
        self.union(other)
    }
}

impl std::ops::BitOrAssign for Properties {
    fn bitor_assign(&mut self, other: Properties) {
        self.0 |= other.0;
    }
}

impl std::ops::BitAnd for Properties {
    type Output = Properties;

    fn bitand(self, other: Properties) -> Properties {
        self.intersection(other)
    }
}

impl std::ops::BitAndAssign for Properties {
    fn bitand_assign(&mut self, other: Properties) {
        self.0 &= other.0;
    }
}

impl std::ops::BitXor for Properties {
    type Output = Properties;

    fn bitxor(self, other: Properties) -> Properties {
        Properties(self.0 ^ other.0)
    }
}

impl std::ops::BitXorAssign for Properties {
    fn bitxor_assign(&mut self, other: Properties) {
        self.0 ^= other.0;
    }
}

impl std::ops::Not for Properties {
    type Output = Properties;

    /// The complement within [`Properties::ALL`].
    fn not(self) -> Properties {
        Properties(!self.0 & Self::ALL.0)
    }
}

impl fmt::Debug for Properties {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Properties(")?;
        let mut first = true;
        for (bit, name) in Self::NAMES {
            if self.intersects(bit) {
                if !first {
                    formatter.write_str(" | ")?;
                }
                formatter.write_str(name)?;
                first = false;
            }
        }
        let unknown = self.0 & !Self::ALL.0;
        if unknown != 0 {
            if !first {
                formatter.write_str(" | ")?;
            }
            write!(formatter, "{unknown:#x}")?;
            first = false;
        }
        if first {
            formatter.write_str("NONE")?;
        }
        formatter.write_str(")")
    }
}

pub(crate) mod sealed {
    pub trait Sealed {
        fn handle(&self) -> &openfst_sys::FstHandle;
    }
}

/// Read-only access shared by [`Fst`] and [`SortedFst`].
///
/// The arcs of a state cross the bridge in one call ([`FstView::arcs`]);
/// paths come back as owned [`Path`](crate::Path)s.
pub trait FstView: sealed::Sealed {
    /// The start state; `None` for an FST with no start state (an empty
    /// FST, or one not yet given a start).
    #[must_use]
    fn start(&self) -> Option<StateId> {
        StateId::from_raw(openfst_sys::fst_start(self.handle()))
    }

    /// Number of states.
    #[must_use]
    fn num_states(&self) -> usize {
        // OpenFST counts are non-negative; a negative one would be a bridge
        // bug and reads as zero rather than wrapping.
        usize::try_from(openfst_sys::fst_num_states(self.handle())).unwrap_or(0)
    }

    /// True when the FST has no states.
    #[must_use]
    fn is_empty(&self) -> bool {
        self.num_states() == 0
    }

    /// The final weight of `state` ([`Weight::ZERO`] when not final).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist, and
    /// [`Error::Operation`] when the bridge fails.
    fn final_weight(&self, state: StateId) -> Result<Weight> {
        check_state(self.handle(), state)?;
        openfst_sys::fst_final_weight(self.handle(), state.raw())
            .map(Weight::new)
            .map_err(|exception| Error::operation(Operation::FinalWeight, &exception))
    }

    /// True when `state` is final (its final weight is not zero).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist, and
    /// [`Error::Operation`] when the bridge fails.
    fn is_final(&self, state: StateId) -> Result<bool> {
        Ok(!self.final_weight(state)?.is_zero())
    }

    /// Number of arcs leaving `state`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist, and
    /// [`Error::Operation`] when the bridge fails.
    fn num_arcs(&self, state: StateId) -> Result<usize> {
        check_state(self.handle(), state)?;
        openfst_sys::fst_num_arcs(self.handle(), state.raw())
            .map(|count| usize::try_from(count).unwrap_or(0))
            .map_err(|exception| Error::operation(Operation::NumArcs, &exception))
    }

    /// The arcs leaving `state`, in stored order, read in one bridge call.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist, and
    /// [`Error::Operation`] when the bridge fails or an arc carries a
    /// negative label or state.
    fn arcs(&self, state: StateId) -> Result<Arcs> {
        check_state(self.handle(), state)?;
        let arcs = openfst_sys::fst_arcs(self.handle(), state.raw())
            .map_err(|exception| Error::operation(Operation::Arcs, &exception))?;
        let trs = arcs
            .iter()
            .map(Tr::try_from_ffi)
            .collect::<Result<Vec<Tr>>>()
            .map_err(|error| Error::Operation {
                operation: Operation::Arcs,
                message: error.to_string(),
            })?;
        Ok(Arcs {
            inner: trs.into_iter(),
        })
    }

    /// Total number of arcs, summed in one bridge call.
    #[must_use]
    fn num_arcs_total(&self) -> usize {
        openfst_sys::fst_num_arcs_total(self.handle())
            .map_or(0, |total| usize::try_from(total).unwrap_or(usize::MAX))
    }

    /// Every property bit ([`Properties::ALL`]), computing the ones not
    /// already known (a traversal on first call; cached by OpenFST
    /// afterwards, until a mutation invalidates them).
    ///
    /// A bridge failure reads as [`Properties::ERROR`];
    /// [`FstView::properties_with`] reports it as an error instead.
    #[must_use]
    fn properties(&self) -> Properties {
        openfst_sys::fst_properties(self.handle(), Properties::ALL.bits(), true)
            .map_or(Properties::ERROR, Properties::from_bits)
    }

    /// The property bits of `mask` that hold, as OpenFST's
    /// `Fst::Properties(mask, compute)`: with `compute` the bits of `mask`
    /// not yet known are computed (a traversal), without it only the bits
    /// already known are reported and nothing is computed.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the bridge fails.
    fn properties_with(&self, mask: Properties, compute: bool) -> Result<Properties> {
        openfst_sys::fst_properties(self.handle(), mask.bits(), compute)
            .map(Properties::from_bits)
            .map_err(|exception| Error::operation(Operation::FstProperties, &exception))
    }

    /// The property bits already known to hold, without computing any:
    /// `properties_with(Properties::ALL, false)`. A trinary property with
    /// neither bit set here has not been computed yet.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the bridge fails.
    fn known_properties(&self) -> Result<Properties> {
        self.properties_with(Properties::ALL, false)
    }

    /// OpenFST's `Verify`: true when the start state is set and in range
    /// and every arc has non-negative labels, a member weight and a
    /// destination in range. OpenFST's reason for a false verdict is
    /// logged, not returned.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the bridge fails.
    fn verify(&self) -> Result<bool> {
        openfst_sys::fst_verify(self.handle())
            .map_err(|exception| Error::operation(Operation::Verify, &exception))
    }

    /// Number of arcs leaving `state` with an epsilon input label.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist, and
    /// [`Error::Operation`] when the bridge fails.
    fn num_input_epsilons(&self, state: StateId) -> Result<usize> {
        check_state(self.handle(), state)?;
        openfst_sys::fst_num_input_epsilons(self.handle(), state.raw())
            .map_err(|exception| Error::operation(Operation::NumEpsilons, &exception))
    }

    /// Number of arcs leaving `state` with an epsilon output label.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist, and
    /// [`Error::Operation`] when the bridge fails.
    fn num_output_epsilons(&self, state: StateId) -> Result<usize> {
        check_state(self.handle(), state)?;
        openfst_sys::fst_num_output_epsilons(self.handle(), state.raw())
            .map_err(|exception| Error::operation(Operation::NumEpsilons, &exception))
    }

    /// OpenFST's type name (`"vector"`, `"const"`).
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the bridge cannot read the type.
    fn type_name(&self) -> Result<String> {
        openfst_sys::fst_type_name(self.handle())
            .map_err(|exception| Error::operation(Operation::FstType, &exception))
    }

    /// The input symbol table, if the FST carries one, with its name.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidUtf8`] for a name that is not valid UTF-8,
    /// [`Error::InvalidLabel`] for a key outside the 32-bit label range,
    /// and [`Error::Operation`] when the bridge fails.
    fn input_symbols(&self) -> Result<Option<SymbolTable>> {
        if !openfst_sys::fst_has_input_symbols(self.handle()) {
            return Ok(None);
        }
        let data = openfst_sys::fst_input_symbol_table(self.handle())
            .map_err(|exception| Error::operation(Operation::InputSymbols, &exception))?;
        SymbolTable::from_data(data).map(Some)
    }

    /// The output symbol table, if the FST carries one, with its name.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidUtf8`] for a name that is not valid UTF-8,
    /// [`Error::InvalidLabel`] for a key outside the 32-bit label range,
    /// and [`Error::Operation`] when the bridge fails.
    fn output_symbols(&self) -> Result<Option<SymbolTable>> {
        if !openfst_sys::fst_has_output_symbols(self.handle()) {
            return Ok(None);
        }
        let data = openfst_sys::fst_output_symbol_table(self.handle())
            .map_err(|exception| Error::operation(Operation::OutputSymbols, &exception))?;
        SymbolTable::from_data(data).map(Some)
    }

    /// Writes the FST in OpenFST's binary `.fst` format, as its stored
    /// type (`vector` for an [`Fst`], `const` for a [`SortedFst`]) with its
    /// symbol tables, creating or truncating the file. Readable back with
    /// [`Fst::read_file`] or [`SortedFst::read_file`], and by OpenFST's
    /// own tools.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] for an empty path (OpenFST would write to
    /// standard output), a file that cannot be written, or an FST in the
    /// error state.
    fn write_file(&self, path: impl AsRef<Path>) -> Result<()>
    where
        Self: Sized,
    {
        let bytes = path_for(path.as_ref(), Operation::FstWrite)?;
        openfst_sys::fst_write_file(self.handle(), bytes)
            .map_err(|exception| Error::operation(Operation::FstWrite, &exception))
    }

    /// The FST in OpenFST's binary `.fst` format, as
    /// [`FstView::write_file`] would write it.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the FST is in the error state or the
    /// bridge fails.
    fn write_bytes(&self) -> Result<Vec<u8>> {
        openfst_sys::fst_write_bytes(self.handle())
            .map_err(|exception| Error::operation(Operation::FstWrite, &exception))
    }

    /// An owned, mutable copy.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the copy fails or the source is in
    /// OpenFST's error state, since the copy would carry it.
    fn to_fst(&self) -> Result<Fst> {
        let copy = openfst_sys::fst_copy(self.handle())
            .map_err(|exception| Error::operation(Operation::FstCopy, &exception))?;
        // Read only the tracked error bit; `properties()` would compute the
        // uncomputed ones with a traversal on every copy.
        let error_bit = openfst_sys::fst_properties(&copy, Properties::ERROR.bits(), false)
            .map_err(|exception| Error::operation(Operation::FstCopy, &exception))?;
        if Properties::from_bits(error_bit).has_error() {
            return Err(Error::Operation {
                operation: Operation::FstCopy,
                message: "the source FST is in the error state".to_owned(),
            });
        }
        Ok(Fst::from_handle(copy))
    }

    /// An immutable, arc-sorted copy for sharing across threads.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the copy, the sort, or the `ConstFst`
    /// conversion fails.
    fn to_sorted(&self, order: SortOrder) -> Result<SortedFst> {
        self.to_fst()?.into_sorted(order)
    }

    /// The underlying `fst::ExpandedFst<fst::StdArc>` as a raw pointer, for
    /// C++ code linked against the same OpenFST. The pointer is never null
    /// and stays valid for as long as this FST lives and is not mutated.
    ///
    /// # Using the pointer
    ///
    /// Dereferencing it is unsafe: the caller must not mutate or delete the
    /// object behind it, and must not use it after this FST is dropped or
    /// (for an [`Fst`]) after a `&mut self` method runs.
    #[must_use]
    fn as_raw_expanded_fst(&self) -> *const c_void {
        openfst_sys::fst_as_expanded_ptr(self.handle()).cast::<c_void>()
    }

    /// The bridge's `FstHandle` as a raw pointer, for callers that drive the
    /// `openfst-sys` functions directly. The pointer is never null and stays
    /// valid for as long as this FST lives.
    ///
    /// # Using the pointer
    ///
    /// Dereferencing it is unsafe: the caller must not mutate or delete the
    /// handle through it, and must not use it after this FST is dropped.
    #[must_use]
    fn as_raw_handle(&self) -> *const openfst_sys::FstHandle {
        std::ptr::from_ref(self.handle())
    }
}

/// `Ok` when `state` exists in the FST behind `handle`.
fn check_state(handle: &openfst_sys::FstHandle, state: StateId) -> Result<()> {
    let num_states = usize::try_from(openfst_sys::fst_num_states(handle)).unwrap_or(0);
    if state.index() < num_states {
        Ok(())
    } else {
        Err(Error::InvalidState { state })
    }
}

/// Iterator over the arcs of one state, read from the FST in one call when
/// it was created; it borrows nothing.
#[derive(Clone, Debug)]
pub struct Arcs {
    inner: std::vec::IntoIter<Tr>,
}

impl Iterator for Arcs {
    type Item = Tr;

    fn next(&mut self) -> Option<Tr> {
        self.inner.next()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }

    fn nth(&mut self, n: usize) -> Option<Tr> {
        self.inner.nth(n)
    }

    fn count(self) -> usize {
        self.inner.count()
    }

    fn last(self) -> Option<Tr> {
        self.inner.last()
    }
}

impl ExactSizeIterator for Arcs {}

impl DoubleEndedIterator for Arcs {
    fn next_back(&mut self) -> Option<Tr> {
        self.inner.next_back()
    }

    fn nth_back(&mut self, n: usize) -> Option<Tr> {
        self.inner.nth_back(n)
    }
}

impl std::iter::FusedIterator for Arcs {}

/// An owned, mutable `VectorFst<StdArc>`.
///
/// `Send` but not `Sync`: OpenFST's mutable FSTs are only
/// "thread-compatible", so one thread at a time may touch one. Convert to a
/// [`SortedFst`] to share a grammar across threads.
///
/// ```compile_fail
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<openfst::Fst>();
/// ```
pub struct Fst {
    inner: UniquePtr<openfst_sys::FstHandle>,
}

// SAFETY: a VectorFst has no thread affinity; moving it between threads is
// fine as long as only one thread uses it at a time, which `!Sync` ensures.
unsafe impl Send for Fst {}

impl sealed::Sealed for Fst {
    fn handle(&self) -> &openfst_sys::FstHandle {
        &self.inner
    }
}

impl FstView for Fst {}

impl Fst {
    pub(crate) fn from_handle(inner: UniquePtr<openfst_sys::FstHandle>) -> Fst {
        crate::initialize();
        Fst { inner }
    }

    pub(crate) fn pin(&mut self) -> Pin<&mut openfst_sys::FstHandle> {
        self.inner.pin_mut()
    }

    /// An empty FST with no states.
    ///
    /// # Panics
    ///
    /// When the C++ side cannot allocate the FST; [`Fst::try_new`] reports
    /// that as an error instead.
    #[must_use]
    pub fn new() -> Fst {
        Fst::try_new().expect("VectorFst allocation failed")
    }

    /// An empty FST with no states.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the C++ side cannot allocate the FST.
    pub fn try_new() -> Result<Fst> {
        crate::initialize();
        openfst_sys::fst_new()
            .map(Fst::from_handle)
            .map_err(|exception| Error::operation(Operation::FstNew, &exception))
    }

    /// Reads a binary `.fst` file (`fstcompile`'s output, or
    /// [`FstView::write_file`]'s) into a mutable FST, whatever its stored
    /// type (`vector` or `const`). The file is bounds-checked against its
    /// own size before OpenFST deserializes it, only the `vector` and
    /// `const` types are accepted (never a type OpenFST would load a shared
    /// object for), its stored property bits are discarded, and the result
    /// is validated; so a corrupt file is an [`Error`], not an
    /// out-of-bounds read.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] for an empty path, a file that cannot be read
    /// or is not seekable, or anything that is not a well-formed `vector`
    /// or `const` FST of `standard` arcs.
    pub fn read_file(path: impl AsRef<Path>) -> Result<Fst> {
        crate::initialize();
        let bytes = path_for(path.as_ref(), Operation::FstRead)?;
        openfst_sys::fst_read_file(bytes)
            .map(Fst::from_handle)
            .map_err(|exception| Error::operation(Operation::FstRead, &exception))
    }

    /// [`Fst::read_file`] on bytes already in memory.
    ///
    /// ```
    /// use openfst::{Fst, FstView, Label, Tr, Weight};
    ///
    /// let mut fst = Fst::new();
    /// let start = fst.add_state();
    /// let end = fst.add_state();
    /// fst.set_start(start)?;
    /// fst.set_final(end, Weight::ONE)?;
    /// fst.add_arc(start, Tr::new(b'a'.into(), b'b'.into(), Weight::new(0.5), end))?;
    ///
    /// // The same bytes `FstView::write_file` would put on disk.
    /// let bytes = fst.write_bytes()?;
    /// let read = Fst::read_bytes(&bytes)?;
    /// assert_eq!(read.num_states(), 2);
    /// let arc = read.arcs(start)?.next().expect("the arc survives the round trip");
    /// assert_eq!(arc.olabel, Label::from(b'b'));
    /// assert_eq!(arc.weight, Weight::new(0.5));
    ///
    /// // Anything else is an error, never an out-of-bounds read.
    /// assert!(Fst::read_bytes(b"not an fst").is_err());
    /// assert!(Fst::read_bytes(&bytes[..bytes.len() / 2]).is_err());
    /// # Ok::<(), openfst::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the bytes are not a well-formed `vector`
    /// or `const` FST of `standard` arcs.
    pub fn read_bytes(bytes: &[u8]) -> Result<Fst> {
        crate::initialize();
        openfst_sys::fst_read_bytes(bytes)
            .map(Fst::from_handle)
            .map_err(|exception| Error::operation(Operation::FstRead, &exception))
    }

    /// Attaches a copy of `table` as the input symbol table, or removes the
    /// table with `None`. The copy, name included, is what
    /// [`FstView::input_symbols`] reads back and what [`FstView::write_file`]
    /// and [`FarWriter`](crate::FarWriter) store.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the bridge fails.
    pub fn set_input_symbols(&mut self, table: Option<&SymbolTable>) -> Result<()> {
        match table {
            Some(table) => openfst_sys::fst_set_input_symbols(self.pin(), &table.to_data()),
            None => openfst_sys::fst_clear_input_symbols(self.pin()),
        }
        .map_err(|exception| Error::operation(Operation::SetInputSymbols, &exception))
    }

    /// Attaches a copy of `table` as the output symbol table, or removes
    /// the table with `None`; see [`Fst::set_input_symbols`].
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the bridge fails.
    pub fn set_output_symbols(&mut self, table: Option<&SymbolTable>) -> Result<()> {
        match table {
            Some(table) => openfst_sys::fst_set_output_symbols(self.pin(), &table.to_data()),
            None => openfst_sys::fst_clear_output_symbols(self.pin()),
        }
        .map_err(|exception| Error::operation(Operation::SetOutputSymbols, &exception))
    }

    /// Adds a state and returns its id.
    ///
    /// # Panics
    ///
    /// When the FST already has `i32::MAX` states, the most OpenFST can
    /// address.
    pub fn add_state(&mut self) -> StateId {
        let raw = openfst_sys::fst_add_state(self.pin())
            .unwrap_or_else(|exception| panic!("{}", exception.what()));
        StateId::from_raw(raw).expect("VectorFst::AddState returns a non-negative id")
    }

    /// Adds `count` states, numbered from the current count upwards.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the state count would exceed `i32::MAX`,
    /// the most OpenFST can address, or the bridge fails.
    pub fn add_states(&mut self, count: usize) -> Result<()> {
        let limit = usize::try_from(i32::MAX).unwrap_or(usize::MAX);
        if count > limit || self.num_states() > limit - count {
            return Err(Error::Operation {
                operation: Operation::AddState,
                message: format!(
                    "adding {count} states to {} would exceed i32::MAX states",
                    self.num_states()
                ),
            });
        }
        openfst_sys::fst_add_states(self.pin(), count)
            .map_err(|exception| Error::operation(Operation::AddState, &exception))
    }

    /// Deletes `states` and every arc into them; the remaining states are
    /// renumbered in order. Deleting the start state leaves the FST
    /// without one. Every id is checked before anything is deleted.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when some state does not exist, and
    /// [`Error::Operation`] when OpenFST leaves the FST in the error state.
    pub fn delete_states(&mut self, states: &[StateId]) -> Result<()> {
        for &state in states {
            check_state(&self.inner, state)?;
        }
        let raw: Vec<i32> = states.iter().map(|state| state.raw()).collect();
        openfst_sys::fst_delete_states(self.pin(), &raw)
            .map_err(|exception| Error::operation(Operation::DeleteStates, &exception))
    }

    /// Deletes every state and arc, keeping the symbol tables.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when OpenFST leaves the FST in the error state.
    pub fn delete_all_states(&mut self) -> Result<()> {
        openfst_sys::fst_delete_all_states(self.pin())
            .map_err(|exception| Error::operation(Operation::DeleteStates, &exception))
    }

    /// Deletes every arc leaving `state`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist, and
    /// [`Error::Operation`] when OpenFST leaves the FST in the error state.
    pub fn delete_arcs(&mut self, state: StateId) -> Result<()> {
        check_state(&self.inner, state)?;
        openfst_sys::fst_delete_arcs(self.pin(), state.raw())
            .map_err(|exception| Error::operation(Operation::DeleteArcs, &exception))
    }

    /// Deletes the last `count` arcs leaving `state`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist, and
    /// [`Error::Operation`] when `state` has fewer than `count` arcs or
    /// OpenFST leaves the FST in the error state.
    pub fn delete_arcs_count(&mut self, state: StateId, count: usize) -> Result<()> {
        check_state(&self.inner, state)?;
        let num_arcs = self.num_arcs(state)?;
        if count > num_arcs {
            return Err(Error::Operation {
                operation: Operation::DeleteArcs,
                message: format!("state {state} has {num_arcs} arcs, fewer than {count}"),
            });
        }
        openfst_sys::fst_delete_arcs_count(self.pin(), state.raw(), count)
            .map_err(|exception| Error::operation(Operation::DeleteArcs, &exception))
    }

    /// Reserves room for `count` states in all, so that adding up to that
    /// many does not reallocate.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when `count` exceeds `i32::MAX` or the bridge
    /// fails.
    pub fn reserve_states(&mut self, count: usize) -> Result<()> {
        if i32::try_from(count).is_err() {
            return Err(Error::Operation {
                operation: Operation::ReserveStates,
                message: format!("state count {count} exceeds i32::MAX"),
            });
        }
        openfst_sys::fst_reserve_states(self.pin(), count)
            .map_err(|exception| Error::operation(Operation::ReserveStates, &exception))
    }

    /// Reserves room for `count` arcs in all leaving `state`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist, and
    /// [`Error::Operation`] when `count` exceeds `i32::MAX` or the bridge
    /// fails.
    pub fn reserve_arcs(&mut self, state: StateId, count: usize) -> Result<()> {
        check_state(&self.inner, state)?;
        if i32::try_from(count).is_err() {
            return Err(Error::Operation {
                operation: Operation::ReserveArcs,
                message: format!("arc count {count} exceeds i32::MAX"),
            });
        }
        openfst_sys::fst_reserve_arcs(self.pin(), state.raw(), count)
            .map_err(|exception| Error::operation(Operation::ReserveArcs, &exception))
    }

    /// Replaces the arc at position `index` (in [`FstView::arcs`] order)
    /// among the arcs leaving `state` with `tr`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` or `tr.nextstate` does not
    /// exist, [`Error::InvalidWeight`] when `tr.weight` is not a semiring
    /// member, and [`Error::Operation`] when `index` is not below the arc
    /// count of `state` or the bridge fails.
    pub fn set_arc(&mut self, state: StateId, index: usize, tr: Tr) -> Result<()> {
        check_state(&self.inner, state)?;
        check_state(&self.inner, tr.nextstate)?;
        if !tr.weight.is_member() {
            return Err(Error::InvalidWeight);
        }
        let num_arcs = self.num_arcs(state)?;
        if index >= num_arcs {
            return Err(Error::Operation {
                operation: Operation::SetArc,
                message: format!(
                    "arc index {index} out of range for state {state} with {num_arcs} arcs"
                ),
            });
        }
        openfst_sys::fst_set_arc(self.pin(), state.raw(), index, tr.to_ffi())
            .map_err(|exception| Error::operation(Operation::SetArc, &exception))
    }

    /// Sets the start state.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist, and
    /// [`Error::Operation`] when the bridge fails.
    pub fn set_start(&mut self, state: StateId) -> Result<()> {
        check_state(&self.inner, state)?;
        openfst_sys::fst_set_start(self.pin(), state.raw())
            .map_err(|exception| Error::operation(Operation::SetStart, &exception))
    }

    /// Sets the final weight of `state` ([`Weight::ZERO`] makes it
    /// non-final).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist,
    /// [`Error::InvalidWeight`] when `weight` is not a semiring member, and
    /// [`Error::Operation`] when the bridge fails.
    pub fn set_final(&mut self, state: StateId, weight: Weight) -> Result<()> {
        check_state(&self.inner, state)?;
        if !weight.is_member() {
            return Err(Error::InvalidWeight);
        }
        openfst_sys::fst_set_final(self.pin(), state.raw(), weight.value())
            .map_err(|exception| Error::operation(Operation::SetFinal, &exception))
    }

    /// Adds a transition leaving `state`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` or `tr.nextstate` does not
    /// exist, [`Error::InvalidWeight`] when `tr.weight` is not a semiring
    /// member, and [`Error::Operation`] when the bridge fails.
    pub fn add_arc(&mut self, state: StateId, tr: Tr) -> Result<()> {
        check_state(&self.inner, state)?;
        check_state(&self.inner, tr.nextstate)?;
        if !tr.weight.is_member() {
            return Err(Error::InvalidWeight);
        }
        openfst_sys::fst_add_arc(self.pin(), state.raw(), tr.to_ffi())
            .map_err(|exception| Error::operation(Operation::AddArc, &exception))
    }

    /// Sorts the arcs of every state by input or output label.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when OpenFST leaves the FST in the error state.
    pub fn arc_sort(&mut self, order: SortOrder) -> Result<()> {
        openfst_sys::fst_arc_sort(self.pin(), order == SortOrder::InputLabel)
            .map_err(|exception| Error::operation(Operation::ArcSort, &exception))
    }

    /// Removes epsilon transitions (arcs with both labels epsilon) and
    /// connects the result; [`Fst::rm_epsilon_with`] takes options.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when OpenFST leaves the FST in the error state.
    pub fn rm_epsilon(&mut self) -> Result<()> {
        openfst_sys::fst_rm_epsilon(self.pin())
            .map_err(|exception| Error::operation(Operation::RmEpsilon, &exception))
    }

    /// Removes every state and arc not on a path whose weight is within
    /// `threshold` of the best path; [`Fst::prune_with`] takes a state
    /// threshold and a delta too.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidWeight`] when `threshold` is not a semiring member,
    /// and [`Error::Operation`] when the shortest distances do not converge
    /// (a negative cycle) or OpenFST leaves the FST in the error state.
    pub fn prune(&mut self, threshold: Weight) -> Result<()> {
        if !threshold.is_member() {
            return Err(Error::InvalidWeight);
        }
        openfst_sys::fst_prune(self.pin(), threshold.value())
            .map_err(|exception| Error::operation(Operation::Prune, &exception))
    }

    /// Turns the transducer into an acceptor over one label side.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when OpenFST leaves the FST in the error state.
    pub fn project(&mut self, side: ProjectType) -> Result<()> {
        openfst_sys::fst_project(self.pin(), side == ProjectType::Output)
            .map_err(|exception| Error::operation(Operation::Project, &exception))
    }

    /// Removes states that are not on any successful path.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when OpenFST leaves the FST in the error state.
    pub fn connect(&mut self) -> Result<()> {
        openfst_sys::fst_connect(self.pin())
            .map_err(|exception| Error::operation(Operation::Connect, &exception))
    }

    /// Arc-sorts by `order` and freezes into an immutable, shareable
    /// [`SortedFst`].
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the sort or the `ConstFst` conversion
    /// fails.
    pub fn into_sorted(mut self, order: SortOrder) -> Result<SortedFst> {
        self.arc_sort(order)?;
        let inner = openfst_sys::fst_to_const(&self.inner)
            .map_err(|exception| Error::operation(Operation::FstToConst, &exception))?;
        Ok(SortedFst::from_handle(inner, order))
    }

    /// The underlying `fst::VectorFst<fst::StdArc>` as a mutable raw
    /// pointer, for C++ code linked against the same OpenFST that needs an
    /// operation this crate does not bind. The pointer is never null for an
    /// [`Fst`] and stays valid for as long as this FST lives.
    ///
    /// # Using the pointer
    ///
    /// Dereferencing it is unsafe: the caller must not delete the object
    /// behind it, must not use it after this FST is dropped, and must not
    /// use it concurrently with any other access to this FST. Mutations
    /// through it are visible to every later method call; leaving the FST
    /// in OpenFST's error state makes the next checked operation report an
    /// [`Error::Operation`].
    #[must_use]
    pub fn as_raw_vector_fst_mut(&mut self) -> *mut c_void {
        openfst_sys::fst_as_vector_mut_ptr(self.pin()).cast::<c_void>()
    }

    /// The bridge's `FstHandle` as a mutable raw pointer, for callers that
    /// drive the `openfst-sys` functions directly. The pointer is never null
    /// and stays valid for as long as this FST lives.
    ///
    /// # Using the pointer
    ///
    /// Dereferencing it is unsafe: the caller must not delete the handle
    /// through it, must not use it after this FST is dropped, and must not
    /// use it concurrently with any other access to this FST.
    #[must_use]
    pub fn as_raw_handle_mut(&mut self) -> *mut openfst_sys::FstHandle {
        // SAFETY: the handle is never moved out of its `UniquePtr`; only its
        // address is taken.
        std::ptr::from_mut(unsafe { self.pin().get_unchecked_mut() })
    }

    /// Takes ownership of a `fst::VectorFst<fst::StdArc>` allocated with
    /// `new` by C++ code linked against the same OpenFST.
    ///
    /// # Safety
    ///
    /// `ptr` must be null or point to a `fst::VectorFst<fst::StdArc>`
    /// allocated with `new` that nothing else owns or uses afterwards: the
    /// object is deleted by this crate when the returned [`Fst`] is dropped,
    /// or at once when this function returns an error.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] for a null pointer or an FST already in OpenFST's
    /// error state; the pointer is deleted either way.
    pub unsafe fn from_raw_vector_fst(ptr: *mut c_void) -> Result<Fst> {
        crate::initialize();
        // SAFETY: the caller upholds the contract in this function's docs,
        // which is the bridge function's contract.
        let vector = ptr.cast::<openfst_sys::StdVectorFst>();
        let handle = unsafe { openfst_sys::fst_from_raw_vector(vector) }
            .map_err(|exception| Error::operation(Operation::RawInterop, &exception))?;
        Ok(Fst::from_handle(handle))
    }
}

impl Default for Fst {
    fn default() -> Fst {
        Fst::new()
    }
}

impl Clone for Fst {
    /// A plain copy; an FST in the error state clones into one, and the
    /// next checked operation reports it.
    ///
    /// # Panics
    ///
    /// When the C++ side cannot allocate the copy.
    fn clone(&self) -> Fst {
        let copy = openfst_sys::fst_copy(&self.inner)
            .unwrap_or_else(|exception| panic!("{}", exception.what()));
        Fst::from_handle(copy)
    }
}

impl fmt::Debug for Fst {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Fst")
            .field("type", &self.type_name().ok())
            .field("num_states", &self.num_states())
            .field("start", &self.start())
            .finish_non_exhaustive()
    }
}

/// An immutable, arc-sorted `ConstFst<StdArc>`: the shape a grammar takes
/// once loaded, shared across threads behind an `Arc`.
///
/// `Send + Sync`: OpenFST documents `ConstFst` as thread-safe
/// (`const-fst.h`); its arcs live in one immutable array, every bridge
/// function takes it by `const&`, and the one thing OpenFST writes on a
/// shared const FST, cached property bits under `Properties(mask, true)`,
/// is an atomic OR (`fst.h`, `impl-to-fst.h`). Composition builds its
/// matchers on a shallow copy that shares the implementation, and keeps all
/// per-call state in the `ComposeFst` it expands inside the call.
pub struct SortedFst {
    inner: UniquePtr<openfst_sys::FstHandle>,
    order: SortOrder,
}

// SAFETY: see the type's documentation; no bridge function takes a mutable
// reference to the handle once it holds a ConstFst.
unsafe impl Send for SortedFst {}
unsafe impl Sync for SortedFst {}

impl sealed::Sealed for SortedFst {
    fn handle(&self) -> &openfst_sys::FstHandle {
        &self.inner
    }
}

impl FstView for SortedFst {}

impl SortedFst {
    pub(crate) fn from_handle(
        inner: UniquePtr<openfst_sys::FstHandle>,
        order: SortOrder,
    ) -> SortedFst {
        crate::initialize();
        SortedFst { inner, order }
    }

    /// Reads a binary `.fst` file straight into an immutable FST sorted by
    /// `order`, with the checks of [`Fst::read_file`]. A file holding a
    /// `const` FST already sorted that way is used as read, with no copy;
    /// anything else is sorted (if needed) and frozen once.
    ///
    /// # Errors
    ///
    /// As [`Fst::read_file`], plus [`Error::Operation`] when the sort or
    /// the `ConstFst` conversion fails.
    pub fn read_file(path: impl AsRef<Path>, order: SortOrder) -> Result<SortedFst> {
        crate::initialize();
        let bytes = path_for(path.as_ref(), Operation::FstRead)?;
        openfst_sys::fst_read_file_sorted(bytes, order == SortOrder::InputLabel)
            .map(|inner| SortedFst::from_handle(inner, order))
            .map_err(|exception| Error::operation(Operation::FstRead, &exception))
    }

    /// [`SortedFst::read_file`] on bytes already in memory.
    ///
    /// # Errors
    ///
    /// As [`SortedFst::read_file`].
    pub fn read_bytes(bytes: &[u8], order: SortOrder) -> Result<SortedFst> {
        crate::initialize();
        openfst_sys::fst_read_bytes_sorted(bytes, order == SortOrder::InputLabel)
            .map(|inner| SortedFst::from_handle(inner, order))
            .map_err(|exception| Error::operation(Operation::FstRead, &exception))
    }

    /// The order the arcs were sorted in.
    #[must_use]
    pub const fn sort_order(&self) -> SortOrder {
        self.order
    }
}

impl fmt::Debug for SortedFst {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SortedFst")
            .field("order", &self.order)
            .field("num_states", &self.num_states())
            .finish_non_exhaustive()
    }
}

/// A piece of linear input: raw bytes (each becomes one label `1..=255`) or
/// one label, typically a structural symbol above 255.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    /// Bytes, one label each.
    Bytes(&'a [u8]),
    /// A single label.
    Label(Label),
}

/// A linear (single-path) acceptor built from bytes and labels, with no
/// string compiler in between: labels above 255 go straight onto arcs.
///
/// Every label is both input and output label of its arc, with weight
/// [`Weight::ONE`]; the final state has weight one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinearFst {
    labels: Vec<Label>,
}

impl LinearFst {
    /// An empty input (one final start state).
    #[must_use]
    pub fn new() -> LinearFst {
        LinearFst::default()
    }

    /// One label per byte.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidLabel`] for a zero byte.
    pub fn from_bytes(bytes: &[u8]) -> Result<LinearFst> {
        let mut linear = LinearFst::new();
        linear.push_bytes(bytes)?;
        Ok(linear)
    }

    /// The given labels, none of which may be epsilon.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidLabel`] for an epsilon label.
    pub fn from_labels(labels: &[Label]) -> Result<LinearFst> {
        let mut linear = LinearFst::new();
        for &label in labels {
            linear.push_label(label)?;
        }
        Ok(linear)
    }

    /// Bytes and structural labels interleaved, in order.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidLabel`] for a zero byte or an epsilon label.
    pub fn from_bytes_and_labels<'a>(
        pieces: impl IntoIterator<Item = Piece<'a>>,
    ) -> Result<LinearFst> {
        let mut linear = LinearFst::new();
        for piece in pieces {
            match piece {
                Piece::Bytes(bytes) => linear.push_bytes(bytes)?,
                Piece::Label(label) => linear.push_label(label)?,
            };
        }
        Ok(linear)
    }

    /// Appends one label per byte. A zero byte is rejected before anything
    /// is appended: label 0 is epsilon and would consume nothing.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidLabel`] for a zero byte.
    pub fn push_bytes(&mut self, bytes: &[u8]) -> Result<&mut LinearFst> {
        if bytes.contains(&0) {
            return Err(Error::InvalidLabel { label: 0 });
        }
        self.labels.extend(bytes.iter().copied().map(Label::from));
        Ok(self)
    }

    /// Appends one label, which must not be epsilon.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidLabel`] for an epsilon label.
    pub fn push_label(&mut self, label: Label) -> Result<&mut LinearFst> {
        if label.is_epsilon() {
            return Err(Error::InvalidLabel { label: 0 });
        }
        self.labels.push(label);
        Ok(self)
    }

    /// The labels in order.
    #[must_use]
    pub fn labels(&self) -> &[Label] {
        &self.labels
    }

    /// Builds the acceptor: `labels.len() + 1` states in a chain.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when there are too many labels for 32-bit
    /// state ids or the bridge fails.
    pub fn to_fst(&self) -> Result<Fst> {
        if i32::try_from(self.labels.len()).map_or(true, |count| count == i32::MAX) {
            return Err(Error::Operation {
                operation: Operation::FstLinear,
                message: "too many labels for 32-bit state ids".to_owned(),
            });
        }
        let raw: Vec<i32> = self.labels.iter().map(|label| label.raw()).collect();
        crate::initialize();
        openfst_sys::fst_linear(&raw)
            .map(Fst::from_handle)
            .map_err(|exception| Error::operation(Operation::FstLinear, &exception))
    }
}
