//! Owned FSTs: the mutable [`Fst`] (`VectorFst`) and the immutable,
//! arc-sorted, shareable [`SortedFst`] (`ConstFst`).

use std::ffi::c_void;
use std::pin::Pin;

use cxx::UniquePtr;

use crate::error::{Error, Result};
use crate::symbol_table::SymbolTable;
use crate::{Arc, Label, StateId, Weight, EPSILON, NO_STATE_ID};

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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Properties(u64);

impl Properties {
    const ERROR: u64 = 0x0000000000000004;
    const ACCEPTOR: u64 = 0x0000000000010000;
    const NO_EPSILONS: u64 = 0x0000000000800000;
    const INPUT_LABEL_SORTED: u64 = 0x0000000010000000;
    const OUTPUT_LABEL_SORTED: u64 = 0x0000000040000000;
    const ACYCLIC: u64 = 0x0000000800000000;
    const QUERIED: u64 = Self::ERROR
        | Self::ACCEPTOR
        | Self::NO_EPSILONS
        | Self::INPUT_LABEL_SORTED
        | Self::OUTPUT_LABEL_SORTED
        | Self::ACYCLIC;

    /// The raw OpenFST property bits (`fst/properties.h`).
    pub fn bits(self) -> u64 {
        self.0
    }

    /// An operation failed on this FST (OpenFST's `kError`).
    pub fn has_error(self) -> bool {
        self.0 & Self::ERROR != 0
    }

    /// Input and output labels are equal on every arc.
    pub fn is_acceptor(self) -> bool {
        self.0 & Self::ACCEPTOR != 0
    }

    /// No arc has both labels epsilon.
    pub fn has_no_epsilons(self) -> bool {
        self.0 & Self::NO_EPSILONS != 0
    }

    /// Arcs of every state are sorted by input label.
    pub fn is_input_label_sorted(self) -> bool {
        self.0 & Self::INPUT_LABEL_SORTED != 0
    }

    /// Arcs of every state are sorted by output label.
    pub fn is_output_label_sorted(self) -> bool {
        self.0 & Self::OUTPUT_LABEL_SORTED != 0
    }

    /// The FST has no cycles.
    pub fn is_acyclic(self) -> bool {
        self.0 & Self::ACYCLIC != 0
    }
}

pub(crate) mod sealed {
    pub trait Sealed {
        fn handle(&self) -> &openfst_sys::FstHandle;
    }
}

/// Read-only access shared by [`Fst`] and [`SortedFst`].
///
/// Arc access goes through the bridge one arc at a time (a few nanoseconds
/// per call); paths come back as owned [`Path`](crate::Path)s.
pub trait FstView: sealed::Sealed {
    /// The start state, or [`NO_STATE_ID`] for an empty FST.
    fn start(&self) -> StateId {
        openfst_sys::fst_start(self.handle())
    }

    /// Number of states.
    fn num_states(&self) -> usize {
        // OpenFST counts are non-negative; a negative one would be a bridge
        // bug and reads as zero rather than wrapping.
        usize::try_from(openfst_sys::fst_num_states(self.handle())).unwrap_or(0)
    }

    /// The final weight of `state` ([`Weight::ZERO`] when not final).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist.
    fn final_weight(&self, state: StateId) -> Result<Weight> {
        openfst_sys::fst_final_weight(self.handle(), state)
            .map(Weight::new)
            .map_err(|_| Error::InvalidState { state })
    }

    /// Number of arcs leaving `state`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist.
    fn num_arcs(&self, state: StateId) -> Result<usize> {
        openfst_sys::fst_num_arcs(self.handle(), state)
            .map(|count| usize::try_from(count).unwrap_or(0))
            .map_err(|_| Error::InvalidState { state })
    }

    /// The arcs leaving `state`, in stored order.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist.
    fn arcs(&self, state: StateId) -> Result<Arcs<'_>> {
        let count = self.num_arcs(state)?;
        Ok(Arcs {
            handle: self.handle(),
            state,
            index: 0,
            count: i32::try_from(count).unwrap_or(i32::MAX),
        })
    }

    /// Total number of arcs.
    fn num_arcs_total(&self) -> usize {
        (0..StateId::try_from(self.num_states()).unwrap_or(StateId::MAX))
            .map(|state| self.num_arcs(state).unwrap_or(0))
            .sum()
    }

    /// Property bits, computing the ones this crate exposes if they are not
    /// already known (a traversal on first call).
    fn properties(&self) -> Properties {
        Properties(openfst_sys::fst_properties(
            self.handle(),
            Properties::QUERIED,
            true,
        ))
    }

    /// OpenFST's type name (`"vector"`, `"const"`).
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the bridge cannot read the type.
    fn type_name(&self) -> Result<String> {
        openfst_sys::fst_type_name(self.handle())
            .map_err(|exception| Error::operation("FST type", exception))
    }

    /// The input symbol table, if the FST carries one.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidUtf8`] for a name that is not valid UTF-8.
    fn input_symbols(&self) -> Result<Option<SymbolTable>> {
        if !openfst_sys::fst_has_input_symbols(self.handle()) {
            return Ok(None);
        }
        let symbols = openfst_sys::fst_input_symbols(self.handle())
            .map_err(|exception| Error::operation("input symbols", exception))?;
        SymbolTable::from_symbols(symbols).map(Some)
    }

    /// The output symbol table, if the FST carries one.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidUtf8`] for a name that is not valid UTF-8.
    fn output_symbols(&self) -> Result<Option<SymbolTable>> {
        if !openfst_sys::fst_has_output_symbols(self.handle()) {
            return Ok(None);
        }
        let symbols = openfst_sys::fst_output_symbols(self.handle())
            .map_err(|exception| Error::operation("output symbols", exception))?;
        SymbolTable::from_symbols(symbols).map(Some)
    }

    /// An owned, mutable copy.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the source is in OpenFST's error state,
    /// since the copy would carry it.
    fn to_fst(&self) -> Result<Fst> {
        let copy = Fst::from_handle(openfst_sys::fst_copy(self.handle()));
        // Read only the tracked error bit; `properties()` would compute the
        // uncomputed ones with a traversal on every copy.
        let error_bit =
            openfst_sys::fst_properties(sealed::Sealed::handle(&copy), Properties::ERROR, false);
        if error_bit & Properties::ERROR != 0 {
            return Err(Error::Operation {
                operation: "FST copy",
                message: "the source FST is in the error state".to_owned(),
            });
        }
        Ok(copy)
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
    fn as_raw_handle(&self) -> *const openfst_sys::FstHandle {
        std::ptr::from_ref(self.handle())
    }
}

/// Iterator over the arcs of one state.
pub struct Arcs<'a> {
    handle: &'a openfst_sys::FstHandle,
    state: StateId,
    index: i32,
    count: i32,
}

impl Iterator for Arcs<'_> {
    type Item = Arc;

    fn next(&mut self) -> Option<Arc> {
        if self.index >= self.count {
            return None;
        }
        let arc = openfst_sys::fst_arc(self.handle, self.state, self.index)
            .expect("arc index below the count read from the same FST");
        self.index += 1;
        Some(Arc::from_ffi(&arc))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = usize::try_from(self.count - self.index).unwrap_or(0);
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for Arcs<'_> {}

/// An owned, mutable `VectorFst<StdArc>`.
///
/// `Send` but not `Sync`: OpenFST's mutable FSTs are only
/// "thread-compatible", so one thread at a time may touch one. Convert to a
/// [`SortedFst`] to share a grammar across threads.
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
    pub fn new() -> Fst {
        Fst::from_handle(openfst_sys::fst_new())
    }

    /// Adds a state and returns its id.
    pub fn add_state(&mut self) -> StateId {
        openfst_sys::fst_add_state(self.pin()).expect("VectorFst::AddState cannot fail")
    }

    /// Sets the start state.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist.
    pub fn set_start(&mut self, state: StateId) -> Result<()> {
        openfst_sys::fst_set_start(self.pin(), state).map_err(|_| Error::InvalidState { state })
    }

    /// Sets the final weight of `state` ([`Weight::ZERO`] makes it
    /// non-final).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` does not exist.
    pub fn set_final(&mut self, state: StateId, weight: Weight) -> Result<()> {
        openfst_sys::fst_set_final(self.pin(), state, weight.value())
            .map_err(|_| Error::InvalidState { state })
    }

    /// Adds an arc leaving `state`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidState`] when `state` or the arc's `nextstate` does
    /// not exist.
    pub fn add_arc(&mut self, state: StateId, arc: Arc) -> Result<()> {
        // Both states are validated here so the error names the right one;
        // the bridge repeats the check but its message is not parsed.
        let states = StateId::try_from(self.num_states()).unwrap_or(StateId::MAX);
        for candidate in [state, arc.nextstate] {
            if !(0..states).contains(&candidate) {
                return Err(Error::InvalidState { state: candidate });
            }
        }
        openfst_sys::fst_add_arc(self.pin(), state, arc.to_ffi())
            .map_err(|exception| Error::operation("add arc", exception))
    }

    /// Sorts the arcs of every state by input or output label.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when OpenFST leaves the FST in the error state.
    pub fn arc_sort(&mut self, order: SortOrder) -> Result<()> {
        openfst_sys::fst_arc_sort(self.pin(), order == SortOrder::InputLabel)
            .map_err(|exception| Error::operation("arc sort", exception))
    }

    /// Removes epsilon transitions (arcs with both labels epsilon).
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when OpenFST leaves the FST in the error state.
    pub fn rm_epsilon(&mut self) -> Result<()> {
        openfst_sys::fst_rm_epsilon(self.pin())
            .map_err(|exception| Error::operation("epsilon removal", exception))
    }

    /// Removes every state and arc not on a path whose weight is within
    /// `threshold` of the best path.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when OpenFST leaves the FST in the error state.
    pub fn prune(&mut self, threshold: Weight) -> Result<()> {
        openfst_sys::fst_prune(self.pin(), threshold.value())
            .map_err(|exception| Error::operation("prune", exception))
    }

    /// Turns the transducer into an acceptor over one label side.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when OpenFST leaves the FST in the error state.
    pub fn project(&mut self, side: ProjectType) -> Result<()> {
        openfst_sys::fst_project(self.pin(), side == ProjectType::Output)
            .map_err(|exception| Error::operation("project", exception))
    }

    /// Removes states that are not on any successful path.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when OpenFST leaves the FST in the error state.
    pub fn connect(&mut self) -> Result<()> {
        openfst_sys::fst_connect(self.pin())
            .map_err(|exception| Error::operation("connect", exception))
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
            .map_err(|exception| Error::operation("ConstFst conversion", exception))?;
        Ok(SortedFst { inner, order })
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
            .map_err(|exception| Error::operation("from_raw_vector_fst", exception))?;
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
    fn clone(&self) -> Fst {
        Fst::from_handle(openfst_sys::fst_copy(&self.inner))
    }
}

impl std::fmt::Debug for Fst {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Fst")
            .field("type", &self.type_name().ok())
            .field("num_states", &self.num_states())
            .field("start", &self.start())
            .finish()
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
    /// The order the arcs were sorted in.
    pub fn sort_order(&self) -> SortOrder {
        self.order
    }
}

impl std::fmt::Debug for SortedFst {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SortedFst")
            .field("order", &self.order)
            .field("num_states", &self.num_states())
            .finish()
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

    /// The given labels, each of which must be positive.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidLabel`] for a label that is not positive.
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
    /// [`Error::InvalidLabel`] for a zero byte or a label that is not
    /// positive.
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
            return Err(Error::invalid_label(EPSILON));
        }
        self.labels.extend(bytes.iter().copied().map(Label::from));
        Ok(self)
    }

    /// Appends one label, which must be positive.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidLabel`] for a label that is not positive.
    pub fn push_label(&mut self, label: Label) -> Result<&mut LinearFst> {
        if label <= EPSILON {
            return Err(Error::invalid_label(label));
        }
        self.labels.push(label);
        Ok(self)
    }

    /// The labels in order.
    pub fn labels(&self) -> &[Label] {
        &self.labels
    }

    /// Builds the acceptor: `labels.len() + 1` states in a chain.
    pub fn to_fst(&self) -> Fst {
        Fst::from_handle(openfst_sys::fst_linear(&self.labels))
    }
}

impl Arc {
    pub(crate) fn from_ffi(arc: &openfst_sys::Arc) -> Arc {
        Arc {
            ilabel: arc.ilabel,
            olabel: arc.olabel,
            weight: Weight::new(arc.weight),
            nextstate: arc.nextstate,
        }
    }

    pub(crate) fn to_ffi(self) -> openfst_sys::Arc {
        openfst_sys::Arc {
            ilabel: self.ilabel,
            olabel: self.olabel,
            weight: self.weight.value(),
            nextstate: self.nextstate,
        }
    }

    /// An arc with the given labels and weight.
    pub fn new(ilabel: Label, olabel: Label, weight: Weight, nextstate: StateId) -> Arc {
        Arc {
            ilabel,
            olabel,
            weight,
            nextstate,
        }
    }

    /// True when the arc consumes no input (`ilabel == 0`).
    pub fn is_input_epsilon(self) -> bool {
        self.ilabel == EPSILON
    }

    /// True when the arc emits nothing (`olabel == 0`).
    pub fn is_output_epsilon(self) -> bool {
        self.olabel == EPSILON
    }

    /// True when the arc leads nowhere (`nextstate == NO_STATE_ID`).
    pub fn is_dangling(self) -> bool {
        self.nextstate == NO_STATE_ID
    }
}
