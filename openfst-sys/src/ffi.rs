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

        /// An open `sttable` FAR: a file (read under a mutex) or an
        /// in-memory copy of the archive (read without locking).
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

        /// Clears `FST_FLAGS_fst_error_fatal` and installs the per-thread
        /// `std::cerr` capture; idempotent.
        fn initialize();

        /// Opens and indexes an `sttable` FAR file; an error for an empty
        /// path, an unreadable or unseekable file, any other archive
        /// format, or a corrupt index.
        fn far_open(path: &[u8]) -> Result<UniquePtr<FarReader>>;
        /// An in-memory `sttable`; the bytes are copied into the holder and
        /// indexed with the same checks as `far_open`.
        fn far_open_bytes(bytes: &[u8]) -> Result<UniquePtr<FarReader>>;
        /// The archive format: 0 `sttable`, 1 `stlist`, 2 `fst`.
        fn far_type(reader: &FarReader) -> u8;
        /// The arc type of the first entry (`"standard"` for an empty
        /// archive).
        fn far_arc_type(reader: &FarReader) -> Result<String>;
        fn far_entry_names(reader: &FarReader) -> Result<Vec<Bytes>>;
        fn far_contains(reader: &FarReader, key: &str) -> Result<bool>;
        /// Null when the entry does not exist; an error when it cannot be
        /// read or fails validation. Always a `VectorFst`.
        fn far_get(reader: &FarReader, key: &str) -> Result<UniquePtr<FstHandle>>;
        /// Like `far_get`, but a `ConstFst` arc-sorted by input (`by_input`)
        /// or output label; an entry stored as a `ConstFst` already sorted
        /// that way is returned without a copy.
        fn far_get_sorted(
            reader: &FarReader,
            key: &str,
            by_input: bool,
        ) -> Result<UniquePtr<FstHandle>>;

        fn fst_new() -> Result<UniquePtr<FstHandle>>;
        /// A chain acceptor of `labels`, each of which must be positive.
        fn fst_linear(labels: &[i32]) -> Result<UniquePtr<FstHandle>>;
        /// A `VectorFst` copy; carries the source's error bit.
        fn fst_copy(fst: &FstHandle) -> Result<UniquePtr<FstHandle>>;
        fn fst_to_const(fst: &FstHandle) -> Result<UniquePtr<FstHandle>>;
        fn fst_type_name(fst: &FstHandle) -> Result<String>;
        fn fst_start(fst: &FstHandle) -> i32;
        fn fst_num_states(fst: &FstHandle) -> i32;
        fn fst_final_weight(fst: &FstHandle, state: i32) -> Result<f32>;
        fn fst_num_arcs(fst: &FstHandle, state: i32) -> Result<i32>;
        /// Every arc leaving `state`, in stored order.
        fn fst_arcs(fst: &FstHandle, state: i32) -> Result<Vec<Arc>>;
        /// The arc count summed over every state.
        fn fst_num_arcs_total(fst: &FstHandle) -> Result<u64>;
        fn fst_properties(fst: &FstHandle, mask: u64, test: bool) -> Result<u64>;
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
        fn n_best_state_cap_exceeded(search: &NBestSearch) -> bool;
        fn n_best_determinized_states(search: &NBestSearch) -> i32;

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
