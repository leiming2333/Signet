//! Regenerates `src/bindings.ts` without launching the desktop window.
//!
//! Usage (from `src-tauri/`):
//!
//! ```text
//! cargo run --bin export_bindings --features export-bindings
//! ```
//!
//! The generated file is the single TypeScript source of truth for the IPC
//! contract; it must never be edited by hand. Contract changes start in Rust and
//! `contract.md`, then this command is re-run.

fn main() {
    match signet_lib::export_bindings() {
        Ok(()) => println!("bindings exported to ../src/bindings.ts"),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
