//! Safe owners of the raw OpenFST C++ objects `cpp/raw_bench.cc` creates.
//!
//! Each handle frees its object on drop through the paired `*_free`
//! function, and every operation that can leave OpenFST's `kError` property
//! set (or return null) is reported as an [`Error`](crate::Error), so a
//! benchmark never times a failure.

use std::marker::{PhantomData, PhantomPinned};
use std::ptr::NonNull;

use crate::{FinalState, Result, Transition};

/// An opaque C++ object: never constructed, only pointed to.
#[repr(C)]
struct VectorOpaque {
    _data: [u8; 0],
    _marker: PhantomData<(*mut u8, PhantomPinned)>,
}

/// An opaque C++ object: never constructed, only pointed to.
#[repr(C)]
struct ConstOpaque {
    _data: [u8; 0],
    _marker: PhantomData<(*mut u8, PhantomPinned)>,
}

/// Mirrors `openfst_bench_bytes`.
#[repr(C)]
struct Bytes {
    data: *mut u8,
    len: usize,
}

extern "C" {
    fn openfst_bench_build(
        transitions: *const Transition,
        num_transitions: usize,
        num_states: u32,
        start: u32,
        finals: *const FinalState,
        num_finals: usize,
    ) -> *mut VectorOpaque;
    fn openfst_bench_linear(labels: *const u32, num_labels: usize) -> *mut VectorOpaque;
    fn openfst_bench_vector_copy(fst: *const VectorOpaque) -> *mut VectorOpaque;
    fn openfst_bench_vector_free(fst: *mut VectorOpaque);
    fn openfst_bench_const_free(fst: *mut ConstOpaque);
    fn openfst_bench_read_bytes(data: *const u8, len: usize) -> *mut VectorOpaque;
    fn openfst_bench_write_bytes(fst: *const VectorOpaque) -> Bytes;
    fn openfst_bench_bytes_free(bytes: Bytes);
    fn openfst_bench_num_states(fst: *const VectorOpaque) -> i32;
    fn openfst_bench_num_arcs(fst: *const VectorOpaque) -> u64;
    fn openfst_bench_has_error(fst: *const VectorOpaque) -> i32;
    fn openfst_bench_arc_sort_ilabel(fst: *mut VectorOpaque);
    fn openfst_bench_to_const(fst: *const VectorOpaque) -> *mut ConstOpaque;
    fn openfst_bench_compose(
        left: *const VectorOpaque,
        right: *const ConstOpaque,
    ) -> *mut VectorOpaque;
    fn openfst_bench_rm_epsilon(fst: *mut VectorOpaque);
    fn openfst_bench_determinize(fst: *const VectorOpaque) -> *mut VectorOpaque;
    fn openfst_bench_minimize(fst: *mut VectorOpaque);
    fn openfst_bench_shortest_path(fst: *const VectorOpaque, nshortest: i32) -> *mut VectorOpaque;
}

/// An owned `fst::VectorFst<fst::StdArc>` built by the raw C++ helpers.
#[derive(Debug)]
pub struct RawVectorFst {
    ptr: NonNull<VectorOpaque>,
}

/// An owned `fst::ConstFst<fst::StdArc>`: the frozen, arc-sorted right-hand
/// side of composition.
#[derive(Debug)]
pub struct RawConstFst {
    ptr: NonNull<ConstOpaque>,
}

impl RawVectorFst {
    /// Adopts a result pointer, refusing null and an FST in the error state.
    fn adopt(ptr: *mut VectorOpaque, operation: &str) -> Result<RawVectorFst> {
        let ptr = NonNull::new(ptr)
            .ok_or_else(|| format!("raw OpenFST {operation}: OpenFST refused the input"))?;
        let fst = RawVectorFst { ptr };
        if fst.has_error() {
            return Err(format!("raw OpenFST {operation}: result is in the error state").into());
        }
        Ok(fst)
    }

    /// Builds a `VectorFst` from the transitions and arc-sorts it by input
    /// label.
    ///
    /// # Errors
    ///
    /// When OpenFST leaves the result in the error state.
    pub fn build_and_sort(
        transitions: &[Transition],
        num_states: u32,
        start: u32,
        finals: &[FinalState],
    ) -> Result<RawVectorFst> {
        // SAFETY: the slices outlive the call and their lengths are passed
        // alongside; `Transition` and `FinalState` are `#[repr(C)]` mirrors
        // of the C++ structs.
        let ptr = unsafe {
            openfst_bench_build(
                transitions.as_ptr(),
                transitions.len(),
                num_states,
                start,
                finals.as_ptr(),
                finals.len(),
            )
        };
        RawVectorFst::adopt(ptr, "build")
    }

    /// A linear acceptor over `labels`.
    ///
    /// # Errors
    ///
    /// When OpenFST leaves the result in the error state (a zero label).
    pub fn linear(labels: &[u32]) -> Result<RawVectorFst> {
        // SAFETY: the slice outlives the call and its length is passed.
        let ptr = unsafe { openfst_bench_linear(labels.as_ptr(), labels.len()) };
        RawVectorFst::adopt(ptr, "linear")
    }

    /// `VectorFst::Read` over bytes in memory.
    ///
    /// # Errors
    ///
    /// When OpenFST cannot read the bytes.
    pub fn read_bytes(bytes: &[u8]) -> Result<RawVectorFst> {
        // SAFETY: the slice outlives the call; the C++ side only reads it.
        let ptr = unsafe { openfst_bench_read_bytes(bytes.as_ptr(), bytes.len()) };
        RawVectorFst::adopt(ptr, "read")
    }

    /// `VectorFst::Write` into memory.
    ///
    /// # Errors
    ///
    /// When OpenFST cannot write the FST.
    pub fn write_bytes(&self) -> Result<Vec<u8>> {
        // SAFETY: `ptr` is a live handle; the returned buffer is ours to
        // copy and free exactly once.
        let bytes = unsafe { openfst_bench_write_bytes(self.ptr.as_ptr()) };
        if bytes.data.is_null() {
            return Err("raw OpenFST write: OpenFST refused to write the FST".into());
        }
        // SAFETY: `data` points at `len` initialized bytes until freed below.
        let out = unsafe { std::slice::from_raw_parts(bytes.data, bytes.len) }.to_vec();
        // SAFETY: freed once, after the last use of `data`.
        unsafe { openfst_bench_bytes_free(bytes) };
        Ok(out)
    }

    /// The state count.
    #[must_use]
    pub fn num_states(&self) -> usize {
        // SAFETY: `ptr` is a live handle.
        let count = unsafe { openfst_bench_num_states(self.ptr.as_ptr()) };
        usize::try_from(count).unwrap_or(0)
    }

    /// The arc count over every state.
    #[must_use]
    pub fn num_arcs(&self) -> usize {
        // SAFETY: `ptr` is a live handle.
        let count = unsafe { openfst_bench_num_arcs(self.ptr.as_ptr()) };
        usize::try_from(count).unwrap_or(usize::MAX)
    }

    /// Whether OpenFST's `kError` property is set.
    #[must_use]
    pub fn has_error(&self) -> bool {
        // SAFETY: `ptr` is a live handle.
        unsafe { openfst_bench_has_error(self.ptr.as_ptr()) != 0 }
    }

    /// `ArcSort` by input label, in place.
    pub fn arc_sort_ilabel(&mut self) {
        // SAFETY: `ptr` is a live, uniquely borrowed handle.
        unsafe { openfst_bench_arc_sort_ilabel(self.ptr.as_ptr()) };
    }

    /// A `ConstFst` copy.
    ///
    /// # Errors
    ///
    /// When the conversion leaves the result in the error state.
    pub fn to_const(&self) -> Result<RawConstFst> {
        // SAFETY: `ptr` is a live handle.
        let ptr = unsafe { openfst_bench_to_const(self.ptr.as_ptr()) };
        let ptr = NonNull::new(ptr).ok_or("raw OpenFST ConstFst conversion failed")?;
        Ok(RawConstFst { ptr })
    }

    /// `Compose(self, right)` into a fresh `VectorFst`.
    ///
    /// # Errors
    ///
    /// When composition leaves the result in the error state.
    pub fn compose(&self, right: &RawConstFst) -> Result<RawVectorFst> {
        // SAFETY: both handles are live.
        let ptr = unsafe { openfst_bench_compose(self.ptr.as_ptr(), right.ptr.as_ptr()) };
        RawVectorFst::adopt(ptr, "compose")
    }

    /// `RmEpsilon`, in place.
    ///
    /// # Errors
    ///
    /// When OpenFST leaves the FST in the error state.
    pub fn rm_epsilon(&mut self) -> Result<()> {
        // SAFETY: `ptr` is a live, uniquely borrowed handle.
        unsafe { openfst_bench_rm_epsilon(self.ptr.as_ptr()) };
        if self.has_error() {
            return Err("raw OpenFST RmEpsilon: result is in the error state".into());
        }
        Ok(())
    }

    /// `Determinize` into a fresh `VectorFst`.
    ///
    /// # Errors
    ///
    /// When determinization leaves the result in the error state.
    pub fn determinize(&self) -> Result<RawVectorFst> {
        // SAFETY: `ptr` is a live handle.
        let ptr = unsafe { openfst_bench_determinize(self.ptr.as_ptr()) };
        RawVectorFst::adopt(ptr, "determinize")
    }

    /// `Minimize`, in place.
    ///
    /// # Errors
    ///
    /// When OpenFST leaves the FST in the error state.
    pub fn minimize(&mut self) -> Result<()> {
        // SAFETY: `ptr` is a live, uniquely borrowed handle.
        unsafe { openfst_bench_minimize(self.ptr.as_ptr()) };
        if self.has_error() {
            return Err("raw OpenFST Minimize: result is in the error state".into());
        }
        Ok(())
    }

    /// `ShortestPath(self, n)` into a fresh `VectorFst`.
    ///
    /// # Errors
    ///
    /// When `n` exceeds `i32::MAX` or the search leaves the result in the
    /// error state.
    pub fn shortest_path(&self, nshortest: usize) -> Result<RawVectorFst> {
        let nshortest = i32::try_from(nshortest)?;
        // SAFETY: `ptr` is a live handle.
        let ptr = unsafe { openfst_bench_shortest_path(self.ptr.as_ptr(), nshortest) };
        RawVectorFst::adopt(ptr, "shortest path")
    }
}

impl Clone for RawVectorFst {
    /// A deep copy (`Copy(true)`).
    fn clone(&self) -> RawVectorFst {
        // SAFETY: `ptr` is a live handle; the copy is a fresh allocation.
        let ptr = unsafe { openfst_bench_vector_copy(self.ptr.as_ptr()) };
        let ptr = NonNull::new(ptr).expect("raw OpenFST copy never returns null");
        RawVectorFst { ptr }
    }
}

impl Drop for RawVectorFst {
    fn drop(&mut self) {
        // SAFETY: `ptr` was returned by a `*_new`-style helper and is freed
        // exactly once, here.
        unsafe { openfst_bench_vector_free(self.ptr.as_ptr()) };
    }
}

impl Drop for RawConstFst {
    fn drop(&mut self) {
        // SAFETY: `ptr` was returned by `openfst_bench_to_const` and is
        // freed exactly once, here.
        unsafe { openfst_bench_const_free(self.ptr.as_ptr()) };
    }
}
