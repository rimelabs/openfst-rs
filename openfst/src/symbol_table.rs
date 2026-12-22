//! Symbol tables: the names an FST attaches to its labels.
//!
//! A [`SymbolTable`] is a snapshot taken when it is read from an FST
//! ([`FstView::input_symbols`](crate::FstView::input_symbols) and
//! [`FstView::output_symbols`](crate::FstView::output_symbols)); lookups are
//! plain hash-map lookups with no FFI involved. The crate never writes
//! symbol tables.

use std::collections::HashMap;

use crate::error::{Error, Result};
use crate::Label;

/// A snapshot of an OpenFST `SymbolTable`: label to name and name to label.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SymbolTable {
    entries: Vec<(Label, String)>,
    by_label: HashMap<Label, usize>,
    by_name: HashMap<String, Label>,
}

impl SymbolTable {
    /// Builds a table from `(label, name)` pairs. Later pairs win on
    /// duplicates, as in OpenFST.
    pub fn from_pairs<I, S>(pairs: I) -> SymbolTable
    where
        I: IntoIterator<Item = (Label, S)>,
        S: Into<String>,
    {
        let mut table = SymbolTable::default();
        for (label, name) in pairs {
            table.insert(label, name.into());
        }
        table
    }

    pub(crate) fn from_symbols(symbols: Vec<openfst_sys::Symbol>) -> Result<SymbolTable> {
        let mut table = SymbolTable::default();
        for symbol in symbols {
            let label = Label::try_from(symbol.label).map_err(|_| Error::InvalidLabel {
                label: symbol.label,
            })?;
            let name = String::from_utf8(symbol.name).map_err(|error| {
                Error::utf8(
                    format!("symbol table name for label {label}"),
                    error.into_bytes(),
                )
            })?;
            table.insert(label, name);
        }
        Ok(table)
    }

    fn insert(&mut self, label: Label, name: String) {
        if let Some(&index) = self.by_label.get(&label) {
            let old_name = self.entries[index].1.clone();
            self.entries[index].1 = name.clone();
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
            self.entries.push((label, name.clone()));
        }
        self.by_name.insert(name, label);
    }

    /// The name of `label`, if the table has it.
    pub fn name(&self, label: Label) -> Option<&str> {
        self.by_label
            .get(&label)
            .map(|&index| self.entries[index].1.as_str())
    }

    /// The label named `name`, if the table has it.
    pub fn label(&self, name: &str) -> Option<Label> {
        self.by_name.get(name).copied()
    }

    /// Every `(label, name)` pair in table order.
    pub fn iter(&self) -> impl Iterator<Item = (Label, &str)> + '_ {
        self.entries
            .iter()
            .map(|(label, name)| (*label, name.as_str()))
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when the table has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::SymbolTable;

    #[test]
    fn lookups_both_ways() {
        let table = SymbolTable::from_pairs([(0, "<epsilon>"), (2031616, "OPEN(Quantity)")]);
        assert_eq!(table.name(2031616), Some("OPEN(Quantity)"));
        assert_eq!(table.label("OPEN(Quantity)"), Some(2031616));
        assert_eq!(table.label("missing"), None);
        assert_eq!(table.name(7), None);
        assert_eq!(table.len(), 2);
        assert_eq!(table.iter().count(), 2);
    }

    #[test]
    fn duplicate_label_replaces_name() {
        let table = SymbolTable::from_pairs([(5, "a"), (5, "b")]);
        assert_eq!(table.name(5), Some("b"));
        assert_eq!(table.label("a"), None);
        assert_eq!(table.label("b"), Some(5));
        assert_eq!(table.len(), 1);
    }

    #[test]
    fn renaming_a_label_keeps_a_duplicated_name_owned_elsewhere() {
        // "a" is owned by label 6 after the second pair; renaming label 5
        // must not take it away.
        let table = SymbolTable::from_pairs([(5, "a"), (6, "a"), (5, "b")]);
        assert_eq!(table.name(5), Some("b"));
        assert_eq!(table.name(6), Some("a"));
        assert_eq!(table.label("a"), Some(6));
        assert_eq!(table.label("b"), Some(5));
        assert_eq!(table.len(), 2);
    }

    #[test]
    fn renaming_the_owner_of_a_duplicated_name_hands_it_on() {
        // Label 6 owns "a" after the second pair; renaming it hands "a" back
        // to the latest remaining label carrying it.
        let table = SymbolTable::from_pairs([(5, "a"), (6, "a"), (6, "b")]);
        assert_eq!(table.name(5), Some("a"));
        assert_eq!(table.name(6), Some("b"));
        assert_eq!(table.label("a"), Some(5));
        assert_eq!(table.label("b"), Some(6));
    }
}
