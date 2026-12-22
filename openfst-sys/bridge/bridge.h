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
struct PathSet;
struct NBestOutcome;

using StdExpandedFst = fst::ExpandedFst<fst::StdArc>;
using StdVectorFst = fst::VectorFst<fst::StdArc>;

// An open `sttable` FAR, either file-backed (`file` open for the archive's
// lifetime; `far_get` seeks and reads under `mutex`) or bytes-backed (`file`
// null, entries read from `bytes` through a read-only stream buffer with no
// locking at all). The key index is parsed and bounds-checked once on open;
// `entries` (key and absolute offset, ascending by key), `entries_end` (the
// end of the entry region, past which no entry may read), `far_type` and
// `arc_type` are immutable afterwards and read without the mutex.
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

int32_t fst_add_state(FstHandle &fst);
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
