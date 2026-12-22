// Direct OpenFST C++ counterparts of the operations `bench-compare` times,
// behind a flat `extern "C"` interface so that Criterion can drive the C++
// library with exactly the same harness, warmup and timing as the two Rust
// APIs. Nothing here goes through the cxx bridge: every function calls the
// OpenFST template library on `fst::VectorFst<fst::StdArc>` /
// `fst::ConstFst<fst::StdArc>` the way a C++ program would.
//
// Ownership: every `*_new`-style function (`build`, `copy`, `read_bytes`,
// `linear`, `to_const`, `compose`, `determinize`, `shortest_path`) returns a
// heap object that its paired `*_free` releases; `write_bytes` returns a
// `malloc`ed buffer released by `bytes_free`. A null result means OpenFST
// refused the input; `has_error` reports the `kError` property of a result.

#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <ios>
#include <istream>
#include <memory>
#include <sstream>
#include <streambuf>
#include <string>

#include <fst/arcsort.h>
#include <fst/compose.h>
#include <fst/const-fst.h>
#include <fst/determinize.h>
#include <fst/fst.h>
#include <fst/minimize.h>
#include <fst/properties.h>
#include <fst/rmepsilon.h>
#include <fst/shortest-path.h>
#include <fst/vector-fst.h>

namespace {

using fst::StdArc;
using fst::TropicalWeight;
using VectorFst = fst::VectorFst<StdArc>;
using ConstFst = fst::ConstFst<StdArc>;

// A read-only, seekable stream buffer over bytes it does not own: what the
// `openfst` crate reads `.fst` bytes through, so the C++ read benchmark does
// not pay for a copy into a `std::string` first.
class ByteBuffer : public std::streambuf {
 public:
  ByteBuffer(const uint8_t *data, size_t size) {
    char *begin = const_cast<char *>(reinterpret_cast<const char *>(data));
    setg(begin, begin, begin + size);
  }

 protected:
  pos_type seekoff(off_type offset, std::ios_base::seekdir direction,
                   std::ios_base::openmode which) override {
    if (!(which & std::ios_base::in)) return pos_type(off_type(-1));
    char *base = nullptr;
    switch (direction) {
      case std::ios_base::beg:
        base = eback();
        break;
      case std::ios_base::cur:
        base = gptr();
        break;
      case std::ios_base::end:
        base = egptr();
        break;
      default:
        return pos_type(off_type(-1));
    }
    const off_type size = egptr() - eback();
    const off_type target = (base - eback()) + offset;
    if (target < 0 || target > size) return pos_type(off_type(-1));
    setg(eback(), eback() + target, egptr());
    return pos_type(target);
  }

  pos_type seekpos(pos_type position,
                   std::ios_base::openmode which) override {
    return seekoff(off_type(position), std::ios_base::beg, which);
  }
};

bool has_error(const fst::Fst<StdArc> &fst) {
  return (fst.Properties(fst::kError, false) & fst::kError) != 0;
}

}  // namespace

extern "C" {

// Mirrors `bench_compare::Transition` (`#[repr(C)]`).
struct openfst_bench_transition {
  uint32_t src;
  uint32_t ilabel;
  uint32_t olabel;
  float weight;
  uint32_t dst;
};

// Mirrors `bench_compare::FinalState` (`#[repr(C)]`).
struct openfst_bench_final {
  uint32_t state;
  float weight;
};

// A `malloc`ed byte buffer; `data` is null when writing failed.
struct openfst_bench_bytes {
  uint8_t *data;
  size_t len;
};

struct openfst_bench_vector_fst {
  std::unique_ptr<VectorFst> fst;
};

struct openfst_bench_const_fst {
  std::unique_ptr<ConstFst> fst;
};

// --- construction -------------------------------------------------------------

// Builds a `VectorFst` from a transition list and arc-sorts it by input
// label: the "construct + ArcSort" benchmark.
openfst_bench_vector_fst *openfst_bench_build(
    const openfst_bench_transition *transitions, size_t num_transitions,
    uint32_t num_states, uint32_t start, const openfst_bench_final *finals,
    size_t num_finals) {
  auto out = std::make_unique<openfst_bench_vector_fst>();
  out->fst = std::make_unique<VectorFst>();
  VectorFst &fst = *out->fst;
  fst.AddStates(num_states);
  fst.SetStart(static_cast<int32_t>(start));
  for (size_t i = 0; i < num_finals; ++i) {
    fst.SetFinal(static_cast<int32_t>(finals[i].state),
                 TropicalWeight(finals[i].weight));
  }
  for (size_t i = 0; i < num_transitions; ++i) {
    const openfst_bench_transition &tr = transitions[i];
    fst.AddArc(static_cast<int32_t>(tr.src),
               StdArc(static_cast<int32_t>(tr.ilabel),
                      static_cast<int32_t>(tr.olabel),
                      TropicalWeight(tr.weight), static_cast<int32_t>(tr.dst)));
  }
  fst::ArcSort(&fst, fst::ILabelCompare<StdArc>());
  return out.release();
}

// A linear acceptor over `labels` (every label positive), weight One.
openfst_bench_vector_fst *openfst_bench_linear(const uint32_t *labels,
                                               size_t num_labels) {
  auto out = std::make_unique<openfst_bench_vector_fst>();
  out->fst = std::make_unique<VectorFst>();
  VectorFst &fst = *out->fst;
  fst.ReserveStates(num_labels + 1);
  int32_t state = fst.AddState();
  fst.SetStart(state);
  for (size_t i = 0; i < num_labels; ++i) {
    const int32_t next = fst.AddState();
    const auto label = static_cast<int32_t>(labels[i]);
    fst.AddArc(state, StdArc(label, label, TropicalWeight::One(), next));
    state = next;
  }
  fst.SetFinal(state, TropicalWeight::One());
  return out.release();
}

// A deep copy (`Copy(true)`), so a mutation of the copy never pays for the
// copy-on-write of a shared implementation inside a timed region.
openfst_bench_vector_fst *openfst_bench_vector_copy(
    const openfst_bench_vector_fst *fst) {
  auto out = std::make_unique<openfst_bench_vector_fst>();
  out->fst.reset(fst->fst->Copy(/*safe=*/true));
  return out.release();
}

void openfst_bench_vector_free(openfst_bench_vector_fst *fst) { delete fst; }

void openfst_bench_const_free(openfst_bench_const_fst *fst) { delete fst; }

// --- binary I/O --------------------------------------------------------------------

// `VectorFst::Read` over the bytes in memory; null when OpenFST refuses them.
openfst_bench_vector_fst *openfst_bench_read_bytes(const uint8_t *data,
                                                   size_t len) {
  ByteBuffer buffer(data, len);
  std::istream stream(&buffer);
  fst::FstReadOptions options("<bytes>");
  options.mode = fst::FstReadOptions::READ;
  std::unique_ptr<VectorFst> fst(VectorFst::Read(stream, options));
  if (fst == nullptr) return nullptr;
  auto out = std::make_unique<openfst_bench_vector_fst>();
  out->fst = std::move(fst);
  return out.release();
}

// `VectorFst::Write` into memory, returned as a `malloc`ed buffer.
openfst_bench_bytes openfst_bench_write_bytes(
    const openfst_bench_vector_fst *fst) {
  openfst_bench_bytes out{nullptr, 0};
  std::ostringstream stream(std::ios_base::out | std::ios_base::binary);
  const fst::FstWriteOptions options("<bytes>");
  if (!fst->fst->Write(stream, options)) return out;
  const std::string bytes = stream.str();
  out.data = static_cast<uint8_t *>(std::malloc(bytes.empty() ? 1 : bytes.size()));
  if (out.data == nullptr) return out;
  std::memcpy(out.data, bytes.data(), bytes.size());
  out.len = bytes.size();
  return out;
}

void openfst_bench_bytes_free(openfst_bench_bytes bytes) {
  std::free(bytes.data);
}

// --- inspection ----------------------------------------------------------------

int32_t openfst_bench_num_states(const openfst_bench_vector_fst *fst) {
  return fst->fst->NumStates();
}

uint64_t openfst_bench_num_arcs(const openfst_bench_vector_fst *fst) {
  uint64_t total = 0;
  const int32_t num_states = fst->fst->NumStates();
  for (int32_t state = 0; state < num_states; ++state) {
    total += fst->fst->NumArcs(state);
  }
  return total;
}

int32_t openfst_bench_has_error(const openfst_bench_vector_fst *fst) {
  return has_error(*fst->fst) ? 1 : 0;
}

// --- algorithms ------------------------------------------------------------------

void openfst_bench_arc_sort_ilabel(openfst_bench_vector_fst *fst) {
  fst::ArcSort(fst->fst.get(), fst::ILabelCompare<StdArc>());
}

// Freezes a (sorted) `VectorFst` into a `ConstFst`, the right-hand side of
// composition as the `openfst` crate's `SortedFst` holds it.
openfst_bench_const_fst *openfst_bench_to_const(
    const openfst_bench_vector_fst *fst) {
  auto out = std::make_unique<openfst_bench_const_fst>();
  out->fst = std::make_unique<ConstFst>(*fst->fst);
  if (has_error(*out->fst)) return nullptr;
  return out.release();
}

openfst_bench_vector_fst *openfst_bench_compose(
    const openfst_bench_vector_fst *left, const openfst_bench_const_fst *right) {
  auto out = std::make_unique<openfst_bench_vector_fst>();
  out->fst = std::make_unique<VectorFst>();
  fst::Compose(*left->fst, *right->fst, out->fst.get());
  if (has_error(*out->fst)) return nullptr;
  return out.release();
}

void openfst_bench_rm_epsilon(openfst_bench_vector_fst *fst) {
  fst::RmEpsilon(fst->fst.get());
}

openfst_bench_vector_fst *openfst_bench_determinize(
    const openfst_bench_vector_fst *fst) {
  auto out = std::make_unique<openfst_bench_vector_fst>();
  out->fst = std::make_unique<VectorFst>();
  fst::Determinize(*fst->fst, out->fst.get());
  if (has_error(*out->fst)) return nullptr;
  return out.release();
}

void openfst_bench_minimize(openfst_bench_vector_fst *fst) {
  fst::Minimize(fst->fst.get());
}

openfst_bench_vector_fst *openfst_bench_shortest_path(
    const openfst_bench_vector_fst *fst, int32_t nshortest) {
  auto out = std::make_unique<openfst_bench_vector_fst>();
  out->fst = std::make_unique<VectorFst>();
  fst::ShortestPath(*fst->fst, out->fst.get(), nshortest);
  if (has_error(*out->fst)) return nullptr;
  return out.release();
}

}  // extern "C"
