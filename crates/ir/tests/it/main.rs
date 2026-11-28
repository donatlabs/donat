//! This crate's integration tests, as one test binary.
//!
//! A file directly under `tests/` is a crate of its own: Cargo compiles it and
//! links it against the whole dependency graph separately. Here each of those
//! files is a module, so the crate is linked once for all of them.
//!
//! To run what used to be `--test <name>`:
//!
//! ```text
//! cargo test -p donat-ir --test it <name>::
//! ```
//!
//! A new test file goes in this directory **and** gets a `mod` line below.
//! `scripts/check_test_modules.py` refuses a file that is here but not
//! declared, because such a file compiles into nothing and its tests would
//! pass by never running.

mod ir_structure;
mod value_contract_adapter;
