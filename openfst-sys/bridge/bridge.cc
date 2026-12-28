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
#include <sstream>
#include <stdexcept>
#include <streambuf>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include <fst/arc-map.h>
#include <fst/arcfilter.h>
#include <fst/arcsort.h>
#include <fst/closure.h>
#include <fst/compose.h>
#include <fst/concat.h>
#include <fst/connect.h>
#include <fst/const-fst.h>
#include <fst/determinize.h>
#include <fst/difference.h>
#include <fst/encode.h>
#include <fst/equal.h>
#include <fst/equivalent.h>
#include <fst/extensions/far/stlist.h>
#include <fst/extensions/far/sttable.h>
#include <fst/intersect.h>
#include <fst/invert.h>
#include <fst/isomorphic.h>
#include <fst/minimize.h>
#include <fst/mutable-fst.h>
#include <fst/project.h>
#include <fst/properties.h>
#include <fst/prune.h>
#include <fst/push.h>
#include <fst/queue.h>
#include <fst/randgen.h>
#include <fst/relabel.h>
#include <fst/reverse.h>
#include <fst/reweight.h>
#include <fst/rmepsilon.h>
#include <fst/shortest-distance.h>
#include <fst/shortest-path.h>
#include <fst/statesort.h>
#include <fst/symbol-table.h>
#include <fst/topsort.h>
#include <fst/union.h>
#include <fst/util.h>
#include <fst/verify.h>

#include "src/ffi.rs.h"

namespace openfst_rs {

using fst::StdArc;
using fst::TropicalWeight;

// The Rust side mirrors every property bit of `fst/properties.h` as a
// literal; keep them honest.
static_assert(fst::kExpanded == 0x0000000000000001ULL, "kExpanded changed");
static_assert(fst::kMutable == 0x0000000000000002ULL, "kMutable changed");
static_assert(fst::kError == 0x0000000000000004ULL, "kError changed");
static_assert(fst::kAcceptor == 0x0000000000010000ULL, "kAcceptor changed");
static_assert(fst::kNotAcceptor == 0x0000000000020000ULL,
              "kNotAcceptor changed");
static_assert(fst::kIDeterministic == 0x0000000000040000ULL,
              "kIDeterministic changed");
static_assert(fst::kNonIDeterministic == 0x0000000000080000ULL,
              "kNonIDeterministic changed");
static_assert(fst::kODeterministic == 0x0000000000100000ULL,
              "kODeterministic changed");
static_assert(fst::kNonODeterministic == 0x0000000000200000ULL,
              "kNonODeterministic changed");
static_assert(fst::kEpsilons == 0x0000000000400000ULL, "kEpsilons changed");
static_assert(fst::kNoEpsilons == 0x0000000000800000ULL,
              "kNoEpsilons changed");
static_assert(fst::kIEpsilons == 0x0000000001000000ULL, "kIEpsilons changed");
static_assert(fst::kNoIEpsilons == 0x0000000002000000ULL,
              "kNoIEpsilons changed");
static_assert(fst::kOEpsilons == 0x0000000004000000ULL, "kOEpsilons changed");
static_assert(fst::kNoOEpsilons == 0x0000000008000000ULL,
              "kNoOEpsilons changed");
static_assert(fst::kILabelSorted == 0x0000000010000000ULL,
              "kILabelSorted changed");
static_assert(fst::kNotILabelSorted == 0x0000000020000000ULL,
              "kNotILabelSorted changed");
static_assert(fst::kOLabelSorted == 0x0000000040000000ULL,
              "kOLabelSorted changed");
static_assert(fst::kNotOLabelSorted == 0x0000000080000000ULL,
              "kNotOLabelSorted changed");
static_assert(fst::kWeighted == 0x0000000100000000ULL, "kWeighted changed");
static_assert(fst::kUnweighted == 0x0000000200000000ULL,
              "kUnweighted changed");
static_assert(fst::kCyclic == 0x0000000400000000ULL, "kCyclic changed");
static_assert(fst::kAcyclic == 0x0000000800000000ULL, "kAcyclic changed");
static_assert(fst::kInitialCyclic == 0x0000001000000000ULL,
              "kInitialCyclic changed");
static_assert(fst::kInitialAcyclic == 0x0000002000000000ULL,
              "kInitialAcyclic changed");
static_assert(fst::kTopSorted == 0x0000004000000000ULL, "kTopSorted changed");
static_assert(fst::kNotTopSorted == 0x0000008000000000ULL,
              "kNotTopSorted changed");
static_assert(fst::kAccessible == 0x0000010000000000ULL,
              "kAccessible changed");
static_assert(fst::kNotAccessible == 0x0000020000000000ULL,
              "kNotAccessible changed");
static_assert(fst::kCoAccessible == 0x0000040000000000ULL,
              "kCoAccessible changed");
static_assert(fst::kNotCoAccessible == 0x0000080000000000ULL,
              "kNotCoAccessible changed");
static_assert(fst::kString == 0x0000100000000000ULL, "kString changed");
static_assert(fst::kNotString == 0x0000200000000000ULL, "kNotString changed");
static_assert(fst::kWeightedCycles == 0x0000400000000000ULL,
              "kWeightedCycles changed");
static_assert(fst::kUnweightedCycles == 0x0000800000000000ULL,
              "kUnweightedCycles changed");
static_assert(fst::kFstProperties == 0x0000FFFFFFFF0007ULL,
              "kFstProperties changed");
static_assert(fst::kSTTableMagicNumber == 2125656924, "sttable magic changed");
static_assert(fst::kSTListMagicNumber == 5656924, "stlist magic changed");
static_assert(fst::kSTTableFileVersion == 1, "sttable version changed");
static_assert(fst::kSTListFileVersion == 1, "stlist version changed");
// The `kPush*` and `kEncode*` flag bytes mirror the literals in
// `openfst/src/ops.rs` (`PushOptions::flags` and `EncodeFlags::bits`).
static_assert(fst::kPushWeights == 0x01, "kPushWeights changed");
static_assert(fst::kPushLabels == 0x02, "kPushLabels changed");
static_assert(fst::kPushRemoveTotalWeight == 0x04,
              "kPushRemoveTotalWeight changed");
static_assert(fst::kPushRemoveCommonAffix == 0x08,
              "kPushRemoveCommonAffix changed");
static_assert(fst::kEncodeLabels == 0x01, "kEncodeLabels changed");
static_assert(fst::kEncodeWeights == 0x02, "kEncodeWeights changed");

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

// The bytes of a `rust::Vec<uint8_t>` as a std::string; an empty vector
// yields an empty string without touching its data pointer.
std::string to_string(const rust::Vec<uint8_t> &bytes) {
  if (bytes.empty()) return std::string();
  return std::string(reinterpret_cast<const char *>(bytes.data()),
                     bytes.size());
}

std::string to_string(rust::Str text) {
  return std::string(text.data(), text.size());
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

// The whole table as the Rust side holds it: name, next free key, entries.
SymbolTableData snapshot_table(const fst::SymbolTable &table) {
  SymbolTableData data;
  data.name = to_bytes(table.Name());
  data.available_key = table.AvailableKey();
  data.symbols = snapshot(&table);
  return data;
}

// An OpenFST table rebuilt from a Rust snapshot. `AddSymbol` keeps the
// first symbol of a duplicated key, as `SymbolTable::Read` does, and advances
// the next free key past every key added; a next free key beyond that (left
// behind by a removal on the Rust side) has no setter and is recomputed.
std::unique_ptr<fst::SymbolTable> to_symbol_table(const SymbolTableData &data,
                                                  const char *operation) {
  auto table = std::make_unique<fst::SymbolTable>(to_string(data.name));
  for (const Symbol &symbol : data.symbols) {
    if (symbol.label < 0) {
      fail(std::string(operation) + ": negative label " +
           std::to_string(symbol.label));
    }
    table->AddSymbol(to_string(symbol.name), symbol.label);
  }
  return table;
}

// The whole of `stream`, which must be seekable, as its byte count; leaves
// the stream at the beginning.
uint64_t stream_size(std::istream &stream, const std::string &source) {
  stream.seekg(0, std::ios_base::end);
  const std::streamoff end = stream.tellg();
  if (end < 0 || stream.fail()) {
    fail("cannot determine the size of " + source +
         " (not a seekable regular file)");
  }
  stream.clear();
  stream.seekg(0, std::ios_base::beg);
  if (stream.fail()) fail("cannot rewind " + source);
  return static_cast<uint64_t>(end);
}

// A file opened for binary reading, or an error naming it.
std::unique_ptr<std::ifstream> open_for_reading(const std::string &source) {
  if (source.empty()) fail("path must not be empty");
  auto file = std::make_unique<std::ifstream>(
      source, std::ios_base::in | std::ios_base::binary);
  if (!*file) fail("cannot open " + source);
  return file;
}

// A file opened for binary writing (truncated), or an error naming it.
std::ofstream open_for_writing(const std::string &sink) {
  if (sink.empty()) fail("path must not be empty");
  std::ofstream file(sink, std::ios_base::out | std::ios_base::binary |
                               std::ios_base::trunc);
  if (!file) fail("cannot create " + sink);
  return file;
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
  reader.skip(num_arcs * kArcBytes);
}

// One FST read out of a stream: exactly one of the two is set. `end` is
// the stream position just after the serialized FST, where the next entry
// of an archive without an index (`stlist`) starts.
struct LoadedFst {
  std::unique_ptr<StdVectorFst> vector;
  std::unique_ptr<fst::ConstFst<StdArc>> constant;
  uint64_t end = 0;
};

// Reads the FST stored at `fst_start` (just after an archive entry's key, or
// 0 for a standalone file), never reading past `max_end`: header, symbol
// tables and body are bounds-checked first, then OpenFST's concrete reader
// for the type runs on the same bytes, and the result is validated. `what`
// names the source in messages ("FAR entry", "FST file").
LoadedFst read_fst_bounded(std::istream &stream, uint64_t fst_start,
                           uint64_t max_end, const std::string &key,
                           CerrCapture &capture,
                           const char *what = "FAR entry") {
  BoundedReader reader(stream, max_end, what);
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
  LoadedFst loaded;
  loaded.end = reader.position();
  // `FstImpl::ReadHeader` (fst.h) copies `*options.header` instead of
  // reading the header from the stream, then reads the symbol tables and
  // body from the current position, so resume just after the header with
  // the stripped copy.
  reader.seek(after_header);
  fst::FstReadOptions options(key);
  options.header = &header;
  // Never `mmap`: the stream is a file opened by this bridge or memory.
  options.mode = fst::FstReadOptions::READ;
  const std::string cannot_read = "cannot read " + std::string(what) + " " + key;
  const std::string operation = std::string(what) + " read";
  if (header.FstType() == "vector") {
    loaded.vector.reset(StdVectorFst::Read(stream, options));
    if (loaded.vector == nullptr) fail(cannot_read, capture);
    validate_fst(*loaded.vector, operation.c_str(), capture);
  } else {
    loaded.constant.reset(fst::ConstFst<StdArc>::Read(stream, options));
    if (loaded.constant == nullptr) fail(cannot_read, capture);
    validate_fst(*loaded.constant, operation.c_str(), capture);
  }
  if (stream.fail()) fail(cannot_read + ": stream error");
  return loaded;
}

// The loaded FST as a mutable `VectorFst` handle, copying a `ConstFst`.
std::unique_ptr<FstHandle> to_vector_handle(LoadedFst loaded,
                                            CerrCapture &capture) {
  if (loaded.vector != nullptr) return wrap(std::move(loaded.vector));
  auto copy = std::make_unique<StdVectorFst>(*loaded.constant);
  check(*copy, "ConstFst to VectorFst copy", capture);
  return wrap(std::move(copy));
}

// The loaded FST as a `ConstFst` handle arc-sorted by input (`by_input`) or
// output label. A `ConstFst` already sorted that way is used as read,
// without a copy; anything else is sorted (if needed) and frozen once.
std::unique_ptr<FstHandle> to_sorted_handle(LoadedFst loaded, bool by_input,
                                            CerrCapture &capture) {
  const uint64_t sorted = by_input ? fst::kILabelSorted : fst::kOLabelSorted;
  if (loaded.constant != nullptr) {
    if (loaded.constant->Properties(sorted, true) & sorted) {
      return wrap_const(std::move(loaded.constant));
    }
    loaded.vector = std::make_unique<StdVectorFst>(*loaded.constant);
    loaded.constant.reset();
    check(*loaded.vector, "ConstFst to VectorFst copy", capture);
  }
  StdVectorFst &vector = *loaded.vector;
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

// A standalone `.fst` file or byte string: one FST from position 0 to the
// end of the stream.
LoadedFst read_standalone_fst(std::istream &stream, uint64_t size,
                              const std::string &source,
                              CerrCapture &capture) {
  return read_fst_bounded(stream, 0, size, source, capture, "FST file");
}

LoadedFst read_fst_from_file(rust::Slice<const uint8_t> path,
                             CerrCapture &capture) {
  const std::string source = to_string(path);
  auto file = open_for_reading(source);
  const uint64_t size = stream_size(*file, source);
  return read_standalone_fst(*file, size, source, capture);
}

LoadedFst read_fst_from_bytes(rust::Slice<const uint8_t> bytes,
                              CerrCapture &capture) {
  MemoryStreamBuffer buffer(bytes.data(), bytes.size());
  std::istream stream(&buffer);
  return read_standalone_fst(stream, bytes.size(), "<bytes>", capture);
}

// Serializes `fst` with OpenFST's own writer for its type, refusing an FST
// in the error state.
void write_fst(const FstHandle &fst, std::ostream &stream,
               const std::string &sink, CerrCapture &capture) {
  check(*fst.fst, "FST write", capture);
  const fst::FstWriteOptions options(sink);
  if (!fst.fst->Write(stream, options)) {
    fail("cannot write FST to " + sink, capture);
  }
  stream.flush();
  if (stream.fail()) fail("cannot write FST to " + sink + ": stream error");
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
  if (reader.read<int32_t>() != fst::kSTTableMagicNumber) {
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

constexpr uint64_t kArchiveHeaderSize = 2 * sizeof(int32_t);

// Checks the header of an stlist (layout in stlist.h: magic, version, then
// entries of [key, FST] ended by an empty key) of `total_size` bytes. There
// is no index: only the first entry's key and FST header are looked at
// now, for the arc type; the entries are walked by `far_iter_next`.
void index_stlist(std::istream &stream, uint64_t total_size, FarReader &far) {
  BoundedReader reader(stream, total_size, "stlist FAR");
  reader.seek(0);
  if (reader.read<int32_t>() != fst::kSTListMagicNumber) {
    fail("not an stlist FAR (bad magic number)");
  }
  if (reader.read<int32_t>() != fst::kSTListFileVersion) {
    fail("unsupported stlist version");
  }
  far.entries.clear();
  far.entries_end = total_size;
  far.far_type = 1;
  far.arc_type = "standard";
  // The sentinel (an empty key) may come first: an empty archive.
  const std::string key = reader.read_string(reader.remaining(), 0);
  if (key.empty()) return;
  fst::FstHeader header;
  read_fst_header_bounded(stream, total_size, header, false);
  far.arc_type = header.ArcType();
}

// Parses an archive of `total_size` bytes by its magic number.
void index_archive(std::istream &stream, uint64_t total_size, FarReader &far) {
  if (total_size < kArchiveHeaderSize) fail("truncated FAR");
  BoundedReader reader(stream, total_size, "FAR");
  reader.seek(0);
  const int32_t magic = reader.read<int32_t>();
  if (magic == fst::kSTTableMagicNumber) {
    index_sttable(stream, total_size, far);
  } else if (magic == fst::kSTListMagicNumber) {
    index_stlist(stream, total_size, far);
  } else if (magic == fst::kFstMagicNumber) {
    fail("single-FST FAR archives cannot be opened as a FAR; read the file "
         "with Fst::read_file or Fst::read_bytes instead (only sttable and "
         "stlist archives can be opened)");
  } else {
    fail("not an sttable or stlist FAR (bad magic number)");
  }
}

void require_sttable(const FarReader &far, const char *operation) {
  if (far.far_type != 0) {
    fail(std::string(operation) +
         ": random access by key and index listing require an sttable FAR; "
         "this is an stlist, whose entries can only be streamed in order "
         "with Far::iter()");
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

// Runs `read(stream)` on the archive's bytes: on a fresh memory stream for a
// bytes-backed archive, or on the file under the mutex (whose stream has a
// cursor) for a file-backed one. The result is `read`'s.
template <class Read>
auto with_stream(const FarReader &far, Read read) -> decltype(read(
    std::declval<std::istream &>())) {
  if (far.file == nullptr) {
    MemoryStreamBuffer buffer(far.bytes.data(), far.bytes.size());
    std::istream stream(&buffer);
    return read(stream);
  }
  std::lock_guard<std::mutex> lock(far.mutex);
  // Cleared before as well as after: a failed read leaves fail bits behind.
  far.file->clear();
  auto result = read(*far.file);
  far.file->clear();
  return result;
}

// Reads the sttable entry `entry` (a key and the offset of that key).
LoadedFst read_entry_at(const FarReader &far,
                        const std::pair<std::string, int64_t> &entry,
                        CerrCapture &capture) {
  const uint64_t fst_start = static_cast<uint64_t>(entry.second) +
                             sizeof(int32_t) + entry.first.size();
  return with_stream(far, [&](std::istream &stream) {
    return read_fst_bounded(stream, fst_start, far.entries_end, entry.first,
                            capture);
  });
}

// Reads one sttable entry by key; null result when the key is absent.
std::unique_ptr<LoadedFst> read_entry(const FarReader &far, rust::Str key,
                                      CerrCapture &capture) {
  const auto *entry = find_entry(far, key);
  if (entry == nullptr) return nullptr;
  return std::make_unique<LoadedFst>(read_entry_at(far, *entry, capture));
}

// Advances an sttable cursor to its next entry; false once past the last.
bool next_sttable_entry(const FarReader &far, FarIterState &state,
                        CerrCapture &capture) {
  if (state.index >= far.entries.size()) return false;
  const auto &entry = far.entries[state.index];
  ++state.index;
  state.key = entry.first;
  state.fst = to_vector_handle(read_entry_at(far, entry, capture), capture);
  return true;
}

// Advances an stlist cursor to the entry whose key starts at `state.cursor`;
// false at the sentinel. Keys must not decrease, as `STListWriter` wrote
// them; a truncated stream (no sentinel) is an error, not an end.
bool next_stlist_entry(const FarReader &far, FarIterState &state,
                       CerrCapture &capture) {
  return with_stream(far, [&](std::istream &stream) {
    BoundedReader reader(stream, far.entries_end, "stlist FAR entry");
    reader.seek(state.cursor);
    const std::string key = reader.read_string(reader.remaining(), 0);
    if (key.empty()) return false;
    if (key < state.last_key) fail("corrupt stlist FAR (keys out of order)");
    const uint64_t fst_start = reader.position();
    LoadedFst loaded =
        read_fst_bounded(stream, fst_start, far.entries_end, key, capture);
    state.cursor = loaded.end;
    state.last_key = key;
    state.key = key;
    state.fst = to_vector_handle(std::move(loaded), capture);
    return true;
  });
}

// Writes the archive trailer once; `writer` accepts nothing afterwards.
void finish_writer(FarWriter &writer) {
  if (writer.finished) return;
  writer.finished = true;
  if (writer.stlist) {
    fst::WriteType(writer.stream, std::string());
  } else {
    fst::WriteType(writer.stream, writer.positions);
    fst::WriteType(writer.stream, static_cast<int64_t>(writer.positions.size()));
  }
  writer.stream.flush();
  if (writer.stream.fail()) {
    fail("FAR write: cannot write the archive trailer");
  }
}

// --- shared algorithm pieces -------------------------------------------------------

// Shortest distances of `fst` (to the final states when `reverse`), every
// one checked to be a semiring member: an FST with a negative cycle, whose
// distances never converge, is an error rather than a vector of `NaN`s.
// `first_path` is passed through to OpenFST's options (it stops the
// computation at the first final state reached, meaningful for the tropical
// semiring only when every weight is non-negative). The vector may be
// shorter than the state count: states never reached have no entry.
std::vector<TropicalWeight> checked_shortest_distance(
    const fst::Fst<StdArc> &fst, bool reverse, float delta, bool first_path,
    const char *operation, CerrCapture &capture) {
  check_delta(delta, operation);
  check(fst, operation, capture);
  std::vector<TropicalWeight> distance;
  if (!reverse) {
    fst::AnyArcFilter<StdArc> filter;
    fst::AutoQueue<int32_t> queue(fst, &distance, filter);
    const fst::ShortestDistanceOptions<StdArc, fst::AutoQueue<int32_t>,
                                       fst::AnyArcFilter<StdArc>>
        options(&queue, filter, fst::kNoStateId, delta, first_path);
    fst::ShortestDistance(fst, &distance, options);
  } else {
    // What `fst::ShortestDistance(fst, &distance, true, delta)` does, with
    // `first_path` honoured: a tropical arc is its own reverse, so the
    // reversed FST is a plain `VectorFst<StdArc>` whose state `i + 1` is
    // state `i` of the input (state 0 is the superinitial state).
    StdVectorFst reversed;
    fst::Reverse(fst, &reversed);
    std::vector<TropicalWeight> reversed_distance;
    fst::AnyArcFilter<StdArc> filter;
    fst::AutoQueue<int32_t> queue(reversed, &reversed_distance, filter);
    const fst::ShortestDistanceOptions<StdArc, fst::AutoQueue<int32_t>,
                                       fst::AnyArcFilter<StdArc>>
        options(&queue, filter, fst::kNoStateId, delta, first_path);
    fst::ShortestDistance(reversed, &reversed_distance, options);
    if (reversed_distance.size() == 1 && !reversed_distance[0].Member()) {
      distance.assign(1, TropicalWeight::NoWeight());
    } else {
      for (size_t i = 1; i < reversed_distance.size(); ++i) {
        distance.push_back(reversed_distance[i].Reverse());
      }
    }
  }
  for (const TropicalWeight &weight : distance) {
    if (!weight.Member()) {
      fail(std::string(operation) +
               ": shortest distance failed: non-member weight (possible "
               "negative cycle)",
           capture);
    }
  }
  return distance;
}

// `fst::Prune` with its shortest distances computed and checked first, so a
// lattice with a negative cycle (whose distances never converge) is an
// error rather than undefined pruning. A `threshold` of +inf (semiring
// zero) prunes nothing by weight; a `state_threshold` of `kNoStateId`
// prunes nothing by state count.
void checked_prune(StdVectorFst &target, float threshold,
                   int32_t state_threshold, float delta, const char *operation,
                   CerrCapture &capture) {
  check_weight(threshold, operation);
  if (state_threshold < 0 && state_threshold != fst::kNoStateId) {
    fail(std::string(operation) + ": negative state threshold");
  }
  check_delta(delta, operation);
  check(target, operation, capture);
  if (target.NumStates() == 0 || target.Start() == fst::kNoStateId) return;
  std::vector<TropicalWeight> distance = checked_shortest_distance(
      target, /*reverse=*/true, delta, /*first_path=*/false, operation,
      capture);
  fst::PruneOptions<StdArc, fst::AnyArcFilter<StdArc>> options;
  options.weight_threshold = TropicalWeight(threshold);
  options.state_threshold = state_threshold;
  options.distance = &distance;
  options.delta = delta;
  fst::Prune(&target, options);
  check(target, operation, capture);
}

// Every symbol of `old_table` must be in `new_table`: what
// `fst::Relabel(fst, new_isymbols, new_osymbols)` would otherwise discover
// halfway through, after attaching the new table and leaving the FST in the
// error state.
void check_relabel_tables(const fst::SymbolTable &old_table,
                          const fst::SymbolTable &new_table, const char *side) {
  for (const auto &item : old_table) {
    if (new_table.Find(item.Symbol()) == fst::kNoLabel) {
      fail(std::string("relabel: ") + side + " symbol \"" + item.Symbol() +
           "\" (label " + std::to_string(item.Label()) +
           ") is missing from the new " + side + " symbol table");
    }
  }
}

fst::ComposeFilter to_compose_filter(uint8_t filter, const char *operation) {
  switch (filter) {
    case 0:
      return fst::AUTO_FILTER;
    case 1:
      return fst::SEQUENCE_FILTER;
    case 2:
      return fst::ALT_SEQUENCE_FILTER;
    case 3:
      return fst::MATCH_FILTER;
    case 4:
      return fst::NO_MATCH_FILTER;
    case 5:
      return fst::NULL_FILTER;
    case 6:
      return fst::TRIVIAL_FILTER;
    default:
      fail(std::string(operation) + ": unknown compose filter " +
           std::to_string(filter));
  }
}

// A state with more arcs than this is not scanned for duplicate arcs; its FST
// falls back to OpenFST's `fst::RmEpsilon`.
constexpr size_t kRmEpsilonDuplicateScanLimit = 32;

// Bounds-checks `target`'s start state and every arc destination, and reports
// whether `target` qualifies for the epsilon-free fast path (no `(0, 0)` arcs,
// no duplicate `(ilabel, olabel, nextstate)` arcs at any state, at most
// `kRmEpsilonDuplicateScanLimit` arcs per state, and all weights members).
// When `noneps_in` is non-null and the FST qualifies, marks every state that
// is the start state or has an incoming non-epsilon arc.
bool scan_rm_epsilon_fast_path(const StdVectorFst &target,
                               std::vector<uint8_t> *noneps_in,
                               std::vector<StdArc> &arcs,
                               const char *operation) {
  const int32_t start = target.Start();
  const int32_t num_states = target.NumStates();
  if (start < 0 || start >= num_states) {
    fail(std::string(operation) + ": start state " + std::to_string(start) +
         " out of range");
  }
  if (noneps_in != nullptr) {
    noneps_in->assign(static_cast<size_t>(num_states), 0);
    (*noneps_in)[static_cast<size_t>(start)] = 1;
  }

  arcs.reserve(kRmEpsilonDuplicateScanLimit);
  bool eligible = true;
  for (int32_t state = 0; state < num_states; ++state) {
    if (eligible && (!target.Final(state).Member() ||
                     target.NumArcs(state) > kRmEpsilonDuplicateScanLimit)) {
      eligible = false;
    }
    arcs.clear();
    for (fst::ArcIterator<StdVectorFst> it(target, state); !it.Done();
         it.Next()) {
      const StdArc &arc = it.Value();
      if (arc.nextstate < 0 || arc.nextstate >= num_states) {
        fail(std::string(operation) + ": arc from state " +
             std::to_string(state) + " leads to state " +
             std::to_string(arc.nextstate) + " out of range");
      }
      if (!eligible) continue;
      if ((arc.ilabel == 0 && arc.olabel == 0) || !arc.weight.Member()) {
        eligible = false;
        continue;
      }
      for (const StdArc &seen : arcs) {
        if (seen.ilabel == arc.ilabel && seen.olabel == arc.olabel &&
            seen.nextstate == arc.nextstate) {
          eligible = false;
          break;
        }
      }
      if (!eligible) continue;
      if (noneps_in != nullptr) {
        (*noneps_in)[static_cast<size_t>(arc.nextstate)] = 1;
      }
      arcs.push_back(arc);
    }
  }
  return eligible;
}

// Epsilon removal, bit-exact with `fst::RmEpsilon(&target, connect,
// TropicalWeight::Zero(), fst::kNoStateId, delta)`. On an FST with no
// `(0, 0)` arcs, no duplicate `(ilabel, olabel, nextstate)` arcs at any state,
// every state within `kRmEpsilonDuplicateScanLimit` arcs, and member weights,
// `fst::RmEpsilon` only normalizes weights through `Times(One(), w)` /
// `Plus(Zero(), Times(One(), final))`, reverses each expanded state's arcs in
// its state-expansion order, deletes arcs of states with no incoming
// non-epsilon arc when connecting, applies `RmEpsilonProperties`, and connects
// when requested. Doing that directly avoids OpenFST's `AutoQueue`,
// `DfsVisit`, `ShortestDistance`, and `unordered_map` allocations while
// matching states, arcs, weights, and cached property bits identically.
void rm_epsilon_impl(StdVectorFst &target, bool connect, float delta,
                     const char *operation, CerrCapture &capture) {
  check(target, operation, capture);
  const int32_t start = target.Start();
  if (start == fst::kNoStateId) return;
  const int32_t num_states = target.NumStates();

  std::vector<uint8_t> noneps_in;
  std::vector<StdArc> arcs;
  if (!scan_rm_epsilon_fast_path(target, connect ? &noneps_in : nullptr, arcs,
                                 operation)) {
    fst::RmEpsilon(&target, connect, TropicalWeight::Zero(), fst::kNoStateId,
                   delta);
    check(target, operation, capture);
    return;
  }

  // Match `fst::RmEpsilon`'s state-expansion order on an epsilon-free graph so
  // cached property bits (`kNotAcceptor`, `kAcyclic`, `kTopSorted`) match
  // identically: reverse state order when `kTopSorted`, otherwise DFS root
  // order (`start`, then `0..num_states` skipping `start`).
  const auto expand_state = [&](int32_t state) {
    if (connect && !noneps_in[static_cast<size_t>(state)]) return;
    arcs.clear();
    for (fst::ArcIterator<StdVectorFst> it(target, state); !it.Done();
         it.Next()) {
      arcs.push_back(it.Value());
    }
    target.SetFinal(state,
                    fst::Plus(TropicalWeight::Zero(),
                              fst::Times(TropicalWeight::One(),
                                         target.Final(state))));
    target.DeleteArcs(state);
    target.ReserveArcs(state, arcs.size());
    for (auto it = arcs.rbegin(); it != arcs.rend(); ++it) {
      StdArc arc = *it;
      arc.weight = fst::Times(TropicalWeight::One(), arc.weight);
      target.AddArc(state, arc);
    }
  };

  if (target.Properties(fst::kTopSorted, false) & fst::kTopSorted) {
    for (int32_t state = num_states - 1; state >= 0; --state) {
      expand_state(state);
    }
  } else {
    expand_state(start);
    for (int32_t state = 0; state < num_states; ++state) {
      if (state != start) expand_state(state);
    }
  }

  if (connect) {
    for (int32_t state = 0; state < num_states; ++state) {
      if (!noneps_in[static_cast<size_t>(state)]) {
        target.DeleteArcs(state);
      }
    }
  }

  target.SetProperties(
      fst::RmEpsilonProperties(target.Properties(fst::kFstProperties, false)),
      fst::kFstProperties);
  if (connect) {
    fst::Connect(&target);
  }
  check(target, operation, capture);
}

// A weight threshold of +inf (semiring zero) means no pruning; anything
// else must be a member.
void check_threshold(float weight_threshold, int32_t state_threshold,
                     const char *operation) {
  check_weight(weight_threshold, operation);
  if (state_threshold < 0 && state_threshold != fst::kNoStateId) {
    fail(std::string(operation) + ": negative state threshold");
  }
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
  auto file = open_for_reading(source);
  const uint64_t size = stream_size(*file, source);
  auto handle = std::make_unique<FarReader>();
  index_archive(*file, size, *handle);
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
  index_archive(stream, handle->bytes.size(), *handle);
  return handle;
}

uint8_t far_type(const FarReader &reader) { return reader.far_type; }

rust::String far_arc_type(const FarReader &reader) {
  return rust::String(reader.arc_type);
}

rust::Vec<Bytes> far_entry_names(const FarReader &reader) {
  require_sttable(reader, "FAR entry names");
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
  require_sttable(reader, "FAR contains");
  return find_entry(reader, key) != nullptr;
}

std::unique_ptr<FstHandle> far_get(const FarReader &reader, rust::Str key) {
  CerrCapture capture;
  require_sttable(reader, "FAR read");
  auto loaded = read_entry(reader, key, capture);
  if (loaded == nullptr) return nullptr;
  return to_vector_handle(std::move(*loaded), capture);
}

std::unique_ptr<FstHandle> far_get_sorted(const FarReader &reader,
                                          rust::Str key, bool by_input) {
  CerrCapture capture;
  require_sttable(reader, "FAR read");
  auto loaded = read_entry(reader, key, capture);
  if (loaded == nullptr) return nullptr;
  return to_sorted_handle(std::move(*loaded), by_input, capture);
}

std::unique_ptr<FarIterState> far_iter_new(const FarReader &reader) {
  auto state = std::make_unique<FarIterState>();
  state->far = &reader;
  state->cursor = kArchiveHeaderSize;
  return state;
}

bool far_iter_next(FarIterState &state) {
  CerrCapture capture;
  state.fst.reset();
  state.key.clear();
  if (state.done) return false;
  const FarReader &far = *state.far;
  try {
    const bool advanced = far.far_type == 0
                              ? next_sttable_entry(far, state, capture)
                              : next_stlist_entry(far, state, capture);
    if (!advanced) state.done = true;
    return advanced;
  } catch (...) {
    // Nothing after a corrupt entry can be trusted: the cursor stays put and
    // every later call reports the end.
    state.done = true;
    state.fst.reset();
    throw;
  }
}

rust::Vec<uint8_t> far_iter_key(const FarIterState &state) {
  return to_bytes(state.key);
}

std::unique_ptr<FstHandle> far_iter_take_fst(FarIterState &state) {
  if (state.fst == nullptr) fail("FAR iteration: no current entry");
  return std::move(state.fst);
}

FarWriter::~FarWriter() {
  try {
    finish_writer(*this);
  } catch (...) {
    // A destructor cannot report the failure; the Rust side finishes
    // explicitly to see it.
  }
}

std::unique_ptr<FarWriter> far_writer_create(rust::Slice<const uint8_t> path,
                                             bool stlist) {
  CerrCapture capture;
  const std::string sink = to_string(path);
  if (sink.empty()) fail("FAR path must not be empty");
  auto writer = std::make_unique<FarWriter>();
  writer->stlist = stlist;
  // Marked finished until the header is down, so that a failure here does
  // not make the destructor append a trailer to a stream that never opened.
  writer->finished = true;
  writer->stream = open_for_writing(sink);
  fst::WriteType(writer->stream,
                 stlist ? fst::kSTListMagicNumber : fst::kSTTableMagicNumber);
  fst::WriteType(writer->stream,
                 stlist ? fst::kSTListFileVersion : fst::kSTTableFileVersion);
  if (writer->stream.fail()) fail("cannot write the FAR header to " + sink);
  writer->finished = false;
  return writer;
}

void far_writer_add(FarWriter &writer, rust::Str key, const FstHandle &fst) {
  CerrCapture capture;
  if (writer.finished) fail("FAR write: the archive is already finished");
  const std::string name = to_string(key);
  if (name.empty()) fail("FAR write: key must not be empty");
  if (writer.has_entries) {
    if (writer.stlist ? name < writer.last_key : name <= writer.last_key) {
      fail("FAR write: key \"" + name + "\" is out of order after \"" +
           writer.last_key + "\" (keys must be " +
           (writer.stlist ? "non-decreasing" : "strictly ascending") + ")");
    }
  }
  check(*fst.fst, "FAR write", capture);
  const std::streamoff position = writer.stream.tellp();
  if (position < 0 || writer.stream.fail()) {
    fail("FAR write: cannot determine the archive position");
  }
  fst::WriteType(writer.stream, name);
  const fst::FstWriteOptions options(name);
  if (!fst.fst->Write(writer.stream, options)) {
    fail("FAR write: cannot write entry \"" + name + "\"", capture);
  }
  if (writer.stream.fail()) {
    fail("FAR write: cannot write entry \"" + name + "\": stream error");
  }
  if (!writer.stlist) writer.positions.push_back(position);
  writer.last_key = name;
  writer.has_entries = true;
}

void far_writer_finish(FarWriter &writer) {
  CerrCapture capture;
  finish_writer(writer);
}

// --- standalone FST files --------------------------------------------------------

std::unique_ptr<FstHandle> fst_read_file(rust::Slice<const uint8_t> path) {
  CerrCapture capture;
  return to_vector_handle(read_fst_from_file(path, capture), capture);
}

std::unique_ptr<FstHandle> fst_read_bytes(rust::Slice<const uint8_t> bytes) {
  CerrCapture capture;
  return to_vector_handle(read_fst_from_bytes(bytes, capture), capture);
}

std::unique_ptr<FstHandle> fst_read_file_sorted(rust::Slice<const uint8_t> path,
                                                bool by_input) {
  CerrCapture capture;
  return to_sorted_handle(read_fst_from_file(path, capture), by_input,
                          capture);
}

std::unique_ptr<FstHandle> fst_read_bytes_sorted(
    rust::Slice<const uint8_t> bytes, bool by_input) {
  CerrCapture capture;
  return to_sorted_handle(read_fst_from_bytes(bytes, capture), by_input,
                          capture);
}

void fst_write_file(const FstHandle &fst, rust::Slice<const uint8_t> path) {
  CerrCapture capture;
  const std::string sink = to_string(path);
  std::ofstream file = open_for_writing(sink);
  write_fst(fst, file, sink, capture);
}

rust::Vec<uint8_t> fst_write_bytes(const FstHandle &fst) {
  CerrCapture capture;
  std::ostringstream stream(std::ios_base::out | std::ios_base::binary);
  write_fst(fst, stream, "<bytes>", capture);
  return to_bytes(stream.str());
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
  // OpenFST 1.8.5's `ComputeProperties` (`test-properties.h`) skips `DfsVisit`
  // when `Start() == kNoStateId`, leaving `scc` empty, and then indexes
  // `scc[s]` on the first weighted arc whenever any DFS or cycle-weight bit is
  // in `mask`. Split the query on a startless non-empty FST so `scc` is never
  // indexed; with no start state no cycle is reachable (`kUnweightedCycles`).
  constexpr uint64_t kDfsProps =
      fst::kCyclic | fst::kAcyclic | fst::kInitialCyclic |
      fst::kInitialAcyclic | fst::kAccessible | fst::kNotAccessible |
      fst::kCoAccessible | fst::kNotCoAccessible;
  constexpr uint64_t kCycleWeightProps =
      fst::kWeightedCycles | fst::kUnweightedCycles;
  if (test && fst.fst->Start() == fst::kNoStateId && fst.fst->NumStates() > 0 &&
      (mask & (kDfsProps | kCycleWeightProps)) != 0) {
    const uint64_t dfs_mask = mask & kDfsProps;
    const uint64_t dfs =
        dfs_mask != 0 ? fst.fst->Properties(dfs_mask, true) : 0;
    const uint64_t rest_mask = mask & ~(kDfsProps | kCycleWeightProps);
    const uint64_t rest =
        rest_mask != 0 ? fst.fst->Properties(rest_mask, true) : 0;
    return (dfs | rest | (mask & fst::kUnweightedCycles)) & mask;
  }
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

SymbolTableData fst_input_symbol_table(const FstHandle &fst) {
  const fst::SymbolTable *table = fst.fst->InputSymbols();
  if (table == nullptr) fail("input symbols: the FST has no input symbol table");
  return snapshot_table(*table);
}

SymbolTableData fst_output_symbol_table(const FstHandle &fst) {
  const fst::SymbolTable *table = fst.fst->OutputSymbols();
  if (table == nullptr) {
    fail("output symbols: the FST has no output symbol table");
  }
  return snapshot_table(*table);
}

bool fst_verify(const FstHandle &fst) {
  CerrCapture capture;
  // `Verify` logs what is wrong; the diagnostic is dropped with the capture
  // since the verdict is the result.
  return fst::Verify(*fst.fst);
}

size_t fst_num_input_epsilons(const FstHandle &fst, int32_t state) {
  check_state(fst, state, "input epsilon count");
  return fst.fst->NumInputEpsilons(state);
}

size_t fst_num_output_epsilons(const FstHandle &fst, int32_t state) {
  check_state(fst, state, "output epsilon count");
  return fst.fst->NumOutputEpsilons(state);
}

// --- mutation ---------------------------------------------------------------

int32_t fst_add_state(FstHandle &fst) {
  StdVectorFst &target = mutable_fst(fst, "add state");
  if (target.NumStates() >= std::numeric_limits<int32_t>::max()) {
    fail("add state: state count would exceed the 32-bit limit");
  }
  return target.AddState();
}

void fst_add_states(FstHandle &fst, size_t count) {
  StdVectorFst &target = mutable_fst(fst, "add states");
  const uint64_t limit = static_cast<uint64_t>(std::numeric_limits<int32_t>::max());
  if (count > limit || static_cast<uint64_t>(target.NumStates()) > limit - count) {
    fail("add states: state count would exceed the 32-bit limit");
  }
  target.AddStates(count);
}

void fst_delete_states(FstHandle &fst, rust::Slice<const int32_t> states) {
  CerrCapture capture;
  StdVectorFst &target = mutable_fst(fst, "delete states");
  std::vector<int32_t> ids;
  ids.reserve(states.size());
  for (const int32_t state : states) {
    check_state(fst, state, "delete states");
    ids.push_back(state);
  }
  target.DeleteStates(ids);
  check(target, "delete states", capture);
}

void fst_delete_all_states(FstHandle &fst) {
  CerrCapture capture;
  StdVectorFst &target = mutable_fst(fst, "delete all states");
  target.DeleteStates();
  check(target, "delete all states", capture);
}

void fst_delete_arcs(FstHandle &fst, int32_t state) {
  CerrCapture capture;
  check_state(fst, state, "delete arcs");
  StdVectorFst &target = mutable_fst(fst, "delete arcs");
  target.DeleteArcs(state);
  check(target, "delete arcs", capture);
}

void fst_delete_arcs_count(FstHandle &fst, int32_t state, size_t count) {
  CerrCapture capture;
  check_state(fst, state, "delete arcs");
  StdVectorFst &target = mutable_fst(fst, "delete arcs");
  if (count > target.NumArcs(state)) {
    fail("delete arcs: state " + std::to_string(state) + " has only " +
         std::to_string(target.NumArcs(state)) + " arcs, not " +
         std::to_string(count));
  }
  target.DeleteArcs(state, count);
  check(target, "delete arcs", capture);
}

void fst_reserve_states(FstHandle &fst, size_t count) {
  StdVectorFst &target = mutable_fst(fst, "reserve states");
  if (count > static_cast<size_t>(std::numeric_limits<int32_t>::max())) {
    fail("reserve states: count exceeds the 32-bit limit");
  }
  target.ReserveStates(count);
}

void fst_reserve_arcs(FstHandle &fst, int32_t state, size_t count) {
  check_state(fst, state, "reserve arcs");
  StdVectorFst &target = mutable_fst(fst, "reserve arcs");
  if (count > static_cast<size_t>(std::numeric_limits<int32_t>::max())) {
    fail("reserve arcs: count exceeds the 32-bit limit");
  }
  target.ReserveArcs(state, count);
}

void fst_set_arc(FstHandle &fst, int32_t state, size_t index, Arc arc) {
  CerrCapture capture;
  check_state(fst, state, "set arc");
  check_state(fst, arc.nextstate, "set arc (next state)");
  if (arc.ilabel < 0 || arc.olabel < 0) fail("set arc: negative label");
  check_weight(arc.weight, "set arc");
  StdVectorFst &target = mutable_fst(fst, "set arc");
  if (index >= target.NumArcs(state)) {
    fail("set arc: arc index " + std::to_string(index) +
         " out of range for state " + std::to_string(state) + " with " +
         std::to_string(target.NumArcs(state)) + " arcs");
  }
  fst::MutableArcIterator<StdVectorFst> arcs(&target, state);
  arcs.Seek(index);
  arcs.SetValue(StdArc(arc.ilabel, arc.olabel, TropicalWeight(arc.weight),
                       arc.nextstate));
  check(target, "set arc", capture);
}

void fst_set_input_symbols(FstHandle &fst, const SymbolTableData &table) {
  CerrCapture capture;
  StdVectorFst &target = mutable_fst(fst, "set input symbols");
  auto symbols = to_symbol_table(table, "set input symbols");
  target.SetInputSymbols(symbols.get());
  check(target, "set input symbols", capture);
}

void fst_set_output_symbols(FstHandle &fst, const SymbolTableData &table) {
  CerrCapture capture;
  StdVectorFst &target = mutable_fst(fst, "set output symbols");
  auto symbols = to_symbol_table(table, "set output symbols");
  target.SetOutputSymbols(symbols.get());
  check(target, "set output symbols", capture);
}

void fst_clear_input_symbols(FstHandle &fst) {
  mutable_fst(fst, "set input symbols").SetInputSymbols(nullptr);
}

void fst_clear_output_symbols(FstHandle &fst) {
  mutable_fst(fst, "set output symbols").SetOutputSymbols(nullptr);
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
  rm_epsilon_impl(target, /*connect=*/true, fst::kShortestDelta,
                  "epsilon removal", capture);
}

void fst_prune(FstHandle &fst, float threshold) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "prune");
  checked_prune(target, threshold, fst::kNoStateId, fst::kDelta, "prune",
                capture);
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
    checked_prune(work, prune_threshold, fst::kNoStateId, delta,
                  "n-best prune", capture);
  }
  rm_epsilon_impl(work, /*connect=*/true, fst::kShortestDelta,
                  "n-best epsilon removal", capture);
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

// --- rational operations -----------------------------------------------------------

void fst_union(FstHandle &fst, const FstHandle &other) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "union");
  check(target, "union", capture);
  check(*other.fst, "union", capture);
  fst::Union(&target, *other.fst);
  check(target, "union", capture);
}

void fst_concat(FstHandle &fst, const FstHandle &other) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "concat");
  check(target, "concat", capture);
  check(*other.fst, "concat", capture);
  fst::Concat(&target, *other.fst);
  check(target, "concat", capture);
}

void fst_closure(FstHandle &fst, bool plus) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "closure");
  check(target, "closure", capture);
  fst::Closure(&target, plus ? fst::CLOSURE_PLUS : fst::CLOSURE_STAR);
  check(target, "closure", capture);
}

std::unique_ptr<FstHandle> reverse(const FstHandle &fst) {
  CerrCapture capture;
  check(*fst.fst, "reverse", capture);
  auto out = std::make_unique<StdVectorFst>();
  fst::Reverse(*fst.fst, out.get());
  check(*out, "reverse", capture);
  return wrap(std::move(out));
}

// --- composition and set operations ---------------------------------------------

std::unique_ptr<FstHandle> compose_with_options(const FstHandle &left,
                                                const FstHandle &right,
                                                bool connect, uint8_t filter) {
  CerrCapture capture;
  const fst::ComposeOptions options(connect,
                                    to_compose_filter(filter, "compose"));
  check(*left.fst, "compose", capture);
  check(*right.fst, "compose", capture);
  auto out = std::make_unique<StdVectorFst>();
  fst::Compose(*left.fst, *right.fst, out.get(), options);
  check(*out, "compose", capture);
  return wrap(std::move(out));
}

std::unique_ptr<FstHandle> intersect(const FstHandle &left,
                                     const FstHandle &right, bool connect,
                                     uint8_t filter) {
  CerrCapture capture;
  const fst::IntersectOptions options(connect,
                                      to_compose_filter(filter, "intersect"));
  check(*left.fst, "intersect", capture);
  check(*right.fst, "intersect", capture);
  auto out = std::make_unique<StdVectorFst>();
  fst::Intersect(*left.fst, *right.fst, out.get(), options);
  check(*out, "intersect", capture);
  return wrap(std::move(out));
}

std::unique_ptr<FstHandle> difference(const FstHandle &left,
                                      const FstHandle &right, bool connect,
                                      uint8_t filter) {
  CerrCapture capture;
  const fst::DifferenceOptions options(
      connect, to_compose_filter(filter, "difference"));
  check(*left.fst, "difference", capture);
  check(*right.fst, "difference", capture);
  auto out = std::make_unique<StdVectorFst>();
  fst::Difference(*left.fst, *right.fst, out.get(), options);
  check(*out, "difference", capture);
  return wrap(std::move(out));
}

// --- optimization and equivalence --------------------------------------------------

std::unique_ptr<FstHandle> determinize(const FstHandle &fst, float delta,
                                       float weight_threshold,
                                       int32_t state_threshold,
                                       int32_t subsequential_label,
                                       uint8_t determinize_type,
                                       bool increment_subsequential_label) {
  CerrCapture capture;
  check_delta(delta, "determinize");
  check_threshold(weight_threshold, state_threshold, "determinize");
  if (subsequential_label < 0) {
    fail("determinize: negative subsequential label");
  }
  fst::DeterminizeType type = fst::DETERMINIZE_FUNCTIONAL;
  switch (determinize_type) {
    case 0:
      type = fst::DETERMINIZE_FUNCTIONAL;
      break;
    case 1:
      type = fst::DETERMINIZE_NONFUNCTIONAL;
      break;
    case 2:
      type = fst::DETERMINIZE_DISAMBIGUATE;
      break;
    default:
      fail("determinize: unknown determinize type " +
           std::to_string(determinize_type));
  }
  check(*fst.fst, "determinize", capture);
  const bool pruning = weight_threshold < std::numeric_limits<float>::infinity() ||
                       state_threshold != fst::kNoStateId;
  if (pruning && fst.fst->Start() != fst::kNoStateId) {
    // `fst::Determinize` prunes with the input's shortest distances; a
    // negative cycle makes them non-members and the pruning undefined.
    (void)checked_shortest_distance(*fst.fst, /*reverse=*/true, delta,
                                    /*first_path=*/false, "determinize",
                                    capture);
  }
  const fst::DeterminizeOptions<StdArc> options(
      delta, TropicalWeight(weight_threshold), state_threshold,
      subsequential_label, type, increment_subsequential_label);
  auto out = std::make_unique<StdVectorFst>();
  fst::Determinize(*fst.fst, out.get(), options);
  validate_fst(*out, "determinize", capture);
  return wrap(std::move(out));
}

void fst_minimize(FstHandle &fst, float delta, bool allow_nondet) {
  CerrCapture capture;
  check_delta(delta, "minimize");
  auto &target = mutable_fst(fst, "minimize");
  check(target, "minimize", capture);
  if (target.Start() != fst::kNoStateId) {
    // A weighted acceptor or a transducer is weight-pushed (to the initial
    // state) inside `fst::Minimize`; a negative cycle makes the shortest
    // distances non-members, which that `Push` does not report, and the
    // resulting NaN weights would reach `ArcSort` (`std::sort` with an
    // inconsistent comparator). Checking the distances first makes it a
    // clean error instead.
    const uint64_t props =
        target.Properties(fst::kWeighted | fst::kAcceptor, true);
    if ((props & fst::kWeighted) || !(props & fst::kAcceptor)) {
      (void)checked_shortest_distance(target, /*reverse=*/true, delta,
                                      /*first_path=*/false, "minimize",
                                      capture);
    }
  }
  fst::Minimize<StdArc>(&target, nullptr, delta, allow_nondet);
  validate_fst(target, "minimize", capture);
}

std::unique_ptr<FstHandle> push(const FstHandle &fst, uint8_t push_flags,
                                bool to_final, float delta) {
  CerrCapture capture;
  check_delta(delta, "push");
  if (push_flags & ~(fst::kPushWeights | fst::kPushLabels |
                     fst::kPushRemoveTotalWeight |
                     fst::kPushRemoveCommonAffix)) {
    fail("push: unknown push flags " + std::to_string(push_flags));
  }
  check(*fst.fst, "push", capture);
  if ((push_flags & fst::kPushWeights) &&
      fst.fst->Start() != fst::kNoStateId) {
    // Weight pushing (alone or combined with label pushing) reweights by
    // the shortest distances; a negative cycle makes them non-members,
    // which `fst::Push` does not report.
    (void)checked_shortest_distance(*fst.fst, /*reverse=*/!to_final, delta,
                                    /*first_path=*/false, "push", capture);
  }
  auto out = std::make_unique<StdVectorFst>();
  if (to_final) {
    fst::Push<StdArc, fst::REWEIGHT_TO_FINAL>(*fst.fst, out.get(), push_flags,
                                              delta);
  } else {
    fst::Push<StdArc, fst::REWEIGHT_TO_INITIAL>(*fst.fst, out.get(),
                                                push_flags, delta);
  }
  validate_fst(*out, "push", capture);
  return wrap(std::move(out));
}

bool equivalent(const FstHandle &left, const FstHandle &right, float delta) {
  CerrCapture capture;
  check_delta(delta, "equivalent");
  check(*left.fst, "equivalent", capture);
  check(*right.fst, "equivalent", capture);
  bool error = false;
  const bool result = fst::Equivalent(*left.fst, *right.fst, delta, &error);
  if (error) {
    fail("equivalent: cannot decide (the inputs must be epsilon-free "
         "deterministic acceptors with compatible symbol tables)",
         capture);
  }
  check(*left.fst, "equivalent", capture);
  check(*right.fst, "equivalent", capture);
  return result;
}

bool isomorphic(const FstHandle &left, const FstHandle &right, float delta) {
  CerrCapture capture;
  check_delta(delta, "isomorphic");
  check(*left.fst, "isomorphic", capture);
  check(*right.fst, "isomorphic", capture);
  // `fst::Isomorphic` folds its error flag into a `false` verdict; the
  // class behind it (public in `isomorphic.h`) keeps the two apart.
  fst::internal::Isomorphism<StdArc> isomorphism(*left.fst, *right.fst, delta);
  const bool result = isomorphism.IsIsomorphic();
  if (isomorphism.Error()) {
    fail("isomorphic: cannot decide (the inputs must be deterministic when "
         "viewed as unweighted automata)",
         capture);
  }
  return result;
}

bool equal(const FstHandle &left, const FstHandle &right, float delta) {
  CerrCapture capture;
  check_delta(delta, "equal");
  check(*left.fst, "equal", capture);
  check(*right.fst, "equal", capture);
  return fst::Equal(*left.fst, *right.fst, delta);
}

// --- transformation and mapping ---------------------------------------------------

void fst_invert(FstHandle &fst) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "invert");
  check(target, "invert", capture);
  fst::Invert(&target);
  check(target, "invert", capture);
}

bool fst_top_sort(FstHandle &fst) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "top sort");
  check(target, "top sort", capture);
  const bool acyclic = fst::TopSort(&target);
  check(target, "top sort", capture);
  return acyclic;
}

void fst_state_sort(FstHandle &fst, rust::Slice<const int32_t> order) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "state sort");
  check(target, "state sort", capture);
  const int32_t num_states = target.NumStates();
  if (order.size() != static_cast<size_t>(num_states)) {
    fail("state sort: order has " + std::to_string(order.size()) +
         " entries for " + std::to_string(num_states) + " states");
  }
  // `fst::StateSort` indexes with the order's entries unchecked: it must be
  // a permutation of the state ids.
  std::vector<bool> seen(order.size(), false);
  for (const int32_t state : order) {
    if (state < 0 || state >= num_states) {
      fail("state sort: order entry " + std::to_string(state) +
           " is not a state");
    }
    if (seen[static_cast<size_t>(state)]) {
      fail("state sort: state " + std::to_string(state) +
           " appears twice in the order");
    }
    seen[static_cast<size_t>(state)] = true;
  }
  fst::StateSort(&target, std::vector<int32_t>(order.begin(), order.end()));
  check(target, "state sort", capture);
}

void fst_relabel(FstHandle &fst, rust::Slice<const LabelPair> input_pairs,
                 rust::Slice<const LabelPair> output_pairs) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "relabel");
  check(target, "relabel", capture);
  const auto convert = [](rust::Slice<const LabelPair> pairs, const char *side) {
    std::vector<std::pair<int32_t, int32_t>> out;
    out.reserve(pairs.size());
    for (const LabelPair &pair : pairs) {
      if (pair.from < 0 || pair.to < 0) {
        fail(std::string("relabel: negative ") + side + " label in pair (" +
             std::to_string(pair.from) + ", " + std::to_string(pair.to) + ")");
      }
      out.emplace_back(pair.from, pair.to);
    }
    return out;
  };
  const auto ipairs = convert(input_pairs, "input");
  const auto opairs = convert(output_pairs, "output");
  fst::Relabel(&target, ipairs, opairs);
  check(target, "relabel", capture);
}

void fst_relabel_with_tables(FstHandle &fst, bool has_new_input,
                             const SymbolTableData &new_input,
                             bool has_new_output,
                             const SymbolTableData &new_output) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "relabel");
  check(target, "relabel", capture);
  std::unique_ptr<fst::SymbolTable> new_isymbols;
  std::unique_ptr<fst::SymbolTable> new_osymbols;
  if (has_new_input) {
    new_isymbols = to_symbol_table(new_input, "relabel");
    if (target.InputSymbols() != nullptr) {
      check_relabel_tables(*target.InputSymbols(), *new_isymbols, "input");
    }
  }
  if (has_new_output) {
    new_osymbols = to_symbol_table(new_output, "relabel");
    if (target.OutputSymbols() != nullptr) {
      check_relabel_tables(*target.OutputSymbols(), *new_osymbols, "output");
    }
  }
  // `Relabel(fst, new_isymbols, new_osymbols)` (relabel.h): the FST's own
  // tables are the old ones, and a side without one, or given no new
  // table, is left alone.
  fst::Relabel(&target, new_isymbols.get(), new_osymbols.get());
  check(target, "relabel", capture);
}

std::unique_ptr<EncodeTable> fst_encode(FstHandle &fst, uint8_t encode_flags) {
  CerrCapture capture;
  if (encode_flags == 0 || (encode_flags & ~fst::kEncodeFlags)) {
    fail("encode: flags must be some of labels and weights");
  }
  auto &target = mutable_fst(fst, "encode");
  check(target, "encode", capture);
  auto table = std::make_unique<EncodeTable>();
  table->mapper = std::make_unique<fst::EncodeMapper<StdArc>>(
      encode_flags, fst::EncodeType::ENCODE);
  fst::Encode(&target, table->mapper.get());
  check(target, "encode", capture);
  return table;
}

void fst_decode(FstHandle &fst, const EncodeTable &table) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "decode");
  check(target, "decode", capture);
  if (table.mapper == nullptr) fail("decode: empty encode table");
  fst::Decode(&target, *table.mapper);
  validate_fst(target, "decode", capture);
}

uint8_t encode_table_flags(const EncodeTable &table) {
  return table.mapper == nullptr ? 0 : table.mapper->Flags();
}

void fst_arc_map(FstHandle &fst, uint8_t kind, float value) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "arc map");
  check(target, "arc map", capture);
  switch (kind) {
    case 0:
      fst::ArcMap(&target, fst::IdentityArcMapper<StdArc>());
      break;
    case 1:
      fst::ArcMap(&target, fst::InvertWeightMapper<StdArc>());
      break;
    case 2:
      check_weight(value, "arc map (plus)");
      fst::ArcMap(&target, fst::PlusMapper<StdArc>(TropicalWeight(value)));
      break;
    case 3:
      check_weight(value, "arc map (times)");
      fst::ArcMap(&target, fst::TimesMapper<StdArc>(TropicalWeight(value)));
      break;
    case 4:
      if (!std::isfinite(value)) fail("arc map (power): power must be finite");
      fst::ArcMap(&target, fst::PowerMapper<StdArc>(value));
      break;
    case 5:
      check_delta(value, "arc map (quantize)");
      fst::ArcMap(&target, fst::QuantizeMapper<StdArc>(value));
      break;
    case 6:
      fst::ArcMap(&target, fst::RmWeightMapper<StdArc>());
      break;
    case 7:
      fst::ArcMap(&target, fst::SuperFinalMapper<StdArc>());
      break;
    default:
      fail("arc map: unknown mapper kind " + std::to_string(kind));
  }
  // The mappers compute weights: a non-member result (a power that
  // overflows, say) is caught here rather than in the next algorithm.
  validate_fst(target, "arc map", capture);
}

// --- search and sampling -------------------------------------------------------------

std::unique_ptr<FstHandle> shortest_path_with_options(
    const FstHandle &fst, int32_t n, bool unique, float delta,
    float weight_threshold, int32_t state_threshold, bool first_path) {
  CerrCapture capture;
  if (n < 0) fail("shortest path: negative path count");
  check_delta(delta, "shortest path");
  check_threshold(weight_threshold, state_threshold, "shortest path");
  check(*fst.fst, "shortest path", capture);
  auto out = std::make_unique<StdVectorFst>();
  fst::ShortestPath(*fst.fst, out.get(), n, unique, first_path,
                    TropicalWeight(weight_threshold), state_threshold, delta);
  validate_fst(*out, "shortest path", capture);
  return wrap(std::move(out));
}

rust::Vec<float> shortest_distance(const FstHandle &fst, bool reverse,
                                   float delta, bool first_path) {
  CerrCapture capture;
  check_delta(delta, "shortest distance");
  rust::Vec<float> out;
  const int32_t num_states = fst.fst->NumStates();
  out.reserve(static_cast<size_t>(num_states));
  if (fst.fst->Start() != fst::kNoStateId) {
    const std::vector<TropicalWeight> distance = checked_shortest_distance(
        *fst.fst, reverse, delta, first_path, "shortest distance", capture);
    for (const TropicalWeight &weight : distance) out.push_back(weight.Value());
  }
  // States the computation never reached have no entry: they are at the
  // semiring zero.
  while (out.size() < static_cast<size_t>(num_states)) {
    out.push_back(TropicalWeight::Zero().Value());
  }
  return out;
}

void fst_prune_with(FstHandle &fst, float weight_threshold,
                    int32_t state_threshold, float delta) {
  CerrCapture capture;
  auto &target = mutable_fst(fst, "prune");
  checked_prune(target, weight_threshold, state_threshold, delta, "prune",
                capture);
}

void fst_rm_epsilon_with(FstHandle &fst, bool connect, float weight_threshold,
                         int32_t state_threshold, float delta) {
  CerrCapture capture;
  check_delta(delta, "epsilon removal");
  check_threshold(weight_threshold, state_threshold, "epsilon removal");
  auto &target = mutable_fst(fst, "epsilon removal");
  const bool pruning = weight_threshold < std::numeric_limits<float>::infinity() ||
                       state_threshold != fst::kNoStateId;
  // With thresholds `fst::RmEpsilon` would prune by itself, without
  // checking that the shortest distances converged, and would treat
  // `connect` as set (rmepsilon.h); so it removes the epsilons here and
  // the checked prune follows.
  rm_epsilon_impl(target, connect || pruning, delta, "epsilon removal",
                  capture);
  if (pruning) {
    checked_prune(target, weight_threshold, state_threshold, delta,
                  "epsilon removal prune", capture);
  }
  validate_fst(target, "epsilon removal", capture);
}

void fst_rm_epsilon_reference(FstHandle &fst, bool connect, float delta) {
  CerrCapture capture;
  check_delta(delta, "epsilon removal");
  auto &target = mutable_fst(fst, "epsilon removal");
  check(target, "epsilon removal", capture);
  if (target.Start() == fst::kNoStateId) return;
  std::vector<StdArc> arcs;
  (void)scan_rm_epsilon_fast_path(target, nullptr, arcs, "epsilon removal");
  fst::RmEpsilon(&target, connect, TropicalWeight::Zero(), fst::kNoStateId,
                 delta);
  check(target, "epsilon removal", capture);
}

bool fst_rm_epsilon_fast_eligible(const FstHandle &fst) {
  CerrCapture capture;
  if (fst.vector == nullptr) {
    fail("epsilon removal: this FST is immutable (ConstFst)");
  }
  check(*fst.vector, "epsilon removal", capture);
  if (fst.vector->Start() == fst::kNoStateId) return true;
  std::vector<StdArc> arcs;
  return scan_rm_epsilon_fast_path(*fst.vector, nullptr, arcs,
                                   "epsilon removal");
}

std::unique_ptr<FstHandle> rand_gen(const FstHandle &fst, int32_t max_length,
                                    int32_t npath, bool weighted,
                                    bool remove_total_weight, uint64_t seed,
                                    bool log_prob) {
  CerrCapture capture;
  if (max_length < 0) fail("random generation: negative maximum length");
  if (npath < 0) fail("random generation: negative path count");
  check(*fst.fst, "random generation", capture);
  auto out = std::make_unique<StdVectorFst>();
  if (log_prob) {
    const fst::LogProbArcSelector<StdArc> selector(seed);
    const fst::RandGenOptions<fst::LogProbArcSelector<StdArc>> options(
        selector, max_length, npath, weighted, remove_total_weight);
    fst::RandGen(*fst.fst, out.get(), options);
  } else {
    const fst::UniformArcSelector<StdArc> selector(seed);
    const fst::RandGenOptions<fst::UniformArcSelector<StdArc>> options(
        selector, max_length, npath, weighted, remove_total_weight);
    fst::RandGen(*fst.fst, out.get(), options);
  }
  validate_fst(*out, "random generation", capture);
  return wrap(std::move(out));
}

// --- symbol tables ---------------------------------------------------------------

rust::Vec<uint8_t> symbol_table_checksum(const SymbolTableData &table) {
  CerrCapture capture;
  auto symbols = to_symbol_table(table, "symbol table checksum");
  // `CheckSummer::Digest()` (compat.h) is a raw 32-byte XOR buffer, not
  // text: it crosses as bytes and the Rust side renders it as hex.
  return to_bytes(symbols->LabeledCheckSum());
}

namespace {

// A binary symbol table from a seekable stream of `size` bytes: its bounds
// are checked before OpenFST reads it, so a forged size cannot become an
// allocation or an over-read.
SymbolTableData read_symbol_table_bounded(std::istream &stream, uint64_t size,
                                          const std::string &source,
                                          CerrCapture &capture) {
  validate_symbol_table_bounded(stream, size);
  stream.clear();
  stream.seekg(0, std::ios_base::beg);
  if (stream.fail()) fail("symbol table: cannot rewind " + source);
  std::unique_ptr<fst::SymbolTable> table(fst::SymbolTable::Read(stream, source));
  if (table == nullptr) fail("cannot read symbol table " + source, capture);
  return snapshot_table(*table);
}

SymbolTableData read_symbol_table_text(std::istream &stream,
                                       const std::string &name,
                                       CerrCapture &capture) {
  std::unique_ptr<fst::SymbolTable> table(
      fst::SymbolTable::ReadText(stream, name));
  if (table == nullptr) {
    fail("cannot parse symbol table text " + name, capture);
  }
  return snapshot_table(*table);
}

}  // namespace

SymbolTableData symbol_table_read_file(rust::Slice<const uint8_t> path) {
  CerrCapture capture;
  const std::string source = to_string(path);
  auto file = open_for_reading(source);
  const uint64_t size = stream_size(*file, source);
  return read_symbol_table_bounded(*file, size, source, capture);
}

SymbolTableData symbol_table_read_bytes(rust::Slice<const uint8_t> bytes) {
  CerrCapture capture;
  MemoryStreamBuffer buffer(bytes.data(), bytes.size());
  std::istream stream(&buffer);
  return read_symbol_table_bounded(stream, bytes.size(), "<bytes>", capture);
}

SymbolTableData symbol_table_read_text_file(rust::Slice<const uint8_t> path) {
  CerrCapture capture;
  const std::string source = to_string(path);
  auto file = open_for_reading(source);
  // As `SymbolTable::ReadText(source)` does, the table is named after the
  // file: the text format carries no name.
  return read_symbol_table_text(*file, source, capture);
}

SymbolTableData symbol_table_read_text(rust::Slice<const uint8_t> text) {
  CerrCapture capture;
  std::istringstream stream(to_string(text));
  return read_symbol_table_text(stream, "", capture);
}

void symbol_table_write_file(const SymbolTableData &table,
                             rust::Slice<const uint8_t> path) {
  CerrCapture capture;
  const std::string sink = to_string(path);
  auto symbols = to_symbol_table(table, "symbol table write");
  std::ofstream file = open_for_writing(sink);
  if (!symbols->Write(file)) {
    fail("cannot write symbol table to " + sink, capture);
  }
  file.flush();
  if (file.fail()) fail("cannot write symbol table to " + sink + ": stream error");
}

rust::Vec<uint8_t> symbol_table_write_bytes(const SymbolTableData &table) {
  CerrCapture capture;
  auto symbols = to_symbol_table(table, "symbol table write");
  std::ostringstream stream(std::ios_base::out | std::ios_base::binary);
  if (!symbols->Write(stream)) fail("cannot serialize symbol table", capture);
  if (stream.fail()) fail("cannot serialize symbol table: stream error");
  return to_bytes(stream.str());
}

void symbol_table_write_text_file(const SymbolTableData &table,
                                  rust::Slice<const uint8_t> path) {
  CerrCapture capture;
  const std::string sink = to_string(path);
  auto symbols = to_symbol_table(table, "symbol table write");
  std::ofstream file = open_for_writing(sink);
  if (!symbols->WriteText(file)) {
    fail("cannot write symbol table text to " + sink, capture);
  }
  file.flush();
  if (file.fail()) {
    fail("cannot write symbol table text to " + sink + ": stream error");
  }
}

rust::Vec<uint8_t> symbol_table_write_text(const SymbolTableData &table) {
  CerrCapture capture;
  auto symbols = to_symbol_table(table, "symbol table write");
  std::ostringstream stream;
  if (!symbols->WriteText(stream)) {
    fail("cannot render symbol table text", capture);
  }
  if (stream.fail()) fail("cannot render symbol table text: stream error");
  return to_bytes(stream.str());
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
