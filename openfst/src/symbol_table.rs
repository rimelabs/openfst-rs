//! Symbol tables: the names an FST attaches to its labels.
//!
//! A [`SymbolTable`] lives on the Rust side: lookups and edits are plain
//! hash-map operations with no FFI involved. It is a snapshot when read from
//! an FST ([`FstView::input_symbols`](crate::FstView::input_symbols) and
//! [`FstView::output_symbols`](crate::FstView::output_symbols)) or from a
//! file, and is copied into OpenFST when attached to an [`Fst`](crate::Fst)
//! ([`Fst::set_input_symbols`](crate::Fst::set_input_symbols)), serialized,
//! or checksummed.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use crate::error::{Error, Operation, Result};
use crate::io::path_for;
use crate::types::Label;

/// An OpenFST `SymbolTable`: label to name and name to label, with the
/// table's name and its next free key.
///
/// Each name is stored once and shared between the two directions. A label
/// has one name; a name may be carried by several labels, in which case the
/// most recently added one is what [`SymbolTable::label`] finds, as in
/// [`SymbolTable::from_pairs`].
///
/// Two tables are equal when they have the same name and the same entries
/// in the same order; the next free key does not take part.
///
/// ```
/// use openfst::{Fst, FstView, Label, SymbolTable};
///
/// let mut table = SymbolTable::with_name("letters");
/// assert_eq!(table.add_symbol("<eps>")?, Label::EPSILON);
/// let a = table.add_symbol("a")?;
/// assert_eq!(table.name(a), Some("a"));
/// assert_eq!(table.label("a"), Some(a));
/// assert_eq!(table.len(), 2);
///
/// // Text in, text out: the `symbol<TAB>key` lines `fstcompile` reads.
/// let text = table.write_text()?;
/// assert!(text.contains("a\t1\n"));
/// assert_eq!(SymbolTable::read_text(&text)?.label("a"), Some(a));
///
/// // Attached to an FST, the copy OpenFST keeps reads back equal.
/// let mut fst = Fst::new();
/// fst.set_input_symbols(Some(&table))?;
/// let attached = fst.input_symbols()?.expect("a table was attached");
/// assert_eq!(attached.table_name(), "letters");
/// assert_eq!(attached, table);
/// # Ok::<(), openfst::Error>(())
/// ```
#[derive(Clone, Debug, Default)]
pub struct SymbolTable {
    name: String,
    available_key: i64,
    entries: Vec<(Label, Arc<str>)>,
    by_label: HashMap<Label, usize>,
    by_name: HashMap<Arc<str>, Label>,
}

impl PartialEq for SymbolTable {
    fn eq(&self, other: &SymbolTable) -> bool {
        self.name == other.name && self.entries == other.entries && self.by_name == other.by_name
    }
}

impl Eq for SymbolTable {}

impl SymbolTable {
    /// An empty table with an empty name.
    #[must_use]
    pub fn new() -> SymbolTable {
        SymbolTable::default()
    }

    /// An empty table named `name` (OpenFST's `SymbolTable::Name()`).
    #[must_use]
    pub fn with_name(name: impl Into<String>) -> SymbolTable {
        SymbolTable {
            name: name.into(),
            ..SymbolTable::default()
        }
    }

    /// Builds a table from `(label, name)` pairs. Later pairs win on
    /// duplicates, as in OpenFST.
    #[must_use]
    pub fn from_pairs<I, S>(pairs: I) -> SymbolTable
    where
        I: IntoIterator<Item = (Label, S)>,
        S: AsRef<str>,
    {
        let pairs = pairs.into_iter();
        let mut table = SymbolTable::with_capacity(pairs.size_hint().0);
        for (label, name) in pairs {
            table.insert(label, Arc::from(name.as_ref()));
        }
        table
    }

    fn with_capacity(capacity: usize) -> SymbolTable {
        SymbolTable {
            name: String::new(),
            available_key: 0,
            entries: Vec::with_capacity(capacity),
            by_label: HashMap::with_capacity(capacity),
            by_name: HashMap::with_capacity(capacity),
        }
    }

    /// A table from the bridge's snapshot of an OpenFST table.
    pub(crate) fn from_data(data: openfst_sys::SymbolTableData) -> Result<SymbolTable> {
        let name = String::from_utf8(data.name).map_err(|error| {
            let source = error.utf8_error();
            Error::utf8("symbol table name", error.into_bytes(), source)
        })?;
        let mut table = SymbolTable::with_capacity(data.symbols.len());
        table.name = name;
        for symbol in data.symbols {
            let label = Label::try_from(symbol.label)?;
            let name = match std::str::from_utf8(&symbol.name) {
                Ok(name) => Arc::<str>::from(name),
                Err(source) => {
                    return Err(Error::utf8(
                        format!("symbol table name for label {label}"),
                        symbol.name,
                        source,
                    ))
                }
            };
            table.insert(label, name);
        }
        // OpenFST's next free key is at least one past every key; a table
        // that says otherwise is repaired rather than trusted.
        table.available_key = table.available_key.max(data.available_key);
        Ok(table)
    }

    /// The table as the bridge takes it.
    pub(crate) fn to_data(&self) -> openfst_sys::SymbolTableData {
        openfst_sys::SymbolTableData {
            name: self.name.clone().into_bytes(),
            available_key: self.available_key,
            symbols: self
                .entries
                .iter()
                .map(|(label, name)| openfst_sys::Symbol {
                    label: i64::from(*label),
                    name: name.as_bytes().to_vec(),
                })
                .collect(),
        }
    }

    fn insert(&mut self, label: Label, name: Arc<str>) {
        if let Some(&index) = self.by_label.get(&label) {
            let old_name = std::mem::replace(&mut self.entries[index].1, Arc::clone(&name));
            // The reverse mapping of a duplicated name belongs to the latest
            // label carrying it: hand it to the next such label, or drop it.
            if self.by_name.get(&old_name) == Some(&label) {
                self.hand_on(&old_name);
            }
        } else {
            self.by_label.insert(label, self.entries.len());
            self.entries.push((label, Arc::clone(&name)));
        }
        self.by_name.insert(name, label);
        self.available_key = self.available_key.max(i64::from(label) + 1);
    }

    /// Points `name` at the last remaining entry carrying it, or forgets it.
    fn hand_on(&mut self, name: &Arc<str>) {
        let heir = self
            .entries
            .iter()
            .rev()
            .find(|(_, entry_name)| entry_name == name)
            .map(|(entry_label, _)| *entry_label);
        match heir {
            Some(entry_label) => {
                self.by_name.insert(Arc::clone(name), entry_label);
            }
            None => {
                self.by_name.remove(name);
            }
        }
    }

    /// The table's name (OpenFST's `SymbolTable::Name()`): empty for a
    /// table built in Rust, whatever the FST or file carried otherwise.
    #[must_use]
    pub fn table_name(&self) -> &str {
        &self.name
    }

    /// Renames the table.
    pub fn set_table_name(&mut self, name: impl Into<String>) {
        self.name = name.into();
    }

    /// Adds `symbol` under the next free key and returns that key; the
    /// existing key when the table already has the symbol.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidLabel`] when the next free key is past `i32::MAX`,
    /// the most an arc label can hold.
    pub fn add_symbol(&mut self, symbol: impl Into<String>) -> Result<Label> {
        let symbol = symbol.into();
        if let Some(&label) = self.by_name.get(symbol.as_str()) {
            return Ok(label);
        }
        let label = Label::try_from(self.available_key)?;
        self.insert(label, Arc::from(symbol));
        Ok(label)
    }

    /// Adds `symbol` under `key` and returns `key`; the existing key, and
    /// no change, when the table already has the symbol (OpenFST ignores
    /// the new key too). A `key` the table already has is renamed. The next
    /// free key moves past `key` if it was not already.
    pub fn add_symbol_with_key(&mut self, symbol: impl Into<String>, key: Label) -> Label {
        let symbol = symbol.into();
        if let Some(&label) = self.by_name.get(symbol.as_str()) {
            return label;
        }
        self.insert(key, Arc::from(symbol));
        key
    }

    /// Removes the entry for `key`; false when there was none. The next
    /// free key does not move back, as in OpenFST.
    pub fn remove_symbol(&mut self, key: Label) -> bool {
        let Some(index) = self.by_label.remove(&key) else {
            return false;
        };
        let (_, name) = self.entries.remove(index);
        for later in self.by_label.values_mut() {
            if *later > index {
                *later -= 1;
            }
        }
        if self.by_name.get(&name) == Some(&key) {
            self.hand_on(&name);
        }
        true
    }

    /// The next free key: one past the largest key ever added, or `0`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidLabel`] when it is past `i32::MAX`.
    pub fn available_key(&self) -> Result<Label> {
        Label::try_from(self.available_key)
    }

    /// True when the table has an entry for `label`.
    #[must_use]
    pub fn contains_label(&self, label: Label) -> bool {
        self.by_label.contains_key(&label)
    }

    /// True when some entry is named `name`.
    #[must_use]
    pub fn contains_name(&self, name: &str) -> bool {
        self.by_name.contains_key(name)
    }

    /// The name of `label`, if the table has it.
    #[must_use]
    pub fn name(&self, label: Label) -> Option<&str> {
        self.by_label
            .get(&label)
            .map(|&index| &*self.entries[index].1)
    }

    /// The label named `name`, if the table has it.
    #[must_use]
    pub fn label(&self, name: &str) -> Option<Label> {
        self.by_name.get(name).copied()
    }

    /// Every `(label, name)` pair in table order.
    #[must_use]
    pub fn iter(&self) -> SymbolTableIter<'_> {
        SymbolTableIter {
            inner: self.entries.iter(),
        }
    }

    /// Number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when the table has no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// OpenFST's label-dependent checksum of the table
    /// (`SymbolTable::LabeledCheckSum()`), computed by OpenFST itself so it
    /// matches what any other OpenFST build reports for the same table.
    ///
    /// OpenFST's digest is a raw 32-byte buffer (`CheckSummer` in
    /// `compat.h`), not text; this returns its lowercase hex encoding, a
    /// 64-character string. A table with non-ASCII names has a digest with
    /// non-ASCII bytes, which the encoding makes printable.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the bridge fails.
    pub fn labeled_checksum(&self) -> Result<String> {
        crate::initialize();
        let digest = openfst_sys::symbol_table_checksum(&self.to_data())
            .map_err(|exception| Error::operation(Operation::SymbolTableChecksum, &exception))?;
        let mut hex = String::with_capacity(digest.len() * 2);
        for byte in &digest {
            // Writing to a `String` cannot fail.
            let _ = write!(hex, "{byte:02x}");
        }
        Ok(hex)
    }

    /// Reads a binary symbol table file (`SymbolTable::Write`'s format), as
    /// `fstcompile --isymbols` would read it. Its sizes are checked against
    /// the file before OpenFST reads anything.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] for an empty path, a file that cannot be read,
    /// or one that is not a well-formed table; [`Error::InvalidUtf8`] for a
    /// name that is not UTF-8; [`Error::InvalidLabel`] for a key outside
    /// the 32-bit label range.
    pub fn read_file(path: impl AsRef<Path>) -> Result<SymbolTable> {
        crate::initialize();
        let bytes = path_for(path.as_ref(), Operation::SymbolTableRead)?;
        let data = openfst_sys::symbol_table_read_file(bytes)
            .map_err(|exception| Error::operation(Operation::SymbolTableRead, &exception))?;
        SymbolTable::from_data(data)
    }

    /// [`SymbolTable::read_file`] on bytes already in memory.
    ///
    /// # Errors
    ///
    /// As [`SymbolTable::read_file`].
    pub fn read_bytes(bytes: &[u8]) -> Result<SymbolTable> {
        crate::initialize();
        let data = openfst_sys::symbol_table_read_bytes(bytes)
            .map_err(|exception| Error::operation(Operation::SymbolTableRead, &exception))?;
        SymbolTable::from_data(data)
    }

    /// Reads a text symbol table file: one `symbol key` pair per line,
    /// separated by whitespace, as `fstcompile --isymbols` reads it. The
    /// table is named after the file, as OpenFST names it.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] for an empty path, a file that cannot be read,
    /// or a line that is not a symbol and a key; [`Error::InvalidUtf8`] for
    /// a symbol that is not UTF-8; [`Error::InvalidLabel`] for a key
    /// outside the 32-bit label range.
    pub fn read_text_file(path: impl AsRef<Path>) -> Result<SymbolTable> {
        crate::initialize();
        let bytes = path_for(path.as_ref(), Operation::SymbolTableRead)?;
        let data = openfst_sys::symbol_table_read_text_file(bytes)
            .map_err(|exception| Error::operation(Operation::SymbolTableRead, &exception))?;
        SymbolTable::from_data(data)
    }

    /// [`SymbolTable::read_text_file`] on text already in memory; the table
    /// name is empty.
    ///
    /// # Errors
    ///
    /// As [`SymbolTable::read_text_file`].
    pub fn read_text(text: &str) -> Result<SymbolTable> {
        crate::initialize();
        let data = openfst_sys::symbol_table_read_text(text.as_bytes())
            .map_err(|exception| Error::operation(Operation::SymbolTableRead, &exception))?;
        SymbolTable::from_data(data)
    }

    /// Writes the table in OpenFST's binary format, creating or truncating
    /// the file.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] for an empty path or a file that cannot be
    /// written.
    pub fn write_file(&self, path: impl AsRef<Path>) -> Result<()> {
        crate::initialize();
        let bytes = path_for(path.as_ref(), Operation::SymbolTableWrite)?;
        openfst_sys::symbol_table_write_file(&self.to_data(), bytes)
            .map_err(|exception| Error::operation(Operation::SymbolTableWrite, &exception))
    }

    /// The table in OpenFST's binary format.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the bridge fails.
    pub fn write_bytes(&self) -> Result<Vec<u8>> {
        crate::initialize();
        openfst_sys::symbol_table_write_bytes(&self.to_data())
            .map_err(|exception| Error::operation(Operation::SymbolTableWrite, &exception))
    }

    /// Writes the table as text, one `symbol<TAB>key` line per entry,
    /// creating or truncating the file.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] for an empty path or a file that cannot be
    /// written.
    pub fn write_text_file(&self, path: impl AsRef<Path>) -> Result<()> {
        crate::initialize();
        let bytes = path_for(path.as_ref(), Operation::SymbolTableWrite)?;
        openfst_sys::symbol_table_write_text_file(&self.to_data(), bytes)
            .map_err(|exception| Error::operation(Operation::SymbolTableWrite, &exception))
    }

    /// The table as text, one `symbol<TAB>key` line per entry.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the bridge fails, and
    /// [`Error::InvalidUtf8`] should OpenFST render anything that is not
    /// UTF-8 (it does not for a table whose names are).
    pub fn write_text(&self) -> Result<String> {
        crate::initialize();
        let text = openfst_sys::symbol_table_write_text(&self.to_data())
            .map_err(|exception| Error::operation(Operation::SymbolTableWrite, &exception))?;
        String::from_utf8(text).map_err(|error| {
            let source = error.utf8_error();
            Error::utf8("symbol table text", error.into_bytes(), source)
        })
    }
}

impl<S: AsRef<str>> FromIterator<(Label, S)> for SymbolTable {
    fn from_iter<I: IntoIterator<Item = (Label, S)>>(pairs: I) -> SymbolTable {
        SymbolTable::from_pairs(pairs)
    }
}

/// Iterator over the `(label, name)` pairs of a [`SymbolTable`], in table
/// order.
#[derive(Clone, Debug)]
pub struct SymbolTableIter<'a> {
    inner: std::slice::Iter<'a, (Label, Arc<str>)>,
}

impl<'a> Iterator for SymbolTableIter<'a> {
    type Item = (Label, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|(label, name)| (*label, &**name))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl ExactSizeIterator for SymbolTableIter<'_> {}

impl DoubleEndedIterator for SymbolTableIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner
            .next_back()
            .map(|(label, name)| (*label, &**name))
    }
}

impl std::iter::FusedIterator for SymbolTableIter<'_> {}

impl<'a> IntoIterator for &'a SymbolTable {
    type Item = (Label, &'a str);
    type IntoIter = SymbolTableIter<'a>;

    fn into_iter(self) -> SymbolTableIter<'a> {
        self.iter()
    }
}

/// Owning iterator over the `(label, name)` pairs of a [`SymbolTable`], in
/// table order.
#[derive(Debug)]
pub struct SymbolTableIntoIter {
    inner: std::vec::IntoIter<(Label, Arc<str>)>,
}

impl Iterator for SymbolTableIntoIter {
    type Item = (Label, String);

    fn next(&mut self) -> Option<Self::Item> {
        self.inner
            .next()
            .map(|(label, name)| (label, String::from(&*name)))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl ExactSizeIterator for SymbolTableIntoIter {}

impl DoubleEndedIterator for SymbolTableIntoIter {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner
            .next_back()
            .map(|(label, name)| (label, String::from(&*name)))
    }
}

impl std::iter::FusedIterator for SymbolTableIntoIter {}

impl IntoIterator for SymbolTable {
    type Item = (Label, String);
    type IntoIter = SymbolTableIntoIter;

    fn into_iter(self) -> SymbolTableIntoIter {
        SymbolTableIntoIter {
            inner: self.entries.into_iter(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SymbolTable;
    use crate::types::Label;

    fn label(raw: i32) -> Label {
        Label::from_raw(raw).unwrap()
    }

    #[test]
    fn lookups_both_ways() {
        let table = SymbolTable::from_pairs([
            (Label::EPSILON, "<epsilon>"),
            (label(2_031_616), "OPEN(Quantity)"),
        ]);
        assert_eq!(table.name(label(2_031_616)), Some("OPEN(Quantity)"));
        assert_eq!(table.label("OPEN(Quantity)"), Some(label(2_031_616)));
        assert_eq!(table.label("missing"), None);
        assert_eq!(table.name(label(7)), None);
        assert_eq!(table.len(), 2);
        assert_eq!(table.iter().count(), 2);
        let mut by_ref = Vec::new();
        for (label, name) in &table {
            by_ref.push((label, name));
        }
        assert_eq!(by_ref[0], (Label::EPSILON, "<epsilon>"));
        let owned: Vec<(Label, String)> = table.clone().into_iter().collect();
        assert_eq!(owned[1], (label(2_031_616), "OPEN(Quantity)".to_owned()));
        let collected: SymbolTable = owned.into_iter().collect();
        assert_eq!(collected, table);
    }

    #[test]
    fn duplicate_label_replaces_name() {
        let table = SymbolTable::from_pairs([(label(5), "a"), (label(5), "b")]);
        assert_eq!(table.name(label(5)), Some("b"));
        assert_eq!(table.label("a"), None);
        assert_eq!(table.label("b"), Some(label(5)));
        assert_eq!(table.len(), 1);
    }

    #[test]
    fn renaming_a_label_keeps_a_duplicated_name_owned_elsewhere() {
        // "a" is owned by label 6 after the second pair; renaming label 5
        // must not take it away.
        let table = SymbolTable::from_pairs([(label(5), "a"), (label(6), "a"), (label(5), "b")]);
        assert_eq!(table.name(label(5)), Some("b"));
        assert_eq!(table.name(label(6)), Some("a"));
        assert_eq!(table.label("a"), Some(label(6)));
        assert_eq!(table.label("b"), Some(label(5)));
        assert_eq!(table.len(), 2);
    }

    #[test]
    fn renaming_the_owner_of_a_duplicated_name_hands_it_on() {
        // Label 6 owns "a" after the second pair; renaming it hands "a" back
        // to the latest remaining label carrying it.
        let table = SymbolTable::from_pairs([(label(5), "a"), (label(6), "a"), (label(6), "b")]);
        assert_eq!(table.name(label(5)), Some("a"));
        assert_eq!(table.name(label(6)), Some("b"));
        assert_eq!(table.label("a"), Some(label(5)));
        assert_eq!(table.label("b"), Some(label(6)));
    }

    #[test]
    fn adding_and_removing_symbols_follows_openfst() {
        let mut table = SymbolTable::with_name("toy");
        assert_eq!(table.table_name(), "toy");
        assert_eq!(table.available_key().unwrap(), label(0));
        assert_eq!(table.add_symbol("<eps>").unwrap(), label(0));
        assert_eq!(table.add_symbol("a").unwrap(), label(1));
        assert_eq!(table.add_symbol("a").unwrap(), label(1), "already present");
        assert_eq!(table.add_symbol_with_key("z", label(10)), label(10));
        assert_eq!(table.add_symbol_with_key("z", label(11)), label(10));
        assert_eq!(table.available_key().unwrap(), label(11));
        assert_eq!(table.add_symbol("b").unwrap(), label(11));
        assert!(table.contains_label(label(10)));
        assert!(table.contains_name("z"));
        assert!(!table.contains_name("y"));

        assert!(table.remove_symbol(label(1)));
        assert!(!table.remove_symbol(label(1)));
        assert!(!table.contains_label(label(1)));
        assert_eq!(table.label("a"), None);
        assert_eq!(table.name(label(10)), Some("z"), "later entries reindexed");
        assert_eq!(table.name(label(11)), Some("b"));
        assert_eq!(table.len(), 3);
        assert_eq!(
            table.available_key().unwrap(),
            label(12),
            "the next free key never moves back"
        );
        assert_eq!(table.add_symbol("c").unwrap(), label(12));
        table.set_table_name("renamed");
        assert_eq!(table.table_name(), "renamed");
    }

    #[test]
    fn removing_the_owner_of_a_duplicated_name_hands_it_on() {
        let mut table = SymbolTable::from_pairs([(label(5), "a"), (label(6), "a")]);
        assert_eq!(table.label("a"), Some(label(6)));
        assert!(table.remove_symbol(label(6)));
        assert_eq!(table.label("a"), Some(label(5)));
        assert!(table.remove_symbol(label(5)));
        assert_eq!(table.label("a"), None);
        assert!(table.is_empty());
    }

    #[test]
    fn equality_ignores_the_next_free_key_but_not_the_name() {
        let mut removed = SymbolTable::from_pairs([(label(1), "a"), (label(9), "b")]);
        assert!(removed.remove_symbol(label(9)));
        let fresh = SymbolTable::from_pairs([(label(1), "a")]);
        assert_eq!(removed, fresh);
        assert_ne!(removed.available_key(), fresh.available_key());
        let named = SymbolTable::with_name("x");
        assert_ne!(named, SymbolTable::new());
    }
}
