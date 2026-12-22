#include "bridge/bridge.h"

#include <algorithm>
#include <deque>
#include <istream>
#include <limits>
#include <stdexcept>
#include <streambuf>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include <fst/arcsort.h>
#include <fst/compose.h>
#include <fst/connect.h>
#include <fst/const-fst.h>
#include <fst/determinize.h>
#include <fst/encode.h>
#include <fst/extensions/far/stlist.h>
#include <fst/extensions/far/sttable.h>
#include <fst/project.h>
#include <fst/properties.h>
#include <fst/prune.h>
#include <fst/rmepsilon.h>
#include <fst/shortest-path.h>
#include <fst/symbol-table.h>
#include <fst/util.h>

#include "src/ffi.rs.h"

namespace openfst_rs {

using fst::StdArc;
using fst::TropicalWeight;

namespace {

void clear_fatal_errors() { FST_FLAGS_fst_error_fatal = false; }

// Runs at static-initialization time so the flag is clear even if a caller
// reaches OpenFST before `initialize()`; `initialize()` repeats it to guard
// against link order.
const bool kFlagsCleared = (clear_fatal_errors(), true);

[[noreturn]] void fail(const std::string &message) {
  throw std::runtime_error(message);
}

void check(const fst::Fst<StdArc> &fst, const char *operation) {
  if (fst.Properties(fst::kError, false) & fst::kError) {
    fail(std::string(operation) +
         " left the FST in the error state (OpenFST's message went to stderr)");
  }
}

std::unique_ptr<FstHandle> wrap(std::unique_ptr<StdVectorFst> fst) {
  auto handle = std::make_unique<FstHandle>();
  handle->vector = fst.get();
  handle->fst = std::move(fst);
  return handle;
}

StdVectorFst &mutable_fst(FstHandle &handle, const char *operation) {
  if (handle.vector == nullptr) {
    fail(std::string(operation) + ": this FST is immutable (ConstFst)");
  }
  return *handle.vector;
}

void check_state(const FstHandle &handle, int32_t state,
                 const char *operation) {
  if (state < 0 || state >= handle.fst->NumStates()) {
    fail(std::string(operation) + ": state " + std::to_string(state) +
         " out of range");
  }
}

// Byte strings cross the bridge as bytes: OpenFST symbol names and FAR keys
// are arbitrary bytes, and `rust::String` would throw on non-UTF-8 input.
// The Rust side validates and reports `Error::InvalidUtf8`.
rust::Vec<uint8_t> to_bytes(const std::string &text) {
  rust::Vec<uint8_t> out;
  out.reserve(text.size());
  for (const unsigned char byte : text) out.push_back(byte);
  return out;
}

// A byte slice from Rust as a std::string; an empty slice yields an empty
// string without touching its data pointer.
std::string to_string(rust::Slice<const uint8_t> bytes) {
  if (bytes.empty()) return std::string();
  return std::string(reinterpret_cast<const char *>(bytes.data()),
                     bytes.size());
}

rust::Vec<Symbol> snapshot(const fst::SymbolTable *table) {
  rust::Vec<Symbol> out;
  if (table == nullptr) return out;
  out.reserve(table->NumSymbols());
  for (const auto &item : *table) {
    Symbol symbol;
    symbol.label = item.Label();
    symbol.name = to_bytes(item.Symbol());
    out.push_back(std::move(symbol));
  }
  return out;
}

Arc to_arc(const StdArc &arc) {
  Arc out;
  out.ilabel = arc.ilabel;
  out.olabel = arc.olabel;
  out.weight = arc.weight.Value();
  out.nextstate = arc.nextstate;
  return out;
}

inline std::string_view key_of(const std::pair<std::string, int64_t> &entry) {
  return entry.first;
}
inline std::string_view key_of(std::string_view key) { return key; }

// A read-only `std::streambuf` over a byte range, seekable, no copy.
class MemoryStreamBuffer : public std::streambuf {
 public:
  MemoryStreamBuffer(const std::string &bytes) {
    char *begin = const_cast<char *>(bytes.data());
    setg(begin, begin, begin + bytes.size());
  }

 protected:
  pos_type seekoff(off_type offset, std::ios_base::seekdir direction,
                   std::ios_base::openmode which) override {
    if (!(which & std::ios_base::in)) return pos_type(off_type(-1));
    // Bounds are checked on positions, so no pointer is formed outside the
    // buffer.
    const off_type size = egptr() - eback();
    off_type base;
    switch (direction) {
      case std::ios_base::beg:
        base = 0;
        break;
      case std::ios_base::cur:
        base = gptr() - eback();
        break;
      case std::ios_base::end:
        base = size;
        break;
      default:
        return pos_type(off_type(-1));
    }
    if (offset < -base || offset > size - base) return pos_type(off_type(-1));
    const off_type position = base + offset;
    setg(eback(), eback() + position, egptr());
    return pos_type(position);
  }

  pos_type seekpos(pos_type position,
                   std::ios_base::openmode which) override {
    return seekoff(off_type(position), std::ios_base::beg, which);
  }
};

// Parses the key index of an in-memory sttable (layout in sttable.h:
// magic, version, entries of [key, FST], then the entry offsets and their
// count as int64s at the end). Throws on anything that is not one.
void index_sttable(FarReader &far) {
  const std::string &bytes = far.bytes;
  MemoryStreamBuffer buffer(bytes);
  std::istream stream(&buffer);
  int32_t magic = 0;
  int32_t version = 0;
  fst::ReadType(stream, &magic);
  fst::ReadType(stream, &version);
  if (stream.fail() || magic != fst::kSTTableMagicNumber) {
    if (!stream.fail() && magic == fst::kSTListMagicNumber) {
      fail("in-memory FARs must be sttable archives; this is an stlist");
    }
    fail("not an sttable FAR (bad magic number)");
  }
  if (version != fst::kSTTableFileVersion) fail("unsupported sttable version");
  if (bytes.size() < 2 * sizeof(int32_t) + sizeof(int64_t)) {
    fail("truncated sttable FAR");
  }
  // Every count and offset below comes from the bytes themselves, so each is
  // range-checked before it sizes an allocation or a seek.
  const uint64_t header_size = 2 * sizeof(int32_t);
  int64_t num_entries = 0;
  stream.seekg(-static_cast<std::streamoff>(sizeof(int64_t)),
               std::ios_base::end);
  fst::ReadType(stream, &num_entries);
  // Divide rather than multiply so a huge count cannot wrap the comparison.
  const uint64_t offset_table_capacity =
      (bytes.size() - header_size - sizeof(int64_t)) / sizeof(int64_t);
  if (stream.fail() || num_entries < 0 ||
      static_cast<uint64_t>(num_entries) > offset_table_capacity) {
    fail("truncated or corrupt sttable FAR (entry count)");
  }
  // The entries occupy [header_size, entries_end); the offset table and the
  // count follow.
  const uint64_t entries_end =
      bytes.size() - sizeof(int64_t) * (static_cast<uint64_t>(num_entries) + 1);
  std::vector<int64_t> positions(num_entries);
  if (num_entries > 0) {
    stream.seekg(static_cast<std::streamoff>(entries_end), std::ios_base::beg);
    for (int64_t i = 0; i < num_entries; ++i) {
      fst::ReadType(stream, &positions[i]);
    }
    if (stream.fail()) fail("truncated or corrupt sttable FAR (offsets)");
  }
  far.entries.clear();
  std::string key;
  for (int64_t position : positions) {
    if (position < 0 || static_cast<uint64_t>(position) < header_size ||
        static_cast<uint64_t>(position) >= entries_end) {
      fail("corrupt sttable FAR (entry offset out of range)");
    }
    // A key is a length-prefixed string; check the length against the bytes
    // that remain in the entry region before it sizes the string.
    const uint64_t remaining = entries_end - static_cast<uint64_t>(position);
    if (remaining < sizeof(int32_t)) fail("corrupt sttable FAR (entry key)");
    stream.clear();
    stream.seekg(position);
    int32_t key_length = 0;
    fst::ReadType(stream, &key_length);
    const uint64_t key_capacity = remaining - sizeof(int32_t);
    if (stream.fail() || key_length <= 0 ||
        static_cast<uint64_t>(key_length) > key_capacity) {
      fail("corrupt sttable FAR (entry key)");
    }
    key.resize(key_length);
    stream.read(&key[0], key_length);
    if (stream.fail()) fail("corrupt sttable FAR (entry key)");
    if (!far.entries.empty() && key <= far.entries.back().first) {
      fail("corrupt sttable FAR (keys out of order)");
    }
    far.entries.emplace_back(key, position);
  }
  // The arc type comes from the first entry's FST header, as FarHeader does.
  far.arc_type = "standard";
  if (!far.entries.empty()) {
    stream.clear();
    stream.seekg(far.entries.front().second);
    fst::ReadType(stream, &key);
    fst::FstHeader header;
    if (!header.Read(stream, "<bytes>")) {
      fail("corrupt sttable FAR (first entry has no FST header)");
    }
    far.arc_type = header.ArcType();
  }
}

// Reads one entry of a bytes-backed FAR; null when the key is absent.
std::unique_ptr<fst::Fst<StdArc>> read_entry(const FarReader &far,
                                             std::string_view key) {
  const auto entry = std::lower_bound(
      far.entries.begin(), far.entries.end(), key,
      [](const std::pair<std::string, int64_t> &entry, std::string_view key) {
        return entry.first < key;
      });
  if (entry == far.entries.end() || entry->first != key) return nullptr;
  MemoryStreamBuffer buffer(far.bytes);
  std::istream stream(&buffer);
  stream.seekg(entry->second);
  std::string stored_key;
  fst::ReadType(stream, &stored_key);
  std::unique_ptr<fst::Fst<StdArc>> fst(
      fst::Fst<StdArc>::Read(stream, fst::FstReadOptions("<bytes>")));
  if (fst == nullptr) {
    fail("cannot read FAR entry " + std::string(key) +
         " from memory (OpenFST's message went to stderr)");
  }
  return fst;
}

// Depth-first enumeration of every path of an acyclic FST, in arc order,
// one entry per final state reached. Iterative so that long paths cannot
// overflow the stack.
PathSet enumerate(const fst::Fst<StdArc> &fst, int32_t limit) {
  PathSet set;
  set.path_offsets.push_back(0);
  const auto start = fst.Start();
  if (start == fst::kNoStateId) return set;

  struct Frame {
    int32_t state;
    size_t next_arc;
  };
  std::vector<Frame> stack;
  std::vector<StdArc> current;
  stack.push_back(Frame{start, 0});
  while (!stack.empty()) {
    Frame &frame = stack.back();
    if (frame.next_arc == 0) {
      const auto final_weight = fst.Final(frame.state);
      if (final_weight != TropicalWeight::Zero()) {
        set.arcs.reserve(set.arcs.size() + current.size());
        for (const auto &arc : current) set.arcs.push_back(to_arc(arc));
        set.path_offsets.push_back(static_cast<int64_t>(set.arcs.size()));
        set.final_weights.push_back(final_weight.Value());
        if (limit > 0 &&
            set.final_weights.size() >= static_cast<size_t>(limit)) {
          break;
        }
      }
    }
    fst::ArcIterator<fst::Fst<StdArc>> arcs(fst, frame.state);
    arcs.Seek(frame.next_arc);
    if (arcs.Done()) {
      stack.pop_back();
      if (!current.empty()) current.pop_back();
      continue;
    }
    const StdArc arc = arcs.Value();
    ++frame.next_arc;
    current.push_back(arc);
    stack.push_back(Frame{arc.nextstate, 0});
  }
  return set;
}

}  // namespace

void initialize() { clear_fatal_errors(); }

// --- FAR ------------------------------------------------------------------

std::unique_ptr<FarReader> far_open(rust::Slice<const uint8_t> path) {
  const std::string source = to_string(path);
  fst::FarHeader header;
  if (!header.Read(source)) {
    fail("cannot read FAR header of " + source +
         " (not an sttable, stlist, or fst file)");
  }
  std::unique_ptr<fst::FarReader<StdArc>> reader(
      fst::FarReader<StdArc>::Open(source));
  if (!reader || reader->Error()) {
    fail("cannot open FAR " + source +
         " (OpenFST's message went to stderr)");
  }
  auto handle = std::make_unique<FarReader>();
  handle->reader = std::move(reader);
  handle->arc_type = header.ArcType();
  return handle;
}

std::unique_ptr<FarReader> far_open_bytes(rust::Slice<const uint8_t> bytes) {
  auto handle = std::make_unique<FarReader>();
  handle->bytes = to_string(bytes);
  index_sttable(*handle);
  return handle;
}

rust::String far_type_name(const FarReader &reader) {
  std::lock_guard<std::mutex> lock(reader.mutex);
  if (reader.reader == nullptr) return rust::String("sttable");
  switch (reader.reader->Type()) {
    case fst::FarType::STTABLE:
      return rust::String("sttable");
    case fst::FarType::STLIST:
      return rust::String("stlist");
    case fst::FarType::FST:
      return rust::String("fst");
    default:
      return rust::String("default");
  }
}

rust::String far_arc_type(const FarReader &reader) {
  return rust::String(reader.arc_type);
}

rust::Vec<Bytes> far_entry_names(const FarReader &reader) {
  std::lock_guard<std::mutex> lock(reader.mutex);
  rust::Vec<Bytes> names;
  if (reader.reader == nullptr) {
    for (const auto &entry : reader.entries) {
      Bytes key;
      key.data = to_bytes(entry.first);
      names.push_back(std::move(key));
    }
    return names;
  }
  auto &far = *reader.reader;
  for (far.Reset(); !far.Done(); far.Next()) {
    Bytes key;
    key.data = to_bytes(far.GetKey());
    names.push_back(std::move(key));
  }
  far.Reset();
  if (far.Error()) {
    fail("FAR reader error while listing entries (OpenFST's message went to "
         "stderr)");
  }
  return names;
}

bool far_contains(const FarReader &reader, rust::Str key) {
  std::lock_guard<std::mutex> lock(reader.mutex);
  const std::string_view wanted(key.data(), key.size());
  if (reader.reader == nullptr) {
    return std::binary_search(
        reader.entries.begin(), reader.entries.end(), wanted,
        [](const auto &left, const auto &right) {
          return key_of(left) < key_of(right);
        });
  }
  return reader.reader->Find(wanted);
}

std::unique_ptr<FstHandle> far_get(const FarReader &reader, rust::Str key) {
  std::lock_guard<std::mutex> lock(reader.mutex);
  if (reader.reader == nullptr) {
    auto entry = read_entry(reader, std::string_view(key.data(), key.size()));
    if (entry == nullptr) return nullptr;
    check(*entry, "FAR entry read");
    auto copy = std::make_unique<StdVectorFst>(*entry);
    check(*copy, "FAR entry copy");
    return wrap(std::move(copy));
  }
  auto &far = *reader.reader;
  if (!far.Find(std::string_view(key.data(), key.size()))) return nullptr;
  const fst::Fst<StdArc> *entry = far.GetFst();
  if (entry == nullptr || far.Error()) {
    fail("cannot read FAR entry " + std::string(key) +
         " (OpenFST's message went to stderr)");
  }
  check(*entry, "FAR entry read");
  auto copy = std::make_unique<StdVectorFst>(*entry);
  check(*copy, "FAR entry copy");
  return wrap(std::move(copy));
}

// --- FST construction and inspection ----------------------------------------

std::unique_ptr<FstHandle> fst_new() {
  return wrap(std::make_unique<StdVectorFst>());
}

std::unique_ptr<FstHandle> fst_linear(rust::Slice<const int32_t> labels) {
  auto fst = std::make_unique<StdVectorFst>();
  fst->ReserveStates(labels.size() + 1);
  int32_t state = fst->AddState();
  fst->SetStart(state);
  for (const int32_t label : labels) {
    const int32_t next = fst->AddState();
    fst->AddArc(state, StdArc(label, label, TropicalWeight::One(), next));
    state = next;
  }
  fst->SetFinal(state, TropicalWeight::One());
  return wrap(std::move(fst));
}

std::unique_ptr<FstHandle> fst_copy(const FstHandle &fst) {
  // Never throws (the bridge declares it without Result): a copy carries the
  // source's error bit, which the Rust side inspects.
  return wrap(std::make_unique<StdVectorFst>(*fst.fst));
}

std::unique_ptr<FstHandle> fst_to_const(const FstHandle &fst) {
  auto handle = std::make_unique<FstHandle>();
  handle->fst = std::make_unique<fst::ConstFst<StdArc>>(*fst.fst);
  check(*handle->fst, "ConstFst conversion");
  return handle;
}

rust::String fst_type_name(const FstHandle &fst) {
  return rust::String(fst.fst->Type());
}

int32_t fst_start(const FstHandle &fst) { return fst.fst->Start(); }

int32_t fst_num_states(const FstHandle &fst) { return fst.fst->NumStates(); }

float fst_final_weight(const FstHandle &fst, int32_t state) {
  check_state(fst, state, "final weight");
  return fst.fst->Final(state).Value();
}

int32_t fst_num_arcs(const FstHandle &fst, int32_t state) {
  check_state(fst, state, "arc count");
  const size_t count = fst.fst->NumArcs(state);
  if (count > static_cast<size_t>(std::numeric_limits<int32_t>::max())) {
    fail("arc count exceeds the 32-bit bridge limit");
  }
  return static_cast<int32_t>(count);
}

Arc fst_arc(const FstHandle &fst, int32_t state, int32_t index) {
  check_state(fst, state, "arc");
  if (index < 0) fail("arc index out of range");
  fst::ArcIterator<StdExpandedFst> arcs(*fst.fst, state);
  arcs.Seek(index);
  if (arcs.Done()) fail("arc index out of range");
  return to_arc(arcs.Value());
}

uint64_t fst_properties(const FstHandle &fst, uint64_t mask, bool test) {
  return fst.fst->Properties(mask, test);
}

bool fst_has_input_symbols(const FstHandle &fst) {
  return fst.fst->InputSymbols() != nullptr;
}

bool fst_has_output_symbols(const FstHandle &fst) {
  return fst.fst->OutputSymbols() != nullptr;
}

rust::Vec<Symbol> fst_input_symbols(const FstHandle &fst) {
  return snapshot(fst.fst->InputSymbols());
}

rust::Vec<Symbol> fst_output_symbols(const FstHandle &fst) {
  return snapshot(fst.fst->OutputSymbols());
}

// --- mutation ---------------------------------------------------------------

int32_t fst_add_state(FstHandle &fst) {
  return mutable_fst(fst, "add state").AddState();
}

void fst_set_start(FstHandle &fst, int32_t state) {
  check_state(fst, state, "set start");
  mutable_fst(fst, "set start").SetStart(state);
}

void fst_set_final(FstHandle &fst, int32_t state, float weight) {
  check_state(fst, state, "set final");
  mutable_fst(fst, "set final").SetFinal(state, TropicalWeight(weight));
}

void fst_add_arc(FstHandle &fst, int32_t state, Arc arc) {
  check_state(fst, state, "add arc");
  check_state(fst, arc.nextstate, "add arc (next state)");
  mutable_fst(fst, "add arc")
      .AddArc(state, StdArc(arc.ilabel, arc.olabel, TropicalWeight(arc.weight),
                            arc.nextstate));
}

void fst_arc_sort(FstHandle &fst, bool by_input) {
  auto &target = mutable_fst(fst, "arc sort");
  if (by_input) {
    fst::ArcSort(&target, fst::ILabelCompare<StdArc>());
  } else {
    fst::ArcSort(&target, fst::OLabelCompare<StdArc>());
  }
  check(target, "arc sort");
}

void fst_rm_epsilon(FstHandle &fst) {
  auto &target = mutable_fst(fst, "epsilon removal");
  fst::RmEpsilon(&target);
  check(target, "epsilon removal");
}

void fst_prune(FstHandle &fst, float threshold) {
  auto &target = mutable_fst(fst, "prune");
  fst::Prune(&target, TropicalWeight(threshold));
  check(target, "prune");
}

void fst_project(FstHandle &fst, bool output) {
  auto &target = mutable_fst(fst, "project");
  fst::Project(&target, output ? fst::ProjectType::OUTPUT
                               : fst::ProjectType::INPUT);
  check(target, "project");
}

void fst_connect(FstHandle &fst) {
  auto &target = mutable_fst(fst, "connect");
  fst::Connect(&target);
  check(target, "connect");
}

// --- algorithms ---------------------------------------------------------------

std::unique_ptr<FstHandle> compose(const FstHandle &left,
                                   const FstHandle &right) {
  auto out = std::make_unique<StdVectorFst>();
  fst::Compose(*left.fst, *right.fst, out.get());
  check(*out, "compose");
  return wrap(std::move(out));
}

std::unique_ptr<FstHandle> shortest_path(const FstHandle &fst, int32_t n,
                                         bool unique) {
  auto out = std::make_unique<StdVectorFst>();
  fst::ShortestPath(*fst.fst, out.get(), n, unique);
  check(*out, "shortest path");
  return wrap(std::move(out));
}

PathSet enumerate_paths(const FstHandle &fst, int32_t limit) {
  if (!(fst.fst->Properties(fst::kAcyclic, true) & fst::kAcyclic)) {
    fail("path enumeration requires an acyclic FST");
  }
  return enumerate(*fst.fst, limit);
}

std::unique_ptr<NBestSearch> n_best_search(const FstHandle &lattice,
                                           float prune_threshold,
                                           int32_t state_cap, float delta) {
  auto search = std::make_unique<NBestSearch>();
  StdVectorFst work(*lattice.fst);
  if (prune_threshold < std::numeric_limits<float>::infinity()) {
    fst::Prune(&work, TropicalWeight(prune_threshold));
    check(work, "n-best prune");
  }
  fst::RmEpsilon(&work);
  check(work, "n-best epsilon removal");
  if (work.Start() == fst::kNoStateId) return search;

  // Label pairs become single symbols so that determinization keeps the
  // input/output alignment of every path. Epsilons were removed first
  // because the encoder maps the pair (0, 0) to a non-zero symbol.
  search->mapper = std::make_unique<fst::EncodeMapper<StdArc>>(
      fst::kEncodeLabels, fst::EncodeType::ENCODE);
  fst::Encode(&work, search->mapper.get());
  check(work, "n-best encode");
  fst::ShortestPath(work, &search->best, 1);
  check(search->best, "n-best one-best");
  fst::Decode(&search->best, *search->mapper);
  check(search->best, "n-best one-best decode");

  fst::DeterminizeFstOptions<StdArc> options;
  options.delta = delta;
  // Every state is read once into `determinized`: the cache needs no
  // collection.
  options.gc = false;
  fst::DeterminizeFst<StdArc> lazy(work, options);

  // Breadth-first expansion of the lazy determinization under a state cap.
  // DeterminizeFst numbers states densely in discovery order, so the ids
  // carry over unchanged. OpenFST's own `state_threshold` is not a
  // substitute: it prunes the result by weight instead of refusing.
  StdVectorFst &determinized = search->determinized;
  std::vector<bool> seen;
  const auto ensure_state = [&](int32_t state) {
    if (state < 0) fail("n-best determinize: negative state id");
    while (determinized.NumStates() <= state) determinized.AddState();
    const size_t needed = static_cast<size_t>(state) + 1;
    if (seen.size() < needed) seen.resize(needed);
  };
  const auto cap_exceeded = [&]() {
    if (determinized.NumStates() <= state_cap) return false;
    search->state_cap_exceeded = true;
    search->determinized_states = determinized.NumStates();
    determinized.DeleteStates();
    return true;
  };
  const int32_t start = lazy.Start();
  check(lazy, "n-best determinize");
  if (start == fst::kNoStateId) return search;
  ensure_state(start);
  // The start state counts too: a cap of zero refuses every non-empty
  // lattice, including one whose start state is final with no arcs.
  if (cap_exceeded()) return search;
  determinized.SetStart(start);
  seen[start] = true;
  std::deque<int32_t> queue{start};
  while (!queue.empty()) {
    const int32_t state = queue.front();
    queue.pop_front();
    determinized.SetFinal(state, lazy.Final(state));
    for (fst::ArcIterator<fst::DeterminizeFst<StdArc>> arcs(lazy, state);
         !arcs.Done(); arcs.Next()) {
      const StdArc &arc = arcs.Value();
      ensure_state(arc.nextstate);
      if (cap_exceeded()) return search;
      determinized.AddArc(state, arc);
      if (!seen[arc.nextstate]) {
        seen[arc.nextstate] = true;
        queue.push_back(arc.nextstate);
      }
    }
    check(lazy, "n-best determinize");
  }
  search->determinized_states = determinized.NumStates();
  return search;
}

PathSet n_best_one_best(const NBestSearch &search) {
  return enumerate(search.best, /*limit=*/1);
}

NBestOutcome n_best_paths(const NBestSearch &search, int32_t n) {
  NBestOutcome outcome;
  outcome.state_cap_exceeded = search.state_cap_exceeded;
  outcome.determinized_states = search.determinized_states;
  outcome.paths.path_offsets.push_back(0);
  if (search.determinized.Start() == fst::kNoStateId) return outcome;
  StdVectorFst paths;
  fst::ShortestPath(search.determinized, &paths, n, /*unique=*/false);
  check(paths, "n-best shortest path");
  fst::Decode(&paths, *search.mapper);
  check(paths, "n-best decode");
  outcome.paths = enumerate(paths, /*limit=*/0);
  return outcome;
}

// --- raw-pointer interop -----------------------------------------------------

const StdExpandedFst *fst_as_expanded_ptr(const FstHandle &fst) {
  return fst.fst.get();
}

StdVectorFst *fst_as_vector_mut_ptr(FstHandle &fst) { return fst.vector; }

std::unique_ptr<FstHandle> fst_from_raw_vector(StdVectorFst *ptr) {
  // Ownership is taken before any check so the FST is freed on every path.
  std::unique_ptr<StdVectorFst> owned(ptr);
  if (owned == nullptr) {
    throw std::runtime_error("from_raw_vector_fst: null pointer");
  }
  check(*owned, "from_raw_vector_fst");
  return wrap(std::move(owned));
}

}  // namespace openfst_rs
