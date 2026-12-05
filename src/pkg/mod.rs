//! Package support for `prtw-pkg`.
//!
//! The code lives outside the init binary: only the `prtw-pkg` target includes
//! this module. It intentionally uses `std` only, so packages can be created
//! and installed without pulling in external crates.

pub mod keystore;
pub mod manifest;
pub mod package;
pub mod repository;
pub mod sha256;
pub mod tar;

#[cfg(test)]
mod tests;
