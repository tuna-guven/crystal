//! Checks that are never part of a release build: the property tests at
//! every trust boundary (`hostile_input`, test builds only) and the fuzz
//! targets' entry points (`fuzz`, cargo-fuzz builds only, re-exported by
//! src/lib.rs as `crystal::fuzz` for fuzz/). Both feed hostile bytes
//! through the real code paths of the other layers and change nothing in
//! them.

/// Property tests at every trust boundary (step AR5).
#[cfg(test)]
mod hostile_input;

/// The fuzz targets' entry points; only in cargo-fuzz builds (fuzz/).
#[cfg(fuzzing)]
pub mod fuzz;
