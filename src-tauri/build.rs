//! Build script.
//!
//! Besides `tauri-build`'s normal work, this wires the Windows Common Controls
//! 6.0 assembly into test binaries.
//!
//! Why: the Tauri GUI stack (`tauri-runtime-wry` → `tao` → `muda`) imports
//! `comctl32.dll!TaskDialogIndirect`. That export only exists in the Common
//! Controls 6.0 side-by-side assembly, which an executable selects through its
//! embedded manifest. `tauri-build` supplies a manifest for the application
//! binary, but `cargo test` links the library unit tests without one, so they
//! load the legacy `comctl32.dll` v5 and die at load time with
//! `STATUS_ENTRYPOINT_NOT_FOUND (0xc0000139)` before a single test runs.
//!
//! Declaring the assembly for test targets keeps `cargo test` usable, which the
//! project requires (`AGENTS.md` §7.2, §8). It changes nothing about the shipped
//! binary.

fn main() {
    tauri_build::build();

    // Windows-only: the flag is an MSVC linker argument. Linux and macOS
    // linkers treat it as a file path and fail with
    // "cannot open /MANIFESTDEPENDENCY:...", which broke their release builds.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // `cargo:rustc-link-arg` covers the library unit-test harness
    // (0xc0000139 happens there); `rustc-link-arg-tests` only covers
    // `[[test]]` targets, which this crate has none of. The switch is a no-op
    // for the application binary, whose manifest tauri-build already embeds.
    println!(
        "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' \
         name='Microsoft.Windows.Common-Controls' version='6.0.0.0' \
         publicKeyToken='6595b64144ccf1df' language='*' processorArchitecture='*'"
    );
}
