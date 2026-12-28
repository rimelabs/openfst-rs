// The C++ half of the cxx bridge: thin functions over the OpenFST template
// API, instantiated for `fst::StdArc` (tropical weights).
//
// Conventions:
//   * Every function that runs an OpenFST operation checks the `kError`
//     property afterwards and throws `std::runtime_error` (which cxx turns
//     into `Result::Err` on the Rust side). OpenFST itself never throws; it
//     logs to `std::cerr` and sets the property, and with `fst_error_fatal`
//     left at its default it would `exit(1)` -- `initialize()` clears that
//     flag. The log output is captured per thread (see `bridge.cc`) and
//     included in the exception message.
//   * Opaque types are plain structs owning `std::unique_ptr`s so that cxx's
//     `UniquePtr<T>` maps onto them directly.
//   * No lazy FST (ComposeFst, DeterminizeFst) ever escapes a function: they
//     are expanded into a VectorFst inside the call.
//   * Every bridge function that can fail is declared with `Result` on the
//     Rust side; none is `noexcept`, so no failure reaches `std::terminate`.

#ifndef OPENFST_RS_BRIDGE_H_
#define OPENFST_RS_BRIDGE_H_

#include <cstdint>
#include <fstream>
#include <memory>
#include <mutex>
#include <string>
#include <utility>
#include <vector>

#include "rust/cxx.h"

#include <fst/const-fst.h>
#include <fst/encode.h>
#include <fst/expanded-fst.h>
#include <fst/vector-fst.h>

namespace openfst_rs {

struct Arc;
struct Bytes;
struct Symbol;
struct SymbolTableData;
struct PathSet;
struct NBestOutcome;
struct LabelPair;

using StdExpandedFst = fst::ExpandedFst<fst::StdArc>;
using StdVectorFst = fst::VectorFst<fst::StdArc>;

// An open `sttable` or `stlist` FAR, either file-backed (`file` open for the
// archive's lifetime; every read seeks and reads under `mutex`) or
// bytes-backed (`file` null, entries read from `bytes` through a read-only
// stream buffer with no locking at all). The archive is parsed and
// bounds-checked once on open; `entries` (key and absolute offset, ascending
// by key; empty for an `stlist`, which has no index), `entries_end` (the end
// of the entry region, past which no entry may read; the whole archive for
// an `stlist`), `far_type` and `arc_type` are immutable afterwards and read
// without the mutex.
struct FarReader {
  std::unique_ptr<std::ifstream> file;  // null when bytes-backed
  uint64_t entries_end = 0;
  uint8_t far_type = 0;  // 0 = sttable, 1 = stlist, 2 = fst
  std::string arc_type;
  std::vector<uint8_t> bytes;
  std::vector<std::pair<std::string, int64_t>> entries;
  mutable std::mutex mutex;
};

// An owned FST. `vector` is non-null when `fst` is a `VectorFst` (mutable);
// it is null for the arc-sorted, immutable `ConstFst` produced by
// `fst_to_const` and `far_get_sorted`.
struct FstHandle {
  std::unique_ptr<StdExpandedFst> fst;
  StdVectorFst *vector = nullptr;
};

// A cursor over the entries of a `FarReader`, which must outlive it. An
// `sttable` is walked by index; an `stlist` by byte position (`cursor`, the
// start of the next entry's key), so several cursors over one archive never
// share state. After a successful `far_iter_next`, `key` and `fst` (always a
// `VectorFst`) hold the current entry until `far_iter_take_fst` takes the
// FST. `done` is set at the end and on any error, and stays set.
struct FarIterState {
  const FarReader *far = nullptr;
  uint64_t cursor = 0;
  size_t index = 0;
  bool done = false;
  std::string last_key;
  std::string key;
  std::unique_ptr<FstHandle> fst;
};

// A FAR being written, in the layout of OpenFST's `STTableWriter` (`stlist`
// false: entries, then the entry offsets and their count) or `STListWriter`
// (`stlist` true: entries, then an empty key). The trailer is written by
// `far_writer_finish`, or by the destructor if that was never called (any
// failure is then silent: a destructor cannot throw).
struct FarWriter {
  std::ofstream stream;
  std::vector<int64_t> positions;
  std::string last_key;
  bool stlist = false;
  bool has_entries = false;
  bool finished = false;

  ~FarWriter();
};

// The n-best search of one lattice, kept so that a search for more paths
// reuses its determinization: the lattice pruned, without epsilons, its label
// pairs encoded by `mapper`, and determinized (`determinized_states` states),
// or `state_cap_exceeded` with nothing determinized; and the lattice's best
// path, as `fst::ShortestPath` picks it among equal-weight paths (`best`,
// decoded; empty when nothing is accepted).
struct NBestSearch {
  StdVectorFst best;
  StdVectorFst determinized;
  std::unique_ptr<fst::EncodeMapper<fst::StdArc>> mapper;
  bool state_cap_exceeded = false;
  int32_t determinized_states = 0;
};

// The label/weight encoding of one `fst_encode` call: what `fst_decode`
// needs to undo it. Owns its `EncodeMapper`, which is only read after the
// encoding step.
struct EncodeTable {
  std::unique_ptr<fst::EncodeMapper<fst::StdArc>> mapper;
};

void initialize();

std::unique_ptr<FarReader> far_open(rust::Slice<const uint8_t> path);
std::unique_ptr<FarReader> far_open_bytes(rust::Slice<const uint8_t> bytes);
uint8_t far_type(const FarReader &reader);
rust::String far_arc_type(const FarReader &reader);
rust::Vec<Bytes> far_entry_names(const FarReader &reader);
bool far_contains(const FarReader &reader, rust::Str key);
std::unique_ptr<FstHandle> far_get(const FarReader &reader, rust::Str key);
std::unique_ptr<FstHandle> far_get_sorted(const FarReader &reader,
                                          rust::Str key, bool by_input);
std::unique_ptr<FarIterState> far_iter_new(const FarReader &reader);
bool far_iter_next(FarIterState &state);
rust::Vec<uint8_t> far_iter_key(const FarIterState &state);
std::unique_ptr<FstHandle> far_iter_take_fst(FarIterState &state);

std::unique_ptr<FarWriter> far_writer_create(rust::Slice<const uint8_t> path,
                                             bool stlist);
void far_writer_add(FarWriter &writer, rust::Str key, const FstHandle &fst);
void far_writer_finish(FarWriter &writer);

std::unique_ptr<FstHandle> fst_read_file(rust::Slice<const uint8_t> path);
std::unique_ptr<FstHandle> fst_read_bytes(rust::Slice<const uint8_t> bytes);
std::unique_ptr<FstHandle> fst_read_file_sorted(rust::Slice<const uint8_t> path,
                                                bool by_input);
std::unique_ptr<FstHandle> fst_read_bytes_sorted(
    rust::Slice<const uint8_t> bytes, bool by_input);
void fst_write_file(const FstHandle &fst, rust::Slice<const uint8_t> path);
rust::Vec<uint8_t> fst_write_bytes(const FstHandle &fst);

std::unique_ptr<FstHandle> fst_new();
std::unique_ptr<FstHandle> fst_linear(rust::Slice<const int32_t> labels);
std::unique_ptr<FstHandle> fst_copy(const FstHandle &fst);
std::unique_ptr<FstHandle> fst_to_const(const FstHandle &fst);
rust::String fst_type_name(const FstHandle &fst);
int32_t fst_start(const FstHandle &fst);
int32_t fst_num_states(const FstHandle &fst);
float fst_final_weight(const FstHandle &fst, int32_t state);
int32_t fst_num_arcs(const FstHandle &fst, int32_t state);
rust::Vec<Arc> fst_arcs(const FstHandle &fst, int32_t state);
uint64_t fst_num_arcs_total(const FstHandle &fst);
uint64_t fst_properties(const FstHandle &fst, uint64_t mask, bool test);
bool fst_has_input_symbols(const FstHandle &fst);
bool fst_has_output_symbols(const FstHandle &fst);
rust::Vec<Symbol> fst_input_symbols(const FstHandle &fst);
rust::Vec<Symbol> fst_output_symbols(const FstHandle &fst);
SymbolTableData fst_input_symbol_table(const FstHandle &fst);
SymbolTableData fst_output_symbol_table(const FstHandle &fst);
bool fst_verify(const FstHandle &fst);
size_t fst_num_input_epsilons(const FstHandle &fst, int32_t state);
size_t fst_num_output_epsilons(const FstHandle &fst, int32_t state);

int32_t fst_add_state(FstHandle &fst);
void fst_add_states(FstHandle &fst, size_t count);
void fst_delete_states(FstHandle &fst, rust::Slice<const int32_t> states);
void fst_delete_all_states(FstHandle &fst);
void fst_delete_arcs(FstHandle &fst, int32_t state);
void fst_delete_arcs_count(FstHandle &fst, int32_t state, size_t count);
void fst_reserve_states(FstHandle &fst, size_t count);
void fst_reserve_arcs(FstHandle &fst, int32_t state, size_t count);
void fst_set_arc(FstHandle &fst, int32_t state, size_t index, Arc arc);
void fst_set_input_symbols(FstHandle &fst, const SymbolTableData &table);
void fst_set_output_symbols(FstHandle &fst, const SymbolTableData &table);
void fst_clear_input_symbols(FstHandle &fst);
void fst_clear_output_symbols(FstHandle &fst);
void fst_set_start(FstHandle &fst, int32_t state);
void fst_set_final(FstHandle &fst, int32_t state, float weight);
void fst_add_arc(FstHandle &fst, int32_t state, Arc arc);
void fst_arc_sort(FstHandle &fst, bool by_input);
void fst_rm_epsilon(FstHandle &fst);
void fst_prune(FstHandle &fst, float threshold);
void fst_project(FstHandle &fst, bool output);
void fst_connect(FstHandle &fst);

std::unique_ptr<FstHandle> compose(const FstHandle &left,
                                   const FstHandle &right);
std::unique_ptr<FstHandle> shortest_path(const FstHandle &fst, int32_t n,
                                         bool unique);
PathSet enumerate_paths(const FstHandle &fst, int32_t limit);
std::unique_ptr<NBestSearch> n_best_search(const FstHandle &lattice,
                                           float prune_threshold,
                                           int32_t state_cap, float delta);
NBestOutcome n_best_paths(const NBestSearch &search, int32_t n);
PathSet n_best_one_best(const NBestSearch &search);
bool n_best_state_cap_exceeded(const NBestSearch &search);
int32_t n_best_determinized_states(const NBestSearch &search);

// Rational operations, in place on a `VectorFst`.
void fst_union(FstHandle &fst, const FstHandle &other);
void fst_concat(FstHandle &fst, const FstHandle &other);
void fst_closure(FstHandle &fst, bool plus);
std::unique_ptr<FstHandle> reverse(const FstHandle &fst);

// Composition and set operations. `filter` is the Rust `ComposeFilter`
// discriminant: 0 auto, 1 sequence, 2 alt-sequence, 3 match, 4 no-match,
// 5 null, 6 trivial.
std::unique_ptr<FstHandle> compose_with_options(const FstHandle &left,
                                                const FstHandle &right,
                                                bool connect, uint8_t filter);
std::unique_ptr<FstHandle> intersect(const FstHandle &left,
                                     const FstHandle &right, bool connect,
                                     uint8_t filter);
std::unique_ptr<FstHandle> difference(const FstHandle &left,
                                      const FstHandle &right, bool connect,
                                      uint8_t filter);

// Optimization and equivalence. A weight threshold of +inf (semiring zero)
// and a state threshold of -1 (`kNoStateId`) mean no pruning.
// `determinize_type`: 0 functional, 1 non-functional, 2 disambiguate.
std::unique_ptr<FstHandle> determinize(const FstHandle &fst, float delta,
                                       float weight_threshold,
                                       int32_t state_threshold,
                                       int32_t subsequential_label,
                                       uint8_t determinize_type,
                                       bool increment_subsequential_label);
void fst_minimize(FstHandle &fst, float delta, bool allow_nondet);
// `push_flags` are OpenFST's `kPush*` bits.
std::unique_ptr<FstHandle> push(const FstHandle &fst, uint8_t push_flags,
                                bool to_final, float delta);
bool equivalent(const FstHandle &left, const FstHandle &right, float delta);
bool isomorphic(const FstHandle &left, const FstHandle &right, float delta);
bool equal(const FstHandle &left, const FstHandle &right, float delta);

// Transformation and mapping, in place on a `VectorFst`.
void fst_invert(FstHandle &fst);
bool fst_top_sort(FstHandle &fst);
void fst_state_sort(FstHandle &fst, rust::Slice<const int32_t> order);
void fst_relabel(FstHandle &fst, rust::Slice<const LabelPair> input_pairs,
                 rust::Slice<const LabelPair> output_pairs);
void fst_relabel_with_tables(FstHandle &fst, bool has_new_input,
                             const SymbolTableData &new_input,
                             bool has_new_output,
                             const SymbolTableData &new_output);
// `encode_flags` are OpenFST's `kEncode*` bits.
std::unique_ptr<EncodeTable> fst_encode(FstHandle &fst, uint8_t encode_flags);
void fst_decode(FstHandle &fst, const EncodeTable &table);
uint8_t encode_table_flags(const EncodeTable &table);
// `kind` is the Rust `ArcMapKind` discriminant: 0 identity, 1 invert
// weight, 2 plus, 3 times, 4 power, 5 quantize, 6 remove weights, 7
// superfinal; `value` is the weight, power or delta of the kinds that take
// one.
void fst_arc_map(FstHandle &fst, uint8_t kind, float value);

// Search and sampling. Thresholds as for `determinize`.
std::unique_ptr<FstHandle> shortest_path_with_options(
    const FstHandle &fst, int32_t n, bool unique, float delta,
    float weight_threshold, int32_t state_threshold, bool first_path);
rust::Vec<float> shortest_distance(const FstHandle &fst, bool reverse,
                                   float delta, bool first_path);
void fst_prune_with(FstHandle &fst, float weight_threshold,
                    int32_t state_threshold, float delta);
void fst_rm_epsilon_with(FstHandle &fst, bool connect, float weight_threshold,
                         int32_t state_threshold, float delta);
// Plain `fst::RmEpsilon` without the epsilon-free fast path.
void fst_rm_epsilon_reference(FstHandle &fst, bool connect, float delta);
// Whether `fst` qualifies for the epsilon-free `rm_epsilon` fast path.
bool fst_rm_epsilon_fast_eligible(const FstHandle &fst);
std::unique_ptr<FstHandle> rand_gen(const FstHandle &fst, int32_t max_length,
                                    int32_t npath, bool weighted,
                                    bool remove_total_weight, uint64_t seed,
                                    bool log_prob);

// Symbol tables cross the bridge as `SymbolTableData` snapshots (name, next
// free key, entries); OpenFST's `fst::SymbolTable` only exists for the
// duration of a call.
rust::Vec<uint8_t> symbol_table_checksum(const SymbolTableData &table);
SymbolTableData symbol_table_read_file(rust::Slice<const uint8_t> path);
SymbolTableData symbol_table_read_bytes(rust::Slice<const uint8_t> bytes);
SymbolTableData symbol_table_read_text_file(rust::Slice<const uint8_t> path);
SymbolTableData symbol_table_read_text(rust::Slice<const uint8_t> text);
void symbol_table_write_file(const SymbolTableData &table,
                             rust::Slice<const uint8_t> path);
rust::Vec<uint8_t> symbol_table_write_bytes(const SymbolTableData &table);
void symbol_table_write_text_file(const SymbolTableData &table,
                                  rust::Slice<const uint8_t> path);
rust::Vec<uint8_t> symbol_table_write_text(const SymbolTableData &table);

// Raw-pointer interop with other C++ code linked into the same binary.
//
// The handle's FST, valid while the handle lives and is not mutated.
const StdExpandedFst *fst_as_expanded_ptr(const FstHandle &fst);
// The handle's `VectorFst`, or null when it holds an immutable `ConstFst`.
StdVectorFst *fst_as_vector_mut_ptr(FstHandle &fst);
// Takes ownership of a `VectorFst` allocated with `new`. Throws on a null
// pointer or an FST in the error state; the FST is deleted either way.
std::unique_ptr<FstHandle> fst_from_raw_vector(StdVectorFst *ptr);

}  // namespace openfst_rs

#endif  // OPENFST_RS_BRIDGE_H_
