#include "bridge/bridge.h"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <deque>
#include <fstream>
#include <iostream>
#include <istream>
#include <limits>
#include <mutex>
#include <stdexcept>
#include <streambuf>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include <fst/arcfilter.h>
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
#include <fst/shortest-distance.h>
#include <fst/shortest-path.h>
#include <fst/symbol-table.h>
#include <fst/util.h>

#include "src/ffi.rs.h"

namespace openfst_rs {

using fst::StdArc;
using fst::TropicalWeight;

// The Rust side mirrors these property bits as literals; keep them honest.
static_assert(fst::kError == 0x0000000000000004ULL, "kError changed");
static_assert(fst::kAcceptor == 0x0000000000010000ULL, "kAcceptor changed");
static_assert(fst::kNoEpsilons == 0x0000000000800000ULL,
              "kNoEpsilons changed");
static_assert(fst::kILabelSorted == 0x0000000010000000ULL,
              "kILabelSorted changed");
static_assert(fst::kOLabelSorted == 0x0000000040000000ULL,
              "kOLabelSorted changed");
static_assert(fst::kAcyclic == 0x0000000800000000ULL, "kAcyclic changed");

namespace {

// --- diagnostics ---------------------------------------------------------------

// OpenFST reports failures with `LOG(ERROR)` on `std::cerr`. This stream
// buffer is installed on `std::cerr` once, for the life of the process, and
// routes each write either to a per-thread capture string (set by the stack
// guard `CerrCapture` around every OpenFST call) or to the original buffer.
// Nothing is shared between threads but the immutable `original_` pointer,
// so the capture involves no lock and no data race. A `FATAL` line (from
// `CHECK` or `LOG(FATAL)`, which `exit(1)` right after) is captured and
// forwarded, so an abort never loses its message.
class ThreadLocalCerrRouter : public std::streambuf {
 public:
  explicit ThreadLocalCerrRouter(std::streambuf *original)
      : original_(original) {}

  static thread_local std::string *tls_capture;

 protected:
  int_type overflow(int_type ch) override {
    if (traits_type::eq_int_type(ch, traits_type::eof())) {
      return traits_type::not_eof(ch);
    }
    const char byte = traits_type::to_char_type(ch);
    return write(&byte, 1) == 1 ? ch : traits_type::eof();
  }

  std::streamsize xsputn(const char *data, std::streamsize count) override {
    return write(data, count);
  }

  // While capturing, nothing was forwarded to `original_` (a `FATAL` line
  // is flushed there directly in `write`), so there is nothing to sync.
  int sync() override {
    if (tls_capture != nullptr || original_ == nullptr) return 0;
    return original_->pubsync();
  }

 private:
  std::streamsize write(const char *data, std::streamsize count) {
    if (count <= 0) return 0;
    std::string *capture = tls_capture;
    if (capture == nullptr) {
      return original_ == nullptr ? count : original_->sputn(data, count);
    }
    const size_t line_start = capture->rfind('\n');
    capture->append(data, static_cast<size_t>(count));
    // `LogMessage` writes the severity and ": " as separate chunks, so the
    // current line is inspected from its start, not just this chunk.
    const std::string_view line(
        capture->data() + (line_start == std::string::npos ? 0 : line_start + 1));
    const bool fatal = line.substr(0, 5) == "FATAL" ||
                       std::string_view(data, static_cast<size_t>(count))
                               .find("FATAL:") != std::string_view::npos;
    if (fatal && original_ != nullptr) {
      original_->sputn(data, count);
      original_->pubsync();
    }
    return count;
  }

  std::streambuf *const original_;
};

thread_local std::string *ThreadLocalCerrRouter::tls_capture = nullptr;

// Clearing the flag is a plain write; guard it so that repeated calls (every
// constructor on the Rust side) do not race with readers once it is clear.
void clear_fatal_errors() {
  if (FST_FLAGS_fst_error_fatal) FST_FLAGS_fst_error_fatal = false;
}

void install_cerr_router() {
  static std::once_flag once;
  std::call_once(once, [] {
    // Immortal: never destroyed, so no stream can outlive its buffer during
    // static destruction.
    auto *router = new ThreadLocalCerrRouter(std::cerr.rdbuf());
    std::cerr.rdbuf(router);
  });
}

// Captures what OpenFST writes to `std::cerr` on this thread while alive.
class CerrCapture {
 public:
  CerrCapture() : previous_(ThreadLocalCerrRouter::tls_capture) {
    initialize();
    ThreadLocalCerrRouter::tls_capture = &buffer_;
  }

  ~CerrCapture() { ThreadLocalCerrRouter::tls_capture = previous_; }

  CerrCapture(const CerrCapture &) = delete;
  CerrCapture &operator=(const CerrCapture &) = delete;

  // The captured text, trailing whitespace trimmed; empty when nothing was
  // written.
  std::string take() {
    std::string out = std::move(buffer_);
    buffer_.clear();
    while (!out.empty() &&
           (out.back() == '\n' || out.back() == '\r' || out.back() == ' ' ||
            out.back() == '\t')) {
      out.pop_back();
    }
    return out;
  }

 private:
  std::string buffer_;
  std::string *previous_;
};

[[noreturn]] void fail(const std::string &message) {
  throw std::runtime_error(message);
}

// Throws `message`, followed by whatever OpenFST logged during `capture`.
[[noreturn]] void fail(const std::string &message, CerrCapture &capture) {
  const std::string diagnostic = capture.take();
  if (diagnostic.empty()) fail(message);
  fail(message + ": " + diagnostic);
}

void check(const fst::Fst<StdArc> &fst, const char *operation,
           CerrCapture &capture) {
  if (fst.Properties(fst::kError, false) & fst::kError) {
    fail(std::string(operation) + " left the FST in the error state", capture);
  }
}

// Every state id, label and weight of an expanded FST is in range: what the
// algorithms assume and what a corrupt archive would otherwise violate.
void validate_fst(const StdExpandedFst &fst, const char *operation,
                  CerrCapture &capture) {
  check(fst, operation, capture);
  const int32_t num_states = fst.NumStates();
  const int32_t start = fst.Start();
  if (start != fst::kNoStateId && (start < 0 || start >= num_states)) {
    fail(std::string(operation) + ": start state " + std::to_string(start) +
         " out of range");
  }
  for (int32_t s = 0; s < num_states; ++s) {
    if (!fst.Final(s).Member()) {
      fail(std::string(operation) + ": state " + std::to_string(s) +
           " has a non-member final weight");
    }
    size_t ieps = 0;
    size_t oeps = 0;
    for (fst::ArcIterator<StdExpandedFst> arcs(fst, s); !arcs.Done();
         arcs.Next()) {
      const StdArc &arc = arcs.Value();
      if (arc.ilabel == 0) ++ieps;
      if (arc.olabel == 0) ++oeps;
      if (arc.nextstate < 0 || arc.nextstate >= num_states) {
        fail(std::string(operation) + ": arc from state " + std::to_string(s) +
             " leads to state " + std::to_string(arc.nextstate) +
             " out of range");
      }
      if (arc.ilabel < 0 || arc.olabel < 0) {
        fail(std::string(operation) + ": arc from state " + std::to_string(s) +
             " has a negative label");
      }
      if (!arc.weight.Member()) {
        fail(std::string(operation) + ": arc from state " + std::to_string(s) +
             " has a non-member weight");
      }
    }
    // A `ConstFst` stores its epsilon counts beside the arcs; a corrupt
    // archive can make them disagree with the labels. Algorithms that
    // trust the counts (epsilon matchers, property tests) would then
    // misbehave, so the stored counts must match what the arcs say.
    if (fst.NumInputEpsilons(s) != ieps || fst.NumOutputEpsilons(s) != oeps) {
      fail(std::string(operation) + ": state " + std::to_string(s) +
           " stores epsilon counts (" +
           std::to_string(fst.NumInputEpsilons(s)) + " input, " +
           std::to_string(fst.NumOutputEpsilons(s)) +
           " output) that disagree with its arcs (" + std::to_string(ieps) +
           " input, " + std::to_string(oeps) + " output)");
    }
  }
}

std::unique_ptr<FstHandle> wrap(std::unique_ptr<StdVectorFst> fst) {
  auto handle = std::make_unique<FstHandle>();
  handle->vector = fst.get();
  handle->fst = std::move(fst);
  return handle;
}

std::unique_ptr<FstHandle> wrap_const(
    std::unique_ptr<fst::ConstFst<StdArc>> fst) {
  auto handle = std::make_unique<FstHandle>();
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

void check_weight(float weight, const char *operation) {
  if (!TropicalWeight(weight).Member()) {
    fail(std::string(operation) + ": weight is not a member of the tropical "
                                  "semiring (NaN or -inf)");
  }
}

void check_delta(float delta, const char *operation) {
  if (!(delta > 0.0f && std::isfinite(delta))) {
    fail(std::string(operation) + ": delta must be positive and finite");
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

// --- bounded stream reading ------------------------------------------------------

// A read-only, seekable `std::streambuf` over a byte range it does not own
// and never writes to.
class MemoryStreamBuffer : public std::streambuf {
 public:
  MemoryStreamBuffer(const uint8_t *data, size_t size)
      : data_(data), size_(size), pos_(0) {}

 protected:
  int_type underflow() override {
    if (pos_ >= size_) return traits_type::eof();
    return traits_type::to_int_type(static_cast<char>(data_[pos_]));
  }

  int_type uflow() override {
    if (pos_ >= size_) return traits_type::eof();
    return traits_type::to_int_type(static_cast<char>(data_[pos_++]));
  }

  std::streamsize xsgetn(char *out, std::streamsize count) override {
    if (count <= 0 || pos_ >= size_) return 0;
    const size_t available = size_ - pos_;
    const size_t take =
        std::min(available, static_cast<size_t>(count));
    std::memcpy(out, data_ + pos_, take);
    pos_ += take;
    return static_cast<std::streamsize>(take);
  }

  std::streamsize showmanyc() override {
    return pos_ < size_ ? static_cast<std::streamsize>(size_ - pos_) : -1;
  }

  pos_type seekoff(off_type offset, std::ios_base::seekdir direction,
                   std::ios_base::openmode which) override {
    if (!(which & std::ios_base::in)) return pos_type(off_type(-1));
    // Computed on positions, never on pointers, so nothing is formed outside
    // the buffer.
    int64_t base;
    switch (direction) {
      case std::ios_base::beg:
        base = 0;
        break;
      case std::ios_base::cur:
        base = static_cast<int64_t>(pos_);
        break;
      case std::ios_base::end:
        base = static_cast<int64_t>(size_);
        break;
      default:
        return pos_type(off_type(-1));
    }
    const int64_t size = static_cast<int64_t>(size_);
    if (offset < -base || offset > size - base) return pos_type(off_type(-1));
    pos_ = static_cast<size_t>(base + offset);
    return pos_type(static_cast<off_type>(pos_));
  }

  pos_type seekpos(pos_type position,
                   std::ios_base::openmode which) override {
    return seekoff(off_type(position), std::ios_base::beg, which);
  }

 private:
  const uint8_t *data_;
  size_t size_;
  size_t pos_;
};

// Reads little-endian scalars and length-prefixed strings from a stream,
// refusing to read past `end` (an absolute stream position): every length
// and count that comes from the bytes is checked against what remains
// before it sizes anything.
class BoundedReader {
 public:
  BoundedReader(std::istream &stream, uint64_t end, const char *what)
      : stream_(stream), end_(end), what_(what) {}

  uint64_t position() {
    const std::streamoff position = stream_.tellg();
    if (position < 0 || stream_.fail()) {
      fail(std::string(what_) + ": cannot determine stream position");
    }
    return static_cast<uint64_t>(position);
  }

  uint64_t remaining() {
    const uint64_t position = this->position();
    if (position > end_) fail(std::string(what_) + ": position past end");
    return end_ - position;
  }

  void require(uint64_t count) {
    if (remaining() < count) fail(std::string(what_) + ": truncated");
  }

  template <class T>
  T read() {
    require(sizeof(T));
    T value{};
    stream_.read(reinterpret_cast<char *>(&value), sizeof(T));
    if (stream_.fail()) fail(std::string(what_) + ": read failed");
    return value;
  }

  // A length-prefixed string of at most `max_length` bytes; `min_length`
  // is 0 or 1.
  std::string read_string(uint64_t max_length, int32_t min_length) {
    const int32_t length = read<int32_t>();
    if (length < min_length || static_cast<uint64_t>(length) > max_length ||
        static_cast<uint64_t>(length) > remaining()) {
      fail(std::string(what_) + ": string length out of range");
    }
    std::string out(static_cast<size_t>(length), '\0');
    if (length > 0) {
      stream_.read(&out[0], length);
      if (stream_.fail()) fail(std::string(what_) + ": read failed");
    }
    return out;
  }

  void skip(uint64_t count) {
    require(count);
    stream_.seekg(static_cast<std::streamoff>(count), std::ios_base::cur);
    if (stream_.fail()) fail(std::string(what_) + ": seek failed");
  }

  void seek(uint64_t position) {
    if (position > end_) fail(std::string(what_) + ": seek past end");
    stream_.clear();
    stream_.seekg(static_cast<std::streamoff>(position), std::ios_base::beg);
    if (stream_.fail()) fail(std::string(what_) + ": seek failed");
  }

  uint64_t end() const { return end_; }

 private:
  std::istream &stream_;
  uint64_t end_;
  const char *what_;
};

constexpr uint64_t kVectorStateBytes = sizeof(float) + sizeof(int64_t);  // 12
constexpr uint64_t kArcBytes = 4 * sizeof(int32_t);                      // 16
constexpr uint64_t kConstStateBytes = 5 * sizeof(uint32_t);              // 20
constexpr uint64_t kMaxTypeNameLength = 64;
constexpr int32_t kSymbolTableMagicNumber = 2125658996;
constexpr uint64_t kAlignment = fst::MappedFile::kArchAlignment;

// Reads and validates an FST header (`FstHeader::Read`'s layout) from the
// current position, never past `max_end`. Only the `vector` and `const`
// types are accepted; everything else, including the types OpenFST would
// `dlopen` a shared object for, is refused here. The arc type is required
// to be `standard` unless `require_standard_arcs` is false (the FAR open
// peek, which reports it to the Rust side instead).
void read_fst_header_bounded(std::istream &stream, uint64_t max_end,
                             fst::FstHeader &header,
                             bool require_standard_arcs) {
  BoundedReader reader(stream, max_end, "FST header");
  if (reader.read<int32_t>() != fst::kFstMagicNumber) {
    fail("FST header: bad magic number");
  }
  const std::string fst_type = reader.read_string(
      std::min<uint64_t>(reader.remaining(), kMaxTypeNameLength), 1);
  if (fst_type != "vector" && fst_type != "const") {
    fail("FST type \"" + fst_type +
         "\" is not supported (only vector and const)");
  }
  const std::string arc_type = reader.read_string(
      std::min<uint64_t>(reader.remaining(), kMaxTypeNameLength), 1);
  if (require_standard_arcs && arc_type != "standard") {
    fail("arc type \"" + arc_type + "\" is not supported (only standard)");
  }
  const int32_t version = reader.read<int32_t>();
  const uint32_t flags = reader.read<uint32_t>();
  const uint64_t properties = reader.read<uint64_t>();
  const int64_t start = reader.read<int64_t>();
  const int64_t num_states = reader.read<int64_t>();
  const int64_t num_arcs = reader.read<int64_t>();
  const uint64_t remaining = reader.remaining();
  constexpr int64_t kMaxId = std::numeric_limits<int32_t>::max();
  if (!(start == fst::kNoStateId || (start >= 0 && start <= kMaxId))) {
    fail("FST header: start state out of range");
  }
  if (fst_type == "vector") {
    if (version < 2) fail("FST header: obsolete vector FST version");
    // Divide rather than multiply so a huge count cannot wrap the
    // comparison.
    if (!(num_states == fst::kNoStateId ||
          (num_states >= 0 && num_states <= kMaxId &&
           static_cast<uint64_t>(num_states) <=
               remaining / kVectorStateBytes))) {
      fail("FST header: state count out of range");
    }
    if (num_states >= 0 && start != fst::kNoStateId && start >= num_states) {
      fail("FST header: start state out of range");
    }
    if (!(num_arcs == fst::kNoStateId ||
          (num_arcs >= 0 &&
           static_cast<uint64_t>(num_arcs) <= remaining / kArcBytes))) {
      fail("FST header: arc count out of range");
    }
  } else {
    if (version != 1 && version != 2) {
      fail("FST header: unsupported const FST version");
    }
    if (num_states < 0 || num_states > kMaxId) {
      fail("FST header: state count out of range");
    }
    if (num_arcs < 0 ||
        num_arcs > static_cast<int64_t>(std::numeric_limits<uint32_t>::max()) ||
        static_cast<uint64_t>(num_states) * kConstStateBytes +
                static_cast<uint64_t>(num_arcs) * kArcBytes >
            remaining) {
      fail("FST header: state or arc count out of range");
    }
    if (start != fst::kNoStateId && start >= num_states) {
      fail("FST header: start state out of range");
    }
  }
  header.SetFstType(fst_type);
  header.SetArcType(arc_type);
  header.SetVersion(version);
  header.SetFlags(flags);
  header.SetProperties(properties);
  header.SetStart(start);
  header.SetNumStates(num_states);
  header.SetNumArcs(num_arcs);
}

// Validates the bounds of one serialized `SymbolTable` (`SymbolTable::Read`'s
// layout) from the current position, never past `max_end`, leaving the
// stream after it.
void validate_symbol_table_bounded(std::istream &stream, uint64_t max_end) {
  BoundedReader reader(stream, max_end, "symbol table");
  if (reader.read<int32_t>() != kSymbolTableMagicNumber) {
    fail("symbol table: bad magic number");
  }
  reader.read_string(reader.remaining(), 0);  // name
  reader.read<int64_t>();                     // available key
  const int64_t size = reader.read<int64_t>();
  // Each entry is at least a length and a key. Divide rather than multiply
  // so a huge count cannot wrap the comparison.
  if (size < 0 || static_cast<uint64_t>(size) >
                      reader.remaining() / (sizeof(int32_t) + sizeof(int64_t))) {
    fail("symbol table: size out of range");
  }
  for (int64_t i = 0; i < size; ++i) {
    reader.read_string(reader.remaining(), 0);
    reader.read<int64_t>();
  }
}

// Skips the alignment padding `AlignInput` would consume.
void skip_alignment(BoundedReader &reader) {
  const uint64_t position = reader.position();
  const uint64_t padding = (kAlignment - position % kAlignment) % kAlignment;
  if (padding > 0) reader.skip(padding);
}

// Walks the serialized body of a `vector` or `const` FST, checking every
// count against the bytes that remain before OpenFST's reader turns it
// into an allocation or an index. Leaves the stream wherever it ends.
void validate_body_bounded(std::istream &stream, uint64_t max_end,
                           const fst::FstHeader &header) {
  BoundedReader reader(stream, max_end, "FST body");
  if (header.FstType() == "vector") {
    // Without a state count OpenFST reads states until the stream ends,
    // which inside an archive means into the next entry.
    if (header.NumStates() == fst::kNoStateId) {
      fail("FST body: vector FST without a state count is not supported");
    }
    const int64_t num_states = header.NumStates();
    for (int64_t state = 0; state < num_states; ++state) {
      const float final_weight = reader.read<float>();
      (void)final_weight;  // `validate_fst` checks membership after the read.
      const int64_t num_arcs = reader.read<int64_t>();
      if (num_arcs < 0 ||
          static_cast<uint64_t>(num_arcs) > reader.remaining() / kArcBytes) {
        fail("FST body: arc count of state " + std::to_string(state) +
             " out of range");
      }
      reader.skip(static_cast<uint64_t>(num_arcs) * kArcBytes);
    }
    return;
  }
  const bool aligned = (header.GetFlags() & fst::FstHeader::IS_ALIGNED) ||
                       header.Version() == 1;
  if (aligned) skip_alignment(reader);
  const uint64_t num_states = static_cast<uint64_t>(header.NumStates());
  const uint64_t num_arcs = static_cast<uint64_t>(header.NumArcs());
  if (num_states > reader.remaining() / kConstStateBytes) {
    fail("FST body: state table out of range");
  }
  for (uint64_t state = 0; state < num_states; ++state) {
    const float final_weight = reader.read<float>();
    const uint32_t pos = reader.read<uint32_t>();
    const uint32_t narcs = reader.read<uint32_t>();
    const uint32_t niepsilons = reader.read<uint32_t>();
    const uint32_t noepsilons = reader.read<uint32_t>();
    if (static_cast<uint64_t>(pos) + static_cast<uint64_t>(narcs) > num_arcs) {
      fail("FST body: arcs of state " + std::to_string(state) +
           " out of range");
    }
    // A state cannot have more epsilon arcs than arcs. `validate_fst`
    // checks the counts against the labels once the arcs are readable.
    if (niepsilons > narcs || noepsilons > narcs) {
      fail("FST body: state " + std::to_string(state) +
           " claims more epsilon arcs (" + std::to_string(niepsilons) +
           " input, " + std::to_string(noepsilons) + " output) than its " +
           std::to_string(narcs) + " arcs");
    }
    if (!TropicalWeight(final_weight).Member()) {
      fail("FST body: state " + std::to_string(state) +
           " has a non-member final weight");
    }
  }
  if (aligned) skip_alignment(reader);
  if (num_arcs > reader.remaining() / kArcBytes) {
    fail("FST body: arc table out of range");
  }
}

// One FST read out of an archive entry: exactly one of the two is set.
struct LoadedFst {
  std::unique_ptr<StdVectorFst> vector;
  std::unique_ptr<fst::ConstFst<StdArc>> constant;
};

// Reads the FST stored at `fst_start` (just after the entry's key), never
// reading past `max_end`: header, symbol tables and body are bounds-checked
// first, then OpenFST's concrete reader for the type runs on the same
// bytes, and the result is validated.
LoadedFst read_fst_bounded(std::istream &stream, uint64_t fst_start,
                           uint64_t max_end, const std::string &key,
                           CerrCapture &capture) {
  BoundedReader reader(stream, max_end, "FAR entry");
  reader.seek(fst_start);
  fst::FstHeader header;
  read_fst_header_bounded(stream, max_end, header, true);
  const uint64_t after_header = reader.position();
  // The stored property bits are untrusted: OpenFST's `Properties(mask,
  // true)` returns a bit it already knows without testing it, so a forged
  // `kAcyclic` would send path enumeration into a cycle and a forged
  // `kILabelSorted` would hand composition an unsorted FST. Keep only the
  // bits the concrete type guarantees (and `kError`, which must survive);
  // everything else is recomputed on demand from the arcs.
  const uint64_t static_bits = header.FstType() == "vector"
                                   ? (fst::kExpanded | fst::kMutable)
                                   : fst::kExpanded;
  header.SetProperties((header.Properties() & fst::kError) | static_bits);
  if (header.GetFlags() & fst::FstHeader::HAS_ISYMBOLS) {
    validate_symbol_table_bounded(stream, max_end);
  }
  if (header.GetFlags() & fst::FstHeader::HAS_OSYMBOLS) {
    validate_symbol_table_bounded(stream, max_end);
  }
  validate_body_bounded(stream, max_end, header);
  // `FstImpl::ReadHeader` (fst.h) copies `*options.header` instead of
  // reading the header from the stream, then reads the symbol tables and
  // body from the current position, so resume just after the header with
  // the stripped copy.
  reader.seek(after_header);
  fst::FstReadOptions options(key);
  options.header = &header;
  // Never `mmap`: the stream is a file opened by this bridge or memory.
  options.mode = fst::FstReadOptions::READ;
  LoadedFst loaded;
  if (header.FstType() == "vector") {
    loaded.vector.reset(StdVectorFst::Read(stream, options));
    if (loaded.vector == nullptr) {
      fail("cannot read FAR entry " + key, capture);
    }
    validate_fst(*loaded.vector, "FAR entry read", capture);
  } else {
    loaded.constant.reset(fst::ConstFst<StdArc>::Read(stream, options));
    if (loaded.constant == nullptr) {
      fail("cannot read FAR entry " + key, capture);
    }
    validate_fst(*loaded.constant, "FAR entry read", capture);
  }
  if (stream.fail()) fail("cannot read FAR entry " + key + ": stream error");
  return loaded;
}

// Parses and bounds-checks the key index of an sttable (layout in
// sttable.h: magic, version, entries of [key, FST], then the entry offsets
// and their count as int64s at the end) of `total_size` bytes, filling
// `far.entries`, `far.entries_end` and `far.arc_type`. Throws on anything
// that is not a well-formed sttable.
void index_sttable(std::istream &stream, uint64_t total_size, FarReader &far) {
  constexpr uint64_t header_size = 2 * sizeof(int32_t);
  if (total_size < header_size + sizeof(int64_t)) {
    fail("truncated sttable FAR");
  }
  BoundedReader reader(stream, total_size, "sttable FAR");
  reader.seek(0);
  const int32_t magic = reader.read<int32_t>();
  if (magic != fst::kSTTableMagicNumber) {
    if (magic == fst::kSTListMagicNumber) {
      fail("stlist FAR archives are not supported; only sttable archives are "
           "supported");
    }
    if (magic == fst::kFstMagicNumber) {
      fail("single-FST FAR archives are not supported; only sttable archives "
           "are supported");
    }
    fail("not an sttable FAR (bad magic number)");
  }
  if (reader.read<int32_t>() != fst::kSTTableFileVersion) {
    fail("unsupported sttable version");
  }
  reader.seek(total_size - sizeof(int64_t));
  const int64_t num_entries = reader.read<int64_t>();
  // Divide rather than multiply so a huge count cannot wrap the comparison.
  const uint64_t offset_table_capacity =
      (total_size - header_size - sizeof(int64_t)) / sizeof(int64_t);
  if (num_entries < 0 ||
      static_cast<uint64_t>(num_entries) > offset_table_capacity) {
    fail("truncated or corrupt sttable FAR (entry count)");
  }
  // The entries occupy [header_size, entries_end); the offset table and the
  // count follow.
  const uint64_t entries_end =
      total_size - sizeof(int64_t) * (static_cast<uint64_t>(num_entries) + 1);
  std::vector<int64_t> positions(static_cast<size_t>(num_entries));
  reader.seek(entries_end);
  for (int64_t &position : positions) position = reader.read<int64_t>();

  far.entries.clear();
  far.entries.reserve(positions.size());
  for (const int64_t position : positions) {
    if (position < 0 || static_cast<uint64_t>(position) < header_size ||
        static_cast<uint64_t>(position) >= entries_end) {
      fail("corrupt sttable FAR (entry offset out of range)");
    }
    BoundedReader entry(stream, entries_end, "sttable FAR entry key");
    entry.seek(static_cast<uint64_t>(position));
    const uint64_t remaining = entries_end - static_cast<uint64_t>(position);
    if (remaining < sizeof(int32_t)) fail("corrupt sttable FAR (entry key)");
    const std::string key = entry.read_string(remaining - sizeof(int32_t), 1);
    if (!far.entries.empty() && key <= far.entries.back().first) {
      fail("corrupt sttable FAR (keys out of order)");
    }
    far.entries.emplace_back(key, position);
  }
  far.entries_end = entries_end;
  far.far_type = 0;
  far.arc_type = "standard";
  // The arc type comes from the first entry's FST header, as FarHeader does;
  // the header is validated now so a bad archive fails on open.
  if (!far.entries.empty()) {
    const auto &first = far.entries.front();
    BoundedReader entry(stream, entries_end, "sttable FAR entry");
    entry.seek(static_cast<uint64_t>(first.second) + sizeof(int32_t) +
               first.first.size());
    fst::FstHeader header;
    read_fst_header_bounded(stream, entries_end, header, false);
    far.arc_type = header.ArcType();
  }
}

const std::pair<std::string, int64_t> *find_entry(const FarReader &far,
                                                  rust::Str key) {
  const std::string_view wanted(key.data(), key.size());
  const auto entry = std::lower_bound(
      far.entries.begin(), far.entries.end(), wanted,
      [](const std::pair<std::string, int64_t> &entry, std::string_view key) {
        return entry.first < key;
      });
  if (entry == far.entries.end() || entry->first != wanted) return nullptr;
  return &*entry;
}

// Reads one entry; null result when the key is absent. Locks the mutex only
// for a file-backed archive, whose stream has a cursor.
std::unique_ptr<LoadedFst> read_entry(const FarReader &far, rust::Str key,
                                      CerrCapture &capture) {
  const auto *entry = find_entry(far, key);
  if (entry == nullptr) return nullptr;
  const uint64_t fst_start = static_cast<uint64_t>(entry->second) +
                             sizeof(int32_t) + entry->first.size();
  if (far.file == nullptr) {
    MemoryStreamBuffer buffer(far.bytes.data(), far.bytes.size());
    std::istream stream(&buffer);
    return std::make_unique<LoadedFst>(read_fst_bounded(
        stream, fst_start, far.entries_end, entry->first, capture));
  }
  std::lock_guard<std::mutex> lock(far.mutex);
  far.file->clear();
  auto loaded = std::make_unique<LoadedFst>(read_fst_bounded(
      *far.file, fst_start, far.entries_end, entry->first, capture));
  far.file->clear();
  return loaded;
}

// --- shared algorithm pieces -------------------------------------------------------

// `fst::Prune` with its shortest distances computed and checked first, so a
// lattice with a negative cycle (whose distances never converge) is an
// error rather than undefined pruning.
void checked_prune(StdVectorFst &target, float threshold, float delta,
                   const char *operation, CerrCapture &capture) {
  check_weight(threshold, operation);
  check_delta(delta, operation);
  check(target, operation, capture);
  if (target.NumStates() == 0 || target.Start() == fst::kNoStateId) return;
  std::vector<TropicalWeight> distance;
  fst::ShortestDistance(target, &distance, /*reverse=*/true, delta);
  for (const TropicalWeight &weight : distance) {
    if (!weight.Member()) {
      fail(std::string(operation) +
           ": shortest distance failed: non-member weight (possible negative "
           "cycle)");
    }
  }
  fst::PruneOptions<StdArc, fst::AnyArcFilter<StdArc>> options;
  options.weight_threshold = TropicalWeight(threshold);
  options.distance = &distance;
  options.delta = delta;
  fst::Prune(&target, options);
  check(target, operation, capture);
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

void initialize() {
  install_cerr_router();
  clear_fatal_errors();
}

// Runs at static-initialization time so the flag is clear and the router is
// in place even if a caller reaches OpenFST before `initialize()`;
// `initialize()` repeats it to guard against link order.
[[maybe_unused]] const bool kFlagsCleared = (initialize(), true);

// --- FAR ------------------------------------------------------------------

std::unique_ptr<FarReader> far_open(rust::Slice<const uint8_t> path) {
  CerrCapture capture;
  const std::string source = to_string(path);
  if (source.empty()) fail("FAR path must not be empty");
  auto file = std::make_unique<std::ifstream>(
      source, std::ios_base::in | std::ios_base::binary);
  if (!*file) fail("cannot open " + source);
  file->seekg(0, std::ios_base::end);
  const std::streamoff end = file->tellg();
  if (end < 0 || file->fail()) {
    fail("cannot determine the size of " + source +
         " (not a seekable regular file)");
  }
  auto handle = std::make_unique<FarReader>();
  index_sttable(*file, static_cast<uint64_t>(end), *handle);
  file->clear();
  handle->file = std::move(file);
  return handle;
}

std::unique_ptr<FarReader> far_open_bytes(rust::Slice<const uint8_t> bytes) {
  CerrCapture capture;
  auto handle = std::make_unique<FarReader>();
  handle->bytes.assign(bytes.begin(), bytes.end());
  MemoryStreamBuffer buffer(handle->bytes.data(), handle->bytes.size());
  std::istream stream(&buffer);
  index_sttable(stream, handle->bytes.size(), *handle);
  return handle;
}

uint8_t far_type(const FarReader &reader) { return reader.far_type; }

rust::String far_arc_type(const FarReader &reader) {
  return rust::String(reader.arc_type);
}

rust::Vec<Bytes> far_entry_names(const FarReader &reader) {
  rust::Vec<Bytes> names;
  names.reserve(reader.entries.size());
  for (const auto &entry : reader.entries) {
    Bytes key;
    key.data = to_bytes(entry.first);
    names.push_back(std::move(key));
  }
  return names;
}

bool far_contains(const FarReader &reader, rust::Str key) {
  return find_entry(reader, key) != nullptr;
}

std::unique_ptr<FstHandle> far_get(const FarReader &reader, rust::Str key) {
  CerrCapture capture;
  auto loaded = read_entry(reader, key, capture);
  if (loaded == nullptr) return nullptr;
  if (loaded->vector != nullptr) return wrap(std::move(loaded->vector));
  auto copy = std::make_unique<StdVectorFst>(*loaded->constant);
  check(*copy, "FAR entry copy", capture);
  return wrap(std::move(copy));
}

std::unique_ptr<FstHandle> far_get_sorted(const FarReader &reader,
                                          rust::Str key, bool by_input) {
  CerrCapture capture;
  auto loaded = read_entry(reader, key, capture);
  if (loaded == nullptr) return nullptr;
  const uint64_t sorted = by_input ? fst::kILabelSorted : fst::kOLabelSorted;
  if (loaded->constant != nullptr) {
    if (loaded->constant->Properties(sorted, true) & sorted) {
      return wrap_const(std::move(loaded->constant));
    }
    loaded->vector = std::make_unique<StdVectorFst>(*loaded->constant);
    loaded->constant.reset();
    check(*loaded->vector, "FAR entry copy", capture);
  }
  StdVectorFst &vector = *loaded->vector;
  if (!(vector.Properties(sorted, true) & sorted)) {
    if (by_input) {
      fst::ArcSort(&vector, fst::ILabelCompare<StdArc>());
    } else {
      fst::ArcSort(&vector, fst::OLabelCompare<StdArc>());
    }
    check(vector, "arc sort", capture);
  }
  auto constant = std::make_unique<fst::ConstFst<StdArc>>(vector);
  check(*constant, "ConstFst conversion", capture);
  return wrap_const(std::move(constant));
}

// --- FST construction and inspection ----------------------------------------

std::unique_ptr<FstHandle> fst_new() {
  return wrap(std::make_unique<StdVectorFst>());
}

std::unique_ptr<FstHandle> fst_linear(rust::Slice<const int32_t> labels) {
  if (labels.size() >=
      static_cast<size_t>(std::numeric_limits<int32_t>::max())) {
    fail("linear FST: too many labels for 32-bit state ids");
  }
  for (const int32_t label : labels) {
    if (label <= 0) {
      fail("linear FST: label " + std::to_string(label) +
           " is not positive");
    }
  }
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
  // A copy carries the source's error bit, which the Rust side inspects.
  return wrap(std::make_unique<StdVectorFst>(*fst.fst));
}

std::unique_ptr<FstHandle> fst_to_const(const FstHandle &fst) {
  CerrCapture capture;
  auto constant = std::make_unique<fst::ConstFst<StdArc>>(*fst.fst);
  check(*constant, "ConstFst conversion", capture);
  return wrap_const(std::move(constant));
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

rust::Vec<Arc> fst_arcs(const FstHandle &fst, int32_t state) {
  check_state(fst, state, "arcs");
  rust::Vec<Arc> out;
  out.reserve(fst.fst->NumArcs(state));
  for (fst::ArcIterator<StdExpandedFst> arcs(*fst.fst, state); !arcs.Done();
       arcs.Next()) {
    out.push_back(to_arc(arcs.Value()));
  }
  return out;
}

uint64_t fst_num_arcs_total(const FstHandle &fst) {
  uint64_t total = 0;
  const int32_t num_states = fst.fst->NumStates();
  for (int32_t state = 0; state < num_states; ++state) {
    total += fst.fst->NumArcs(state);
  }
  return total;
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
  StdVectorFst &target = mutable_fst(fst, "add state");
  if (target.NumStates() >= std::numeric_limits<int32_t>::max()) {
    fail("add state: state count would exceed the 32-bit limit");
  }
  return target.AddState();
}

void fst_set_start(FstHandle &fst, int32_t state) {
  check_state(fst, state, "set start");
  mutable_fst(fst, "set start").SetStart(state);
}

void fst_set_final(FstHandle &fst, int32_t state, float weight) {
  check_state(fst, state, "set final");
  check_weight(weight, "set final");
  mutable_fst(fst, "set final").SetFinal(state, TropicalWeight(weight));
}

void fst_add_arc(FstHandle &fst, int32_t state, Arc arc) {
  check_state(fst, state, "add arc");
  check_state(fst, arc.nextstate, "add arc (next state)");
  if (arc.ilabel < 0 || arc.olabel < 0) fail("add arc: negative label");
  check_weight(arc.weight, "add arc");
  mutable_fst(fst, "add arc")
      .AddArc(state, StdArc(arc.ilabel, arc.olabel, TropicalWeight(arc.weight),
                            arc.nextstate));
}

void fst_arc_sort(FstHandle &fst, bool by_input) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "arc sort");
  if (by_input) {
    fst::ArcSort(&target, fst::ILabelCompare<StdArc>());
  } else {
    fst::ArcSort(&target, fst::OLabelCompare<StdArc>());
  }
  check(target, "arc sort", capture);
}

void fst_rm_epsilon(FstHandle &fst) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "epsilon removal");
  fst::RmEpsilon(&target);
  check(target, "epsilon removal", capture);
}

void fst_prune(FstHandle &fst, float threshold) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "prune");
  checked_prune(target, threshold, fst::kDelta, "prune", capture);
}

void fst_project(FstHandle &fst, bool output) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "project");
  fst::Project(&target, output ? fst::ProjectType::OUTPUT
                               : fst::ProjectType::INPUT);
  check(target, "project", capture);
}

void fst_connect(FstHandle &fst) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "connect");
  fst::Connect(&target);
  check(target, "connect", capture);
}

// --- algorithms ---------------------------------------------------------------

std::unique_ptr<FstHandle> compose(const FstHandle &left,
                                   const FstHandle &right) {
  CerrCapture capture;
  auto out = std::make_unique<StdVectorFst>();
  fst::Compose(*left.fst, *right.fst, out.get());
  check(*out, "compose", capture);
  return wrap(std::move(out));
}

std::unique_ptr<FstHandle> shortest_path(const FstHandle &fst, int32_t n,
                                         bool unique) {
  CerrCapture capture;
  if (n < 0) fail("shortest path: negative path count");
  check(*fst.fst, "shortest path", capture);
  auto out = std::make_unique<StdVectorFst>();
  fst::ShortestPath(*fst.fst, out.get(), n, unique);
  validate_fst(*out, "shortest path", capture);
  return wrap(std::move(out));
}

PathSet enumerate_paths(const FstHandle &fst, int32_t limit) {
  CerrCapture capture;
  if (limit < 0) fail("path enumeration: negative limit");
  check(*fst.fst, "path enumeration", capture);
  if (!(fst.fst->Properties(fst::kAcyclic, true) & fst::kAcyclic)) {
    fail("path enumeration requires an acyclic FST");
  }
  return enumerate(*fst.fst, limit);
}

std::unique_ptr<NBestSearch> n_best_search(const FstHandle &lattice,
                                           float prune_threshold,
                                           int32_t state_cap, float delta) {
  CerrCapture capture;
  check(*lattice.fst, "n-best", capture);
  // A NaN threshold is not a member, so it cannot silently skip the prune.
  check_weight(prune_threshold, "n-best prune threshold");
  if (state_cap < 0) fail("n-best: negative state cap");
  check_delta(delta, "n-best");
  auto search = std::make_unique<NBestSearch>();
  StdVectorFst work(*lattice.fst);
  if (prune_threshold < std::numeric_limits<float>::infinity()) {
    checked_prune(work, prune_threshold, delta, "n-best prune", capture);
  }
  fst::RmEpsilon(&work);
  check(work, "n-best epsilon removal", capture);
  if (work.Start() == fst::kNoStateId) return search;

  // Label pairs become single symbols so that determinization keeps the
  // input/output alignment of every path. Epsilons were removed first
  // because the encoder maps the pair (0, 0) to a non-zero symbol.
  search->mapper = std::make_unique<fst::EncodeMapper<StdArc>>(
      fst::kEncodeLabels, fst::EncodeType::ENCODE);
  fst::Encode(&work, search->mapper.get());
  check(work, "n-best encode", capture);
  fst::ShortestPath(work, &search->best, 1);
  check(search->best, "n-best one-best", capture);
  fst::Decode(&search->best, *search->mapper);
  // `validate_fst` rather than `check`: a non-member weight that
  // `ShortestPath` produced from a bad lattice is caught here too.
  validate_fst(search->best, "n-best one-best", capture);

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
  check(lazy, "n-best determinize", capture);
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
    check(lazy, "n-best determinize", capture);
  }
  search->determinized_states = determinized.NumStates();
  return search;
}

PathSet n_best_one_best(const NBestSearch &search) {
  return enumerate(search.best, /*limit=*/1);
}

NBestOutcome n_best_paths(const NBestSearch &search, int32_t n) {
  CerrCapture capture;
  if (n < 0) fail("n-best: negative path count");
  NBestOutcome outcome;
  outcome.state_cap_exceeded = search.state_cap_exceeded;
  outcome.determinized_states = search.determinized_states;
  outcome.paths.path_offsets.push_back(0);
  if (search.determinized.Start() == fst::kNoStateId) return outcome;
  StdVectorFst paths;
  fst::ShortestPath(search.determinized, &paths, n, /*unique=*/false);
  check(paths, "n-best shortest path", capture);
  fst::Decode(&paths, *search.mapper);
  check(paths, "n-best decode", capture);
  outcome.paths = enumerate(paths, /*limit=*/0);
  return outcome;
}

bool n_best_state_cap_exceeded(const NBestSearch &search) {
  return search.state_cap_exceeded;
}

int32_t n_best_determinized_states(const NBestSearch &search) {
  return search.determinized_states;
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
  CerrCapture capture;
  check(*owned, "from_raw_vector_fst", capture);
  return wrap(std::move(owned));
}

}  // namespace openfst_rs
