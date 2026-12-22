// The C++ half of the cxx bridge: thin functions over the OpenFST template
// API, instantiated for `fst::StdArc` (tropical weights).
//
// Conventions:
//   * Every function that runs an OpenFST operation checks the `kError`
//     property afterwards and throws `std::runtime_error` (which cxx turns
//     into `Result::Err` on the Rust side). OpenFST itself never throws; it
//     logs to stderr and sets the property, and with `fst_error_fatal` left
//     at its default it would `exit(1)` -- `initialize()` clears that flag.
//   * Opaque types are plain structs owning `std::unique_ptr`s so that cxx's
//     `UniquePtr<T>` maps onto them directly.
//   * No lazy FST (ComposeFst, DeterminizeFst) ever escapes a function: they
//     are expanded into a VectorFst inside the call.

#ifndef OPENFST_RS_BRIDGE_H_
#define OPENFST_RS_BRIDGE_H_

#include <cstdint>
#include <memory>
#include <mutex>
#include <string>
#include <utility>
#include <vector>

#include "rust/cxx.h"

#include <fst/const-fst.h>
#include <fst/encode.h>
#include <fst/expanded-fst.h>
#include <fst/extensions/far/far.h>
#include <fst/vector-fst.h>

namespace openfst_rs {

struct Arc;
struct Bytes;
struct Symbol;
struct PathSet;
struct NBestOutcome;

using StdExpandedFst = fst::ExpandedFst<fst::StdArc>;
using StdVectorFst = fst::VectorFst<fst::StdArc>;

// An open FAR, either path-backed (OpenFST's `FarReader`, whose
// `Find`/`Next` cursor is not const-safe: the mutex serializes every access
// so the Rust side can expose `&self` methods and declare the type `Sync`)
// or bytes-backed: an in-memory `sttable` whose key index is parsed once and
// whose entries are read from `bytes` through `Fst::Read(std::istream&)`.
// OpenFST's own reader only opens files, so bytes that must never touch
// disk take the second form.
struct FarReader {
  std::unique_ptr<fst::FarReader<fst::StdArc>> reader;  // null when bytes-backed
  std::string bytes;
  std::vector<std::pair<std::string, int64_t>> entries;  // key, offset; sorted
  std::string arc_type;
  mutable std::mutex mutex;
};

// An owned FST. `vector` is non-null when `fst` is a `VectorFst` (mutable);
// it is null for the arc-sorted, immutable `ConstFst` produced by
// `fst_to_const`.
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
rust::String far_type_name(const FarReader &reader);
rust::String far_arc_type(const FarReader &reader);
rust::Vec<Bytes> far_entry_names(const FarReader &reader);
bool far_contains(const FarReader &reader, rust::Str key);
std::unique_ptr<FstHandle> far_get(const FarReader &reader, rust::Str key);

std::unique_ptr<FstHandle> fst_new();
std::unique_ptr<FstHandle> fst_linear(rust::Slice<const int32_t> labels);
std::unique_ptr<FstHandle> fst_copy(const FstHandle &fst);
std::unique_ptr<FstHandle> fst_to_const(const FstHandle &fst);
rust::String fst_type_name(const FstHandle &fst);
int32_t fst_start(const FstHandle &fst);
int32_t fst_num_states(const FstHandle &fst);
float fst_final_weight(const FstHandle &fst, int32_t state);
int32_t fst_num_arcs(const FstHandle &fst, int32_t state);
Arc fst_arc(const FstHandle &fst, int32_t state, int32_t index);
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
