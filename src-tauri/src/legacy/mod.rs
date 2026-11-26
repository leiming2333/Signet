//! Temporary home of the pre-contract SSH prototype.
//!
//! `commands` and `ssh` are kept registered so the existing prototype UI keeps
//! working during the P1 migration. They are not part of the generated bindings
//! and must be deleted once the target commands replace them.

pub mod commands;
pub mod error;
pub mod ssh;
