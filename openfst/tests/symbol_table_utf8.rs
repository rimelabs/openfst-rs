//! A symbol table whose name is not valid UTF-8 must surface as
//! `Error::InvalidUtf8`, never as a process abort: names cross the bridge
//! as bytes and are validated in Rust, since `rust::String` throws on
//! non-UTF-8 bytes. The child process below opens a copy of
//! `testdata/toy_classify.far` whose name for label 97 (`0x61`, four bytes)
//! is overwritten in place with four bytes that are not UTF-8, then reads
//! the output symbol table.

#![cfg(unix)]

use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::Command;

use openfst::{Error, Far, FstView};

mod common;

/// Set in the child process to the path of the patched FAR.
const CHILD_FAR: &str = "OPENFST_RS_UTF8_CHILD_FAR";

/// A copy of the fixture with the name of label 97 overwritten by bytes
/// that are not UTF-8, in a temporary directory that lives as long as the
/// returned handle.
fn patched_far() -> (tempfile::TempDir, PathBuf) {
    let original = std::fs::read(common::testdata("toy_classify.far")).unwrap();
    // Symbol-table names are stored length-prefixed (int32, little-endian),
    // so matching the prefix too pins the match to the name field rather
    // than to the same four bytes anywhere in the FST data.
    let needle: &[u8] = &[4, 0, 0, 0, b'0', b'x', b'6', b'1'];
    let matches: Vec<usize> = original
        .windows(needle.len())
        .enumerate()
        .filter(|(_, window)| *window == needle)
        .map(|(offset, _)| offset)
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "the fixture must name label 97 as 0x61 exactly once"
    );
    let name_offset = matches[0] + 4;
    let mut patched = original;
    patched[name_offset..name_offset + 4].copy_from_slice(&[0xff, 0xfe, 0xfd, 0xfc]);
    let directory = tempfile::TempDir::new().unwrap();
    let path = directory.path().join("non_utf8_symbol.far");
    std::fs::write(&path, patched).unwrap();
    (directory, path)
}

#[test]
fn non_utf8_symbol_name_is_an_error_not_an_abort() {
    if let Some(path) = std::env::var_os(CHILD_FAR) {
        let far = Far::open(path).unwrap();
        let grammar = far.get("TOKENIZE_AND_CLASSIFY").unwrap();
        match grammar.output_symbols() {
            Err(Error::InvalidUtf8 {
                what,
                bytes,
                source,
            }) => {
                assert_eq!(what, "symbol table name for label 97");
                assert_eq!(bytes, vec![0xff, 0xfe, 0xfd, 0xfc]);
                assert_eq!(source.valid_up_to(), 0);
                println!("child: output_symbols returned InvalidUtf8 as expected");
            }
            other => panic!("expected InvalidUtf8, got {other:?}"),
        }
        return;
    }

    let (directory, path) = patched_far();
    let output = Command::new(std::env::current_exe().unwrap())
        .arg("non_utf8_symbol_name_is_an_error_not_an_abort")
        .arg("--exact")
        .arg("--nocapture")
        .env(CHILD_FAR, &path)
        .output()
        .unwrap();
    drop(directory);
    let status = output.status;
    assert!(
        status.success(),
        "reading a non-UTF-8 symbol name killed the child process: exit code {:?}, signal {:?} \
         (6 = SIGABRT from std::terminate in a noexcept cxx shim)",
        status.code(),
        status.signal()
    );
    // libtest exits 0 when a filter matches nothing, so the child's
    // sentinel is what proves the test body ran.
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("child: output_symbols returned InvalidUtf8 as expected"),
        "the child did not run the test body; stdout:\n{stdout}"
    );
}
