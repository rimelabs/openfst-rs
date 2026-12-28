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

    /// A whole symbol table as OpenFST stores it: its name (arbitrary
    /// bytes), its next free key, and its entries in table order.
    #[derive(Clone, Debug, Default, PartialEq)]
    struct SymbolTableData {
        name: Vec<u8>,
        available_key: i64,
        symbols: Vec<Symbol>,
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

    /// One relabeling: every arc label `from` becomes `to`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    struct LabelPair {
        from: i32,
        to: i32,
    }

    unsafe extern "C++" {
        include!("bridge/bridge.h");

        /// An open `sttable` or `stlist` FAR: a file (read under a mutex)
        /// or an in-memory copy of the archive (read without locking).
        type FarReader;
        /// A cursor over the entries of a `FarReader`, which must outlive
        /// it; several cursors over one archive never share state.
        type FarIterState;
        /// A FAR being written in `STTableWriter`'s or `STListWriter`'s
        /// layout.
        type FarWriter;
        /// An owned `VectorFst<StdArc>` or `ConstFst<StdArc>`.
        type FstHandle;
        /// A lattice's n-best search: the lattice pruned, without epsilons,
        /// encoded and determinized, kept for further searches.
        type NBestSearch;
        /// The `fst::EncodeMapper<fst::StdArc>` of one `fst_encode` call,
        /// which `fst_decode` needs to undo it.
        type EncodeTable;
        /// `fst::ExpandedFst<fst::StdArc>`, only ever handled by pointer.
        type StdExpandedFst;
        /// `fst::VectorFst<fst::StdArc>`, only ever handled by pointer.
        type StdVectorFst;

        /// Clears `FST_FLAGS_fst_error_fatal` and installs the per-thread
        /// `std::cerr` capture; idempotent.
        fn initialize();

        /// Opens an `sttable` (indexed) or `stlist` (header checked, first
        /// entry peeked) FAR file; an error for an empty path, an
        /// unreadable or unseekable file, a single-FST file or any other
        /// format, or a corrupt index.
        fn far_open(path: &[u8]) -> Result<UniquePtr<FarReader>>;
        /// An in-memory archive; the bytes are copied into the holder and
        /// checked as by `far_open`.
        fn far_open_bytes(bytes: &[u8]) -> Result<UniquePtr<FarReader>>;
        /// The archive format: 0 `sttable`, 1 `stlist`, 2 `fst`.
        fn far_type(reader: &FarReader) -> u8;
        /// The arc type of the first entry (`"standard"` for an empty
        /// archive).
        fn far_arc_type(reader: &FarReader) -> Result<String>;
        /// An error for an `stlist`, which has no index.
        fn far_entry_names(reader: &FarReader) -> Result<Vec<Bytes>>;
        /// An error for an `stlist`, which has no index.
        fn far_contains(reader: &FarReader, key: &str) -> Result<bool>;
        /// Null when the entry does not exist; an error for an `stlist`, or
        /// when the entry cannot be read or fails validation. Always a
        /// `VectorFst`.
        fn far_get(reader: &FarReader, key: &str) -> Result<UniquePtr<FstHandle>>;
        /// Like `far_get`, but a `ConstFst` arc-sorted by input (`by_input`)
        /// or output label; an entry stored as a `ConstFst` already sorted
        /// that way is returned without a copy.
        fn far_get_sorted(
            reader: &FarReader,
            key: &str,
            by_input: bool,
        ) -> Result<UniquePtr<FstHandle>>;
        /// A cursor at the first entry of either archive format; `reader`
        /// must outlive it.
        fn far_iter_new(reader: &FarReader) -> Result<UniquePtr<FarIterState>>;
        /// Reads the next entry; false at the end. An error (a corrupt or
        /// truncated entry) ends the iteration for good.
        fn far_iter_next(state: Pin<&mut FarIterState>) -> Result<bool>;
        /// The key of the entry the last `far_iter_next` read.
        fn far_iter_key(state: &FarIterState) -> Result<Vec<u8>>;
        /// The FST of the entry the last `far_iter_next` read (a
        /// `VectorFst`), taken out of the cursor; an error when there is
        /// none.
        fn far_iter_take_fst(state: Pin<&mut FarIterState>) -> Result<UniquePtr<FstHandle>>;

        /// Creates (truncating) an `sttable` or `stlist` (`stlist`) FAR
        /// file and writes its header; an error for an empty path or a
        /// file that cannot be created.
        fn far_writer_create(path: &[u8], stlist: bool) -> Result<UniquePtr<FarWriter>>;
        /// Appends one entry. Keys must be non-empty and strictly
        /// ascending (`sttable`) or non-decreasing (`stlist`); an FST in
        /// the error state is refused.
        fn far_writer_add(writer: Pin<&mut FarWriter>, key: &str, fst: &FstHandle) -> Result<()>;
        /// Writes the trailer and flushes; nothing can be added afterwards.
        /// Idempotent; the destructor does the same, silently, if this was
        /// never called.
        fn far_writer_finish(writer: Pin<&mut FarWriter>) -> Result<()>;

        /// Reads a standalone `.fst` file with the same bounds checks and
        /// validation as a FAR entry; always a `VectorFst`.
        fn fst_read_file(path: &[u8]) -> Result<UniquePtr<FstHandle>>;
        /// `fst_read_file` on bytes in memory.
        fn fst_read_bytes(bytes: &[u8]) -> Result<UniquePtr<FstHandle>>;
        /// Like `fst_read_file`, but a `ConstFst` arc-sorted by input
        /// (`by_input`) or output label, used without a copy when the file
        /// holds a `ConstFst` already sorted that way.
        fn fst_read_file_sorted(path: &[u8], by_input: bool) -> Result<UniquePtr<FstHandle>>;
        /// `fst_read_file_sorted` on bytes in memory.
        fn fst_read_bytes_sorted(bytes: &[u8], by_input: bool) -> Result<UniquePtr<FstHandle>>;
        /// Writes the FST (`VectorFst` or `ConstFst`, with its symbol
        /// tables) to a file, created or truncated.
        fn fst_write_file(fst: &FstHandle, path: &[u8]) -> Result<()>;
        /// The FST serialized as `fst_write_file` would write it.
        fn fst_write_bytes(fst: &FstHandle) -> Result<Vec<u8>>;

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
        /// The input symbol table with its name and next free key; an error
        /// when the FST has none (check `fst_has_input_symbols` first).
        fn fst_input_symbol_table(fst: &FstHandle) -> Result<SymbolTableData>;
        /// The output symbol table; see `fst_input_symbol_table`.
        fn fst_output_symbol_table(fst: &FstHandle) -> Result<SymbolTableData>;
        /// `fst::Verify`: every state, label, weight and destination in
        /// range and the start state set.
        fn fst_verify(fst: &FstHandle) -> Result<bool>;
        fn fst_num_input_epsilons(fst: &FstHandle, state: i32) -> Result<usize>;
        fn fst_num_output_epsilons(fst: &FstHandle, state: i32) -> Result<usize>;

        fn fst_add_state(fst: Pin<&mut FstHandle>) -> Result<i32>;
        /// Adds `count` states; an error past `i32::MAX` states.
        fn fst_add_states(fst: Pin<&mut FstHandle>, count: usize) -> Result<()>;
        /// Deletes the given states (each checked first) and every arc into
        /// them, renumbering the rest.
        fn fst_delete_states(fst: Pin<&mut FstHandle>, states: &[i32]) -> Result<()>;
        fn fst_delete_all_states(fst: Pin<&mut FstHandle>) -> Result<()>;
        fn fst_delete_arcs(fst: Pin<&mut FstHandle>, state: i32) -> Result<()>;
        /// Deletes the last `count` arcs of `state`, which must have that
        /// many.
        fn fst_delete_arcs_count(fst: Pin<&mut FstHandle>, state: i32, count: usize) -> Result<()>;
        fn fst_reserve_states(fst: Pin<&mut FstHandle>, count: usize) -> Result<()>;
        fn fst_reserve_arcs(fst: Pin<&mut FstHandle>, state: i32, count: usize) -> Result<()>;
        /// Replaces the arc at `index` (checked against the arc count) of
        /// `state`, keeping the epsilon counts and properties right.
        fn fst_set_arc(fst: Pin<&mut FstHandle>, state: i32, index: usize, arc: Arc) -> Result<()>;
        /// Attaches a copy of the table as the input symbols.
        fn fst_set_input_symbols(fst: Pin<&mut FstHandle>, table: &SymbolTableData) -> Result<()>;
        fn fst_set_output_symbols(fst: Pin<&mut FstHandle>, table: &SymbolTableData) -> Result<()>;
        fn fst_clear_input_symbols(fst: Pin<&mut FstHandle>) -> Result<()>;
        fn fst_clear_output_symbols(fst: Pin<&mut FstHandle>) -> Result<()>;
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

        /// `fst::Union` in place; the symbol tables must be compatible.
        fn fst_union(fst: Pin<&mut FstHandle>, other: &FstHandle) -> Result<()>;
        /// `fst::Concat` in place; the symbol tables must be compatible.
        fn fst_concat(fst: Pin<&mut FstHandle>, other: &FstHandle) -> Result<()>;
        /// `fst::Closure` in place: Kleene plus when `plus`, star otherwise.
        fn fst_closure(fst: Pin<&mut FstHandle>, plus: bool) -> Result<()>;
        /// `fst::Reverse` into a new `VectorFst`, always with a superinitial
        /// state.
        fn reverse(fst: &FstHandle) -> Result<UniquePtr<FstHandle>>;

        /// `fst::Compose` with `fst::ComposeOptions(connect, filter)`;
        /// `filter` as documented in `bridge.h`.
        fn compose_with_options(
            left: &FstHandle,
            right: &FstHandle,
            connect: bool,
            filter: u8,
        ) -> Result<UniquePtr<FstHandle>>;
        /// `fst::Intersect`; both sides must be acceptors.
        fn intersect(
            left: &FstHandle,
            right: &FstHandle,
            connect: bool,
            filter: u8,
        ) -> Result<UniquePtr<FstHandle>>;
        /// `fst::Difference`; `left` must be an acceptor and `right` an
        /// unweighted, epsilon-free, deterministic acceptor.
        fn difference(
            left: &FstHandle,
            right: &FstHandle,
            connect: bool,
            filter: u8,
        ) -> Result<UniquePtr<FstHandle>>;

        /// `fst::Determinize` into a new `VectorFst`, validated. A weight
        /// threshold of `+inf` and a state threshold of `-1` mean no
        /// pruning; `determinize_type` as documented in `bridge.h`.
        fn determinize(
            fst: &FstHandle,
            delta: f32,
            weight_threshold: f32,
            state_threshold: i32,
            subsequential_label: i32,
            determinize_type: u8,
            increment_subsequential_label: bool,
        ) -> Result<UniquePtr<FstHandle>>;
        /// `fst::Minimize` in place.
        fn fst_minimize(fst: Pin<&mut FstHandle>, delta: f32, allow_nondet: bool) -> Result<()>;
        /// `fst::Push<StdArc, REWEIGHT_TO_INITIAL | REWEIGHT_TO_FINAL>` into
        /// a new `VectorFst`, validated; `push_flags` are the `kPush*` bits.
        fn push(
            fst: &FstHandle,
            push_flags: u8,
            to_final: bool,
            delta: f32,
        ) -> Result<UniquePtr<FstHandle>>;
        /// `fst::Equivalent`; an error when OpenFST cannot decide.
        fn equivalent(left: &FstHandle, right: &FstHandle, delta: f32) -> Result<bool>;
        /// `fst::Isomorphic`; an error when OpenFST cannot decide.
        fn isomorphic(left: &FstHandle, right: &FstHandle, delta: f32) -> Result<bool>;
        /// `fst::Equal` with `kEqualFsts`.
        fn equal(left: &FstHandle, right: &FstHandle, delta: f32) -> Result<bool>;

        /// `fst::Invert` in place, swapping the symbol tables too.
        fn fst_invert(fst: Pin<&mut FstHandle>) -> Result<()>;
        /// `fst::TopSort` in place; true when the FST was acyclic (and is
        /// now topologically sorted).
        fn fst_top_sort(fst: Pin<&mut FstHandle>) -> Result<bool>;
        /// `fst::StateSort` in place; `order` must be a permutation of the
        /// state ids, checked first.
        fn fst_state_sort(fst: Pin<&mut FstHandle>, order: &[i32]) -> Result<()>;
        /// `fst::Relabel` by label pairs, in place; labels must be
        /// non-negative.
        fn fst_relabel(
            fst: Pin<&mut FstHandle>,
            input_pairs: &[LabelPair],
            output_pairs: &[LabelPair],
        ) -> Result<()>;
        /// `fst::Relabel(fst, new_isymbols, new_osymbols)` in place: a side
        /// is relabeled by symbol name from the FST's own table to the new
        /// one (which is attached) when `has_new_*` and the FST has a table
        /// on that side; an error, before anything changes, when a symbol
        /// of the old table is missing from the new one.
        fn fst_relabel_with_tables(
            fst: Pin<&mut FstHandle>,
            has_new_input: bool,
            new_input: &SymbolTableData,
            has_new_output: bool,
            new_output: &SymbolTableData,
        ) -> Result<()>;
        /// `fst::Encode` in place with the `kEncode*` bits `encode_flags`
        /// (at least one); the returned table decodes it.
        fn fst_encode(fst: Pin<&mut FstHandle>, encode_flags: u8)
            -> Result<UniquePtr<EncodeTable>>;
        /// `fst::Decode` in place with a table from `fst_encode`.
        fn fst_decode(fst: Pin<&mut FstHandle>, table: &EncodeTable) -> Result<()>;
        /// The `kEncode*` bits the table was created with.
        fn encode_table_flags(table: &EncodeTable) -> u8;
        /// `fst::ArcMap` in place with the mapper `kind` (as documented in
        /// `bridge.h`), validated afterwards.
        fn fst_arc_map(fst: Pin<&mut FstHandle>, kind: u8, value: f32) -> Result<()>;

        /// `fst::ShortestPath` with every option, validated. Thresholds as
        /// for `determinize`.
        fn shortest_path_with_options(
            fst: &FstHandle,
            n: i32,
            unique: bool,
            delta: f32,
            weight_threshold: f32,
            state_threshold: i32,
            first_path: bool,
        ) -> Result<UniquePtr<FstHandle>>;
        /// `fst::ShortestDistance` from the start state (or to the final
        /// states when `reverse`), one entry per state; an error when the
        /// distances do not converge.
        fn shortest_distance(
            fst: &FstHandle,
            reverse: bool,
            delta: f32,
            first_path: bool,
        ) -> Result<Vec<f32>>;
        /// `fst::Prune` in place with both thresholds (as for
        /// `determinize`), after checking the shortest distances.
        fn fst_prune_with(
            fst: Pin<&mut FstHandle>,
            weight_threshold: f32,
            state_threshold: i32,
            delta: f32,
        ) -> Result<()>;
        /// `fst::RmEpsilon` in place, then the checked prune when a
        /// threshold is set.
        fn fst_rm_epsilon_with(
            fst: Pin<&mut FstHandle>,
            connect: bool,
            weight_threshold: f32,
            state_threshold: i32,
            delta: f32,
        ) -> Result<()>;
        #[doc(hidden)]
        fn fst_rm_epsilon_reference(
            fst: Pin<&mut FstHandle>,
            connect: bool,
            delta: f32,
        ) -> Result<()>;
        #[doc(hidden)]
        fn fst_rm_epsilon_fast_eligible(fst: &FstHandle) -> Result<bool>;
        /// `fst::RandGen` into a new `VectorFst`, validated, with a
        /// `LogProbArcSelector` (`log_prob`) or `UniformArcSelector` seeded
        /// with `seed`.
        fn rand_gen(
            fst: &FstHandle,
            max_length: i32,
            npath: i32,
            weighted: bool,
            remove_total_weight: bool,
            seed: u64,
            log_prob: bool,
        ) -> Result<UniquePtr<FstHandle>>;

        /// `fst::SymbolTable::LabeledCheckSum` of the table rebuilt from the
        /// snapshot: OpenFST's raw 32-byte XOR digest (`CheckSummer` in
        /// `compat.h`), not text.
        fn symbol_table_checksum(table: &SymbolTableData) -> Result<Vec<u8>>;
        /// A binary symbol table file, bounds-checked before OpenFST reads
        /// it; an error for an empty path.
        fn symbol_table_read_file(path: &[u8]) -> Result<SymbolTableData>;
        fn symbol_table_read_bytes(bytes: &[u8]) -> Result<SymbolTableData>;
        /// A text symbol table file (`symbol<sep>key` lines); the table is
        /// named after the file, as OpenFST names it.
        fn symbol_table_read_text_file(path: &[u8]) -> Result<SymbolTableData>;
        /// `symbol_table_read_text_file` on text in memory; the table name
        /// is empty.
        fn symbol_table_read_text(text: &[u8]) -> Result<SymbolTableData>;
        fn symbol_table_write_file(table: &SymbolTableData, path: &[u8]) -> Result<()>;
        fn symbol_table_write_bytes(table: &SymbolTableData) -> Result<Vec<u8>>;
        fn symbol_table_write_text_file(table: &SymbolTableData, path: &[u8]) -> Result<()>;
        fn symbol_table_write_text(table: &SymbolTableData) -> Result<Vec<u8>>;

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
