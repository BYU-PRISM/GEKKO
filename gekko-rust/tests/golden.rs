//! The input files that this crate writes are compared with the files
//! Python GEKKO wrote for the same model (tests/fixtures, made by
//! tools/freeze_fixtures.py). No solver is needed.

mod common;
mod models;

use common::assert_same_files;

#[test]
fn hs71_files_match_python() {
    assert_same_files(&mut models::hs71().m, "hs71");
}

#[test]
fn expression_text_matches_python() {
    assert_same_files(&mut models::expressions(), "expressions");
}

#[test]
fn mpc_files_match_python() {
    assert_same_files(&mut models::mpc().m, "mpc");
}

#[test]
fn estimation_files_match_python() {
    assert_same_files(&mut models::estimation().m, "estimation");
}

#[test]
fn connection_files_match_python() {
    assert_same_files(&mut models::connections().m, "connections");
}

#[test]
fn integer_files_match_python() {
    assert_same_files(&mut models::integer().m, "integer");
}

#[test]
fn simulation_files_match_python() {
    assert_same_files(&mut models::simulation().m, "simulation");
}
