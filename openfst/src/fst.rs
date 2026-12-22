//! Owned FSTs: the mutable [`Fst`] (`VectorFst`) and the immutable,
//! arc-sorted, shareable [`SortedFst`] (`ConstFst`).

use std::ffi::c_void;
use std::fmt;
use std::pin::Pin;

use cxx::UniquePtr;

use crate::error::{Error, Operation, Result};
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

/// A snapshot of OpenFST's property bits for an FST.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Properties(u64);

impl Properties {
    const ERROR: u64 = 0x0000_0000_0000_0004;
    const ACCEPTOR: u64 = 0x0000_0000_0001_0000;
    const NO_EPSILONS: u64 = 0x0000_0000_0080_0000;
    const INPUT_LABEL_SORTED: u64 = 0x0000_0000_1000_0000;
    const OUTPUT_LABEL_SORTED: u64 = 0x0000_0000_4000_0000;
    const ACYCLIC: u64 = 0x0000_0008_0000_0000;
    const QUERIED: u64 = Self::ERROR
        | Self::ACCEPTOR
        | Self::NO_EPSILONS
        | Self::INPUT_LABEL_SORTED
        | Self::OUTPUT_LABEL_SORTED
        | Self::ACYCLIC;

    const NAMES: [(u64, &'static str); 6] = [
        (Self::ERROR, "ERROR"),
        (Self::ACCEPTOR, "ACCEPTOR"),
        (Self::NO_EPSILONS, "NO_EPSILONS"),
        (Self::INPUT_LABEL_SORTED, "INPUT_LABEL_SORTED"),
        (Self::OUTPUT_LABEL_SORTED, "OUTPUT_LABEL_SORTED"),
        (Self::ACYCLIC, "ACYCLIC"),
    ];

    /// The raw OpenFST property bits (`fst/properties.h`).
    #[must_use]
    pub const fn bits(self) -> u64 {
        self.0
    }

    /// An operation failed on this FST (OpenFST's `kError`).
    #[must_use]
    pub const fn has_error(self) -> bool {
        self.0 & Self::ERROR != 0
    }

    /// Input and output labels are equal on every arc.
    #[must_use]
    pub const fn is_acceptor(self) -> bool {
        self.0 & Self::ACCEPTOR != 0
    }

    /// No arc has both labels epsilon.
    #[must_use]
    pub const fn has_no_epsilons(self) -> bool {
        self.0 & Self::NO_EPSILONS != 0
    }

    /// Arcs of every state are sorted by input label.
    #[must_use]
    pub const fn is_input_label_sorted(self) -> bool {
        self.0 & Self::INPUT_LABEL_SORTED != 0
    }

    /// Arcs of every state are sorted by output label.
    #[must_use]
    pub const fn is_output_label_sorted(self) -> bool {
        self.0 & Self::OUTPUT_LABEL_SORTED != 0
    }

    /// The FST has no cycles.
    #[must_use]
    pub const fn is_acyclic(self) -> bool {
        self.0 & Self::ACYCLIC != 0
    }
}

impl fmt::Debug for Properties {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Properties(")?;
        let mut first = true;
        for (bit, name) in Self::NAMES {
            if self.0 & bit != 0 {
                if !first {
                    formatter.write_str(" | ")?;
                }
                formatter.write_str(name)?;
                first = false;
            }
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

    /// Property bits, computing the ones this crate exposes if they are not
    /// already known (a traversal on first call).
    #[must_use]
    fn properties(&self) -> Properties {
        openfst_sys::fst_properties(self.handle(), Properties::QUERIED, true)
            .map_or(Properties(Properties::ERROR), Properties)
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

    /// The input symbol table, if the FST carries one.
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
        let symbols = openfst_sys::fst_input_symbols(self.handle())
            .map_err(|exception| Error::operation(Operation::InputSymbols, &exception))?;
        SymbolTable::from_symbols(symbols).map(Some)
    }

    /// The output symbol table, if the FST carries one.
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
        let symbols = openfst_sys::fst_output_symbols(self.handle())
            .map_err(|exception| Error::operation(Operation::OutputSymbols, &exception))?;
        SymbolTable::from_symbols(symbols).map(Some)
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
        let error_bit = openfst_sys::fst_properties(&copy, Properties::ERROR, false)
            .map_err(|exception| Error::operation(Operation::FstCopy, &exception))?;
        if error_bit & Properties::ERROR != 0 {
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

    fn pin(&mut self) -> Pin<&mut openfst_sys::FstHandle> {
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

    /// Removes epsilon transitions (arcs with both labels epsilon).
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when OpenFST leaves the FST in the error state.
    pub fn rm_epsilon(&mut self) -> Result<()> {
        openfst_sys::fst_rm_epsilon(self.pin())
            .map_err(|exception| Error::operation(Operation::RmEpsilon, &exception))
    }

    /// Removes every state and arc not on a path whose weight is within
    /// `threshold` of the best path.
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
