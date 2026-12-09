//! Shim for herdr's `crate::platform` (src/platform/*), which is the OS
//! process/PTY/socket layer. `raw_input.rs` reads one flag from it, on the
//! server-side input path only (not used by a protocol client). Mirrors
//! src/platform/mod.rs `capabilities()`; checked by `tests/shim_drift.rs`.

pub(crate) struct PlatformCapabilities {
    pub(crate) preserve_legacy_doubled_escape_input: bool,
}

pub(crate) fn capabilities() -> PlatformCapabilities {
    PlatformCapabilities {
        preserve_legacy_doubled_escape_input: cfg!(target_os = "macos"),
    }
}
