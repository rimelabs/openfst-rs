//! The cxx bridge. Every function is a thin shim over OpenFST declared in
//! `bridge/bridge.h`, which documents each one's contract.

// The cxx::bridge macro expansion triggers clippy::missing_safety_doc on unsafe extern C++ items.
#[allow(clippy::missing_safety_doc)]
#[cxx::bridge(namespace = "openfst_rs")]
pub mod bridge {
    /// One transition, as OpenFST stores it (`fst::StdArc`).
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Arc {
        ilabel: i32,
        olabel: i32,
        weight: f32,
        nextstate: i32,
    }

    /// One symbol-table entry. Labels are `int64` in OpenFST; names are
    /// arbitrary bytes there, validated as UTF-8 on the Rust side.
    #[derive(Clone, Debug, PartialEq)]
    struct Symbol {
        label: i64,
        name: Vec<u8>,
    }

    /// A byte string (a FAR key), validated as UTF-8 on the Rust side.
    #[derive(Clone, Debug, PartialEq)]
    struct Bytes {
        data: Vec<u8>,
    }

    /// Paths packed into flat arrays: path `p` is
    /// `arcs[path_offsets[p]..path_offsets[p + 1]]` with final weight
    /// `final_weights[p]`. `path_offsets` has one more entry than there are
    /// paths.
    #[derive(Clone, Debug, Default)]
    struct PathSet {
        arcs: Vec<Arc>,
        path_offsets: Vec<i64>,
        final_weights: Vec<f32>,
    }

    /// Paths of an n-best search, or none and the state cap it exceeded.
    #[derive(Clone, Debug, Default)]
    struct NBestOutcome {
        paths: PathSet,
        state_cap_exceeded: bool,
        determinized_states: i32,
    }

    unsafe extern "C++" {
        include!("bridge/bridge.h");

        /// An open FAR (`fst::FarReader<StdArc>` behind a mutex, or an
        /// in-memory `sttable`).
        type FarReader;
        /// An owned `VectorFst<StdArc>` or `ConstFst<StdArc>`.
        type FstHandle;
        /// A lattice's n-best search: the lattice pruned, without epsilons,
        /// encoded and determinized, kept for further searches.
        type NBestSearch;
        /// `fst::ExpandedFst<fst::StdArc>`, only ever handled by pointer.
        type StdExpandedFst;
        /// `fst::VectorFst<fst::StdArc>`, only ever handled by pointer.
        type StdVectorFst;

        fn initialize();

        fn far_open(path: &[u8]) -> Result<UniquePtr<FarReader>>;
        /// An in-memory sttable; the bytes are copied into the holder.
        fn far_open_bytes(bytes: &[u8]) -> Result<UniquePtr<FarReader>>;
        fn far_type_name(reader: &FarReader) -> Result<String>;
        fn far_arc_type(reader: &FarReader) -> Result<String>;
        fn far_entry_names(reader: &FarReader) -> Result<Vec<Bytes>>;
        fn far_contains(reader: &FarReader, key: &str) -> bool;
        /// Null when the entry does not exist; an error when it cannot be read.
        fn far_get(reader: &FarReader, key: &str) -> Result<UniquePtr<FstHandle>>;

        fn fst_new() -> UniquePtr<FstHandle>;
        fn fst_linear(labels: &[i32]) -> UniquePtr<FstHandle>;
        fn fst_copy(fst: &FstHandle) -> UniquePtr<FstHandle>;
        fn fst_to_const(fst: &FstHandle) -> Result<UniquePtr<FstHandle>>;
        fn fst_type_name(fst: &FstHandle) -> Result<String>;
        fn fst_start(fst: &FstHandle) -> i32;
        fn fst_num_states(fst: &FstHandle) -> i32;
        fn fst_final_weight(fst: &FstHandle, state: i32) -> Result<f32>;
        fn fst_num_arcs(fst: &FstHandle, state: i32) -> Result<i32>;
        fn fst_arc(fst: &FstHandle, state: i32, index: i32) -> Result<Arc>;
        fn fst_properties(fst: &FstHandle, mask: u64, test: bool) -> u64;
        fn fst_has_input_symbols(fst: &FstHandle) -> bool;
        fn fst_has_output_symbols(fst: &FstHandle) -> bool;
        fn fst_input_symbols(fst: &FstHandle) -> Result<Vec<Symbol>>;
        fn fst_output_symbols(fst: &FstHandle) -> Result<Vec<Symbol>>;

        fn fst_add_state(fst: Pin<&mut FstHandle>) -> Result<i32>;
        fn fst_set_start(fst: Pin<&mut FstHandle>, state: i32) -> Result<()>;
        fn fst_set_final(fst: Pin<&mut FstHandle>, state: i32, weight: f32) -> Result<()>;
        fn fst_add_arc(fst: Pin<&mut FstHandle>, state: i32, arc: Arc) -> Result<()>;
        fn fst_arc_sort(fst: Pin<&mut FstHandle>, by_input: bool) -> Result<()>;
        fn fst_rm_epsilon(fst: Pin<&mut FstHandle>) -> Result<()>;
        fn fst_prune(fst: Pin<&mut FstHandle>, threshold: f32) -> Result<()>;
        fn fst_project(fst: Pin<&mut FstHandle>, output: bool) -> Result<()>;
        fn fst_connect(fst: Pin<&mut FstHandle>) -> Result<()>;

        fn compose(left: &FstHandle, right: &FstHandle) -> Result<UniquePtr<FstHandle>>;
        fn shortest_path(fst: &FstHandle, n: i32, unique: bool) -> Result<UniquePtr<FstHandle>>;
        fn enumerate_paths(fst: &FstHandle, limit: i32) -> Result<PathSet>;
        fn n_best_search(
            lattice: &FstHandle,
            prune_threshold: f32,
            state_cap: i32,
            delta: f32,
        ) -> Result<UniquePtr<NBestSearch>>;
        fn n_best_paths(search: &NBestSearch, n: i32) -> Result<NBestOutcome>;
        fn n_best_one_best(search: &NBestSearch) -> Result<PathSet>;

        /// The handle's FST as an `ExpandedFst` pointer, valid while the
        /// handle lives and is not mutated.
        fn fst_as_expanded_ptr(fst: &FstHandle) -> *const StdExpandedFst;
        /// The handle's FST as a `VectorFst` pointer; null when the handle
        /// holds an immutable `ConstFst`.
        fn fst_as_vector_mut_ptr(fst: Pin<&mut FstHandle>) -> *mut StdVectorFst;
        /// Takes ownership of a `VectorFst` allocated with `new`. An error
        /// for a null pointer or an FST in the error state; the pointer is
        /// deleted either way.
        ///
        /// # Safety
        ///
        /// `ptr` must be null or a `fst::VectorFst<fst::StdArc>` allocated
        /// with `new` that nothing else owns or uses afterwards.
        unsafe fn fst_from_raw_vector(ptr: *mut StdVectorFst) -> Result<UniquePtr<FstHandle>>;
    }
}
