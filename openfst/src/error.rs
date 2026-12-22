//! Error type. OpenFST reports failures by logging to stderr and setting the
//! `kError` property on the affected FST (and, by default, by calling
//! `exit(1)`); this crate clears that default at load time, captures the
//! log output, and turns every such failure into an [`Error`].

use std::fmt;
use std::path::PathBuf;
use std::str::Utf8Error;

use crate::types::StateId;

/// The operation an [`Error::Operation`] comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Operation {
    /// [`Far::open`](crate::Far::open) or [`Far::from_bytes`](crate::Far::from_bytes).
    FarOpen,
    /// [`Far::get`](crate::Far::get) or [`Far::get_sorted`](crate::Far::get_sorted).
    FarRead,
    /// [`Far::entry_names`](crate::Far::entry_names).
    FarList,
    /// [`Far::contains`](crate::Far::contains).
    FarContains,
    /// [`Far::iter`](crate::Far::iter) and the [`FarIter`](crate::FarIter)
    /// it returns.
    FarIter,
    /// [`FarWriter::create`](crate::FarWriter::create),
    /// [`FarWriter::add`](crate::FarWriter::add) and
    /// [`FarWriter::finish`](crate::FarWriter::finish).
    FarWrite,
    /// [`Fst::read_file`](crate::Fst::read_file),
    /// [`Fst::read_bytes`](crate::Fst::read_bytes),
    /// [`SortedFst::read_file`](crate::SortedFst::read_file) and
    /// [`SortedFst::read_bytes`](crate::SortedFst::read_bytes).
    FstRead,
    /// [`FstView::write_file`](crate::FstView::write_file) and
    /// [`FstView::write_bytes`](crate::FstView::write_bytes).
    FstWrite,
    /// [`FstView::verify`](crate::FstView::verify).
    Verify,
    /// [`FstView::num_input_epsilons`](crate::FstView::num_input_epsilons) and
    /// [`FstView::num_output_epsilons`](crate::FstView::num_output_epsilons).
    NumEpsilons,
    /// [`Fst::try_new`](crate::Fst::try_new).
    FstNew,
    /// [`LinearFst::to_fst`](crate::LinearFst::to_fst).
    FstLinear,
    /// [`FstView::to_fst`](crate::FstView::to_fst) or `Clone`.
    FstCopy,
    /// [`FstView::type_name`](crate::FstView::type_name).
    FstType,
    /// [`Fst::into_sorted`](crate::Fst::into_sorted).
    FstToConst,
    /// [`FstView::properties`](crate::FstView::properties).
    FstProperties,
    /// [`FstView::final_weight`](crate::FstView::final_weight).
    FinalWeight,
    /// [`FstView::num_arcs`](crate::FstView::num_arcs).
    NumArcs,
    /// [`FstView::num_arcs_total`](crate::FstView::num_arcs_total).
    NumArcsTotal,
    /// [`FstView::arcs`](crate::FstView::arcs).
    Arcs,
    /// [`FstView::input_symbols`](crate::FstView::input_symbols).
    InputSymbols,
    /// [`FstView::output_symbols`](crate::FstView::output_symbols).
    OutputSymbols,
    /// [`Fst::set_input_symbols`](crate::Fst::set_input_symbols).
    SetInputSymbols,
    /// [`Fst::set_output_symbols`](crate::Fst::set_output_symbols).
    SetOutputSymbols,
    /// [`Fst::add_state`](crate::Fst::add_state) and
    /// [`Fst::add_states`](crate::Fst::add_states).
    AddState,
    /// [`Fst::delete_states`](crate::Fst::delete_states) and
    /// [`Fst::delete_all_states`](crate::Fst::delete_all_states).
    DeleteStates,
    /// [`Fst::delete_arcs`](crate::Fst::delete_arcs) and
    /// [`Fst::delete_arcs_count`](crate::Fst::delete_arcs_count).
    DeleteArcs,
    /// [`Fst::reserve_states`](crate::Fst::reserve_states).
    ReserveStates,
    /// [`Fst::reserve_arcs`](crate::Fst::reserve_arcs).
    ReserveArcs,
    /// [`Fst::set_start`](crate::Fst::set_start).
    SetStart,
    /// [`Fst::set_final`](crate::Fst::set_final).
    SetFinal,
    /// [`Fst::add_arc`](crate::Fst::add_arc).
    AddArc,
    /// [`Fst::set_arc`](crate::Fst::set_arc).
    SetArc,
    /// [`Fst::arc_sort`](crate::Fst::arc_sort).
    ArcSort,
    /// [`Fst::rm_epsilon`](crate::Fst::rm_epsilon) and
    /// [`Fst::rm_epsilon_with`](crate::Fst::rm_epsilon_with).
    RmEpsilon,
    /// [`Fst::prune`](crate::Fst::prune),
    /// [`Fst::prune_with`](crate::Fst::prune_with) and
    /// [`prune`](crate::prune).
    Prune,
    /// [`Fst::project`](crate::Fst::project).
    Project,
    /// [`Fst::connect`](crate::Fst::connect).
    Connect,
    /// [`compose`](crate::compose) and
    /// [`compose_with_options`](crate::compose_with_options).
    Compose,
    /// [`shortest_path`](crate::shortest_path),
    /// [`shortest_paths`](crate::shortest_paths) and
    /// [`shortest_path_fst`](crate::shortest_path_fst).
    ShortestPath,
    /// [`Fst::union`](crate::Fst::union).
    Union,
    /// [`Fst::concat`](crate::Fst::concat).
    Concat,
    /// [`Fst::closure`](crate::Fst::closure).
    Closure,
    /// [`reverse`](crate::reverse).
    Reverse,
    /// [`intersect`](crate::intersect) and
    /// [`intersect_with_options`](crate::intersect_with_options).
    Intersect,
    /// [`difference`](crate::difference) and
    /// [`difference_with_options`](crate::difference_with_options).
    Difference,
    /// [`determinize`](crate::determinize).
    Determinize,
    /// [`Fst::minimize`](crate::Fst::minimize) and
    /// [`Fst::minimize_with`](crate::Fst::minimize_with).
    Minimize,
    /// [`push`](crate::push).
    Push,
    /// [`equivalent`](crate::equivalent).
    Equivalent,
    /// [`isomorphic`](crate::isomorphic).
    Isomorphic,
    /// [`equal`](crate::equal).
    Equal,
    /// [`Fst::invert`](crate::Fst::invert).
    Invert,
    /// [`Fst::top_sort`](crate::Fst::top_sort).
    TopSort,
    /// [`Fst::state_sort`](crate::Fst::state_sort).
    StateSort,
    /// [`Fst::relabel`](crate::Fst::relabel) and
    /// [`Fst::relabel_with_tables`](crate::Fst::relabel_with_tables).
    Relabel,
    /// [`encode`](crate::encode) and [`Fst::encode`](crate::Fst::encode).
    Encode,
    /// [`decode`](crate::decode) and [`Fst::decode`](crate::Fst::decode).
    Decode,
    /// [`arc_map`](crate::arc_map) and [`Fst::arc_map`](crate::Fst::arc_map).
    ArcMap,
    /// [`shortest_distance`](crate::shortest_distance).
    ShortestDistance,
    /// [`rand_gen`](crate::rand_gen).
    RandGen,
    /// [`enumerate_paths`](crate::enumerate_paths) and the decoding of any
    /// path set.
    EnumeratePaths,
    /// [`n_best`](crate::n_best), [`NBestSearch::try_new`](crate::NBestSearch::try_new)
    /// and [`NBestSearch::paths`](crate::NBestSearch::paths).
    NBest,
    /// [`NBestSearch::best`](crate::NBestSearch::best).
    NBestBest,
    /// [`Fst::from_raw_vector_fst`](crate::Fst::from_raw_vector_fst).
    RawInterop,
    /// [`SymbolTable::read_file`](crate::SymbolTable::read_file),
    /// [`SymbolTable::read_bytes`](crate::SymbolTable::read_bytes),
    /// [`SymbolTable::read_text_file`](crate::SymbolTable::read_text_file) and
    /// [`SymbolTable::read_text`](crate::SymbolTable::read_text).
    SymbolTableRead,
    /// [`SymbolTable::write_file`](crate::SymbolTable::write_file),
    /// [`SymbolTable::write_bytes`](crate::SymbolTable::write_bytes),
    /// [`SymbolTable::write_text_file`](crate::SymbolTable::write_text_file)
    /// and [`SymbolTable::write_text`](crate::SymbolTable::write_text).
    SymbolTableWrite,
    /// [`SymbolTable::labeled_checksum`](crate::SymbolTable::labeled_checksum).
    SymbolTableChecksum,
}

impl Operation {
    /// A short name for messages.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Operation::FarOpen => "FAR open",
            Operation::FarRead => "FAR read",
            Operation::FarList => "FAR entry names",
            Operation::FarContains => "FAR contains",
            Operation::FarIter => "FAR iteration",
            Operation::FarWrite => "FAR write",
            Operation::FstRead => "FST read",
            Operation::FstWrite => "FST write",
            Operation::Verify => "verify",
            Operation::NumEpsilons => "epsilon count",
            Operation::FstNew => "FST construction",
            Operation::FstLinear => "linear FST",
            Operation::FstCopy => "FST copy",
            Operation::FstType => "FST type",
            Operation::FstToConst => "ConstFst conversion",
            Operation::FstProperties => "FST properties",
            Operation::FinalWeight => "final weight",
            Operation::NumArcs => "arc count",
            Operation::NumArcsTotal => "total arc count",
            Operation::Arcs => "arcs",
            Operation::InputSymbols => "input symbols",
            Operation::OutputSymbols => "output symbols",
            Operation::SetInputSymbols => "set input symbols",
            Operation::SetOutputSymbols => "set output symbols",
            Operation::AddState => "add state",
            Operation::DeleteStates => "delete states",
            Operation::DeleteArcs => "delete arcs",
            Operation::ReserveStates => "reserve states",
            Operation::ReserveArcs => "reserve arcs",
            Operation::SetStart => "set start",
            Operation::SetFinal => "set final",
            Operation::AddArc => "add arc",
            Operation::SetArc => "set arc",
            Operation::ArcSort => "arc sort",
            Operation::RmEpsilon => "epsilon removal",
            Operation::Prune => "prune",
            Operation::Project => "project",
            Operation::Connect => "connect",
            Operation::Compose => "compose",
            Operation::ShortestPath => "shortest path",
            Operation::Union => "union",
            Operation::Concat => "concat",
            Operation::Closure => "closure",
            Operation::Reverse => "reverse",
            Operation::Intersect => "intersect",
            Operation::Difference => "difference",
            Operation::Determinize => "determinize",
            Operation::Minimize => "minimize",
            Operation::Push => "push",
            Operation::Equivalent => "equivalent",
            Operation::Isomorphic => "isomorphic",
            Operation::Equal => "equal",
            Operation::Invert => "invert",
            Operation::TopSort => "top sort",
            Operation::StateSort => "state sort",
            Operation::Relabel => "relabel",
            Operation::Encode => "encode",
            Operation::Decode => "decode",
            Operation::ArcMap => "arc map",
            Operation::ShortestDistance => "shortest distance",
            Operation::RandGen => "random generation",
            Operation::EnumeratePaths => "path enumeration",
            Operation::NBest => "n-best",
            Operation::NBestBest => "n-best one-best",
            Operation::RawInterop => "from_raw_vector_fst",
            Operation::SymbolTableRead => "symbol table read",
            Operation::SymbolTableWrite => "symbol table write",
            Operation::SymbolTableChecksum => "symbol table checksum",
        }
    }
}

impl fmt::Display for Operation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// Every failure the crate reports.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// A FAR could not be opened: missing file, unsupported format, bad
    /// magic, corrupt or truncated index, unsupported arc type.
    Open {
        /// The path that was opened; `None` for [`Far::from_bytes`](crate::Far::from_bytes).
        path: Option<PathBuf>,
        /// What was wrong with it, including OpenFST's own diagnostic when
        /// it logged one.
        message: String,
    },
    /// `Far::get` was asked for a key the archive does not contain.
    EntryNotFound {
        /// The requested key.
        key: String,
    },
    /// An OpenFST operation left its result in the error state, or the
    /// bridge rejected its arguments.
    Operation {
        /// The operation that failed.
        operation: Operation,
        /// What went wrong, including OpenFST's own diagnostic when it
        /// logged one.
        message: String,
    },
    /// A label outside the range this crate accepts: negative, `0`
    /// (epsilon) where input is expected, or a symbol-table key that does
    /// not fit in OpenFST's 32-bit arc label.
    InvalidLabel {
        /// The offending label.
        label: i64,
    },
    /// A symbol-table name or FAR key that is not valid UTF-8. OpenFST
    /// stores these as arbitrary bytes; a grammar that ships one is
    /// defective and the bytes are reported rather than rendered lossily.
    InvalidUtf8 {
        /// What was being read (`"symbol table name for label 97"`,
        /// `"FAR entry name"`).
        what: String,
        /// The offending bytes.
        bytes: Vec<u8>,
        /// The decoding error.
        source: Utf8Error,
    },
    /// A state id that does not exist in the FST it was used with.
    InvalidState {
        /// The offending state.
        state: StateId,
    },
    /// A raw value that is not a state id (negative or above `i32::MAX`).
    InvalidStateId {
        /// The offending value.
        raw: i64,
    },
    /// A weight that is not a member of the tropical semiring (`NaN` or
    /// `-inf`) where one is required.
    InvalidWeight,
    /// Lazy determinization in `n_best` exceeded the configured state cap
    /// and the sentence was refused rather than pruned.
    StateCapExceeded {
        /// The configured cap.
        cap: usize,
        /// The number of determinized states when the cap was exceeded.
        reached: usize,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Open {
                path: Some(path),
                message,
            } => {
                write!(formatter, "cannot open FAR {}: {message}", path.display())
            }
            Error::Open {
                path: None,
                message,
            } => {
                write!(formatter, "cannot open in-memory FAR: {message}")
            }
            Error::EntryNotFound { key } => {
                write!(formatter, "FAR has no entry named {key:?}")
            }
            Error::Operation { operation, message } => {
                write!(formatter, "{operation} failed: {message}")
            }
            Error::InvalidLabel { label } => {
                write!(formatter, "invalid label {label}")
            }
            Error::InvalidUtf8 { what, bytes, .. } => {
                write!(formatter, "{what} is not valid UTF-8: {bytes:02x?}")
            }
            Error::InvalidState { state } => {
                write!(formatter, "state {state} does not exist")
            }
            Error::InvalidStateId { raw } => {
                write!(formatter, "invalid state id {raw}")
            }
            Error::InvalidWeight => {
                formatter.write_str("weight is not a member of the tropical semiring")
            }
            Error::StateCapExceeded { cap, reached } => write!(
                formatter,
                "determinization exceeded the state cap of {cap} states (reached {reached})"
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::InvalidUtf8 { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// `Result` with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub(crate) fn operation(operation: Operation, exception: &cxx::Exception) -> Error {
        Error::Operation {
            operation,
            message: exception.what().to_owned(),
        }
    }

    pub(crate) fn utf8(what: impl Into<String>, bytes: Vec<u8>, source: Utf8Error) -> Error {
        Error::InvalidUtf8 {
            what: what.into(),
            bytes,
            source,
        }
    }
}
