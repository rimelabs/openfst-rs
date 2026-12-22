//! Symbol tables: the names an FST attaches to its labels.
//!
//! A [`SymbolTable`] is a snapshot taken when it is read from an FST
//! ([`FstView::input_symbols`](crate::FstView::input_symbols) and
//! [`FstView::output_symbols`](crate::FstView::output_symbols)); lookups are
//! plain hash-map lookups with no FFI involved. The crate never writes
//! symbol tables.

use std::collections::HashMap;
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::types::Label;

/// A snapshot of an OpenFST `SymbolTable`: label to name and name to label.
///
/// Each name is stored once and shared between the two directions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SymbolTable {
    entries: Vec<(Label, Arc<str>)>,
    by_label: HashMap<Label, usize>,
    by_name: HashMap<Arc<str>, Label>,
}

impl SymbolTable {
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
            entries: Vec::with_capacity(capacity),
            by_label: HashMap::with_capacity(capacity),
            by_name: HashMap::with_capacity(capacity),
        }
    }

    pub(crate) fn from_symbols(symbols: Vec<openfst_sys::Symbol>) -> Result<SymbolTable> {
        let mut table = SymbolTable::with_capacity(symbols.len());
        for symbol in symbols {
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
        Ok(table)
    }

    fn insert(&mut self, label: Label, name: Arc<str>) {
        if let Some(&index) = self.by_label.get(&label) {
            let old_name = std::mem::replace(&mut self.entries[index].1, Arc::clone(&name));
            // The reverse mapping of a duplicated name belongs to the latest
            // label carrying it: hand it to the next such label, or drop it.
            if self.by_name.get(&old_name) == Some(&label) {
                let heir = self
                    .entries
                    .iter()
                    .rev()
                    .find(|(_, entry_name)| *entry_name == old_name)
                    .map(|(entry_label, _)| *entry_label);
                match heir {
                    Some(entry_label) => {
                        self.by_name.insert(old_name, entry_label);
                    }
                    None => {
                        self.by_name.remove(&old_name);
                    }
                }
            }
        } else {
            self.by_label.insert(label, self.entries.len());
            self.entries.push((label, Arc::clone(&name)));
        }
        self.by_name.insert(name, label);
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
}
