//! The committed Swift bindings (apple/Packages/YahuiKit) match this crate:
//! regenerates them from the built library, as apple/scripts/gen-bindings.sh
//! does, and compares.

use std::path::{Path, PathBuf};

/// The cdylib Cargo built next to this test's dependencies.
fn library() -> PathBuf {
    let name = if cfg!(target_os = "macos") {
        "libyahui_ffi.dylib"
    } else {
        "libyahui_ffi.so"
    };
    let exe = std::env::current_exe().unwrap();
    if let Some(p) = exe.ancestors().skip(1).map(|d| d.join(name)).find(|p| p.is_file()) {
        return p;
    }
    // Cargo's per-unit build directories (`build/yahui-ffi/<hash>/out/`):
    // the library is a sibling unit of this test; take the newest.
    exe.ancestors()
        .find(|d| d.file_name().is_some_and(|n| n == "yahui-ffi") && d.parent().is_some_and(|p| p.ends_with("build")))
        .and_then(|unit| std::fs::read_dir(unit).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("out").join(name))
        .filter(|p| p.is_file())
        .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok())
        .unwrap_or_else(|| panic!("{name} not found above {}", exe.display()))
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[test]
fn committed_swift_bindings_are_current() {
    let out = tempfile::tempdir().unwrap();
    let utf8 = |p: &Path| camino::Utf8PathBuf::from_path_buf(p.to_owned()).unwrap();
    uniffi::generate_swift_bindings(uniffi::SwiftBindingsOptions {
        generate_swift_sources: true,
        generate_headers: true,
        generate_modulemap: true,
        source: utf8(&library()),
        out_dir: utf8(out.path()),
        xcframework: false,
        module_name: Some("yahui_ffiFFI".into()),
        modulemap_filename: Some("module.modulemap".into()),
        metadata_no_deps: false,
        link_frameworks: Vec::new(),
        config: None,
    })
    .expect("generate the Swift bindings");
    let pkg = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apple/Packages/YahuiKit");
    for (committed, generated) in [
        ("Sources/YahuiFFI/yahui_ffi.swift", "yahui_ffi.swift"),
        ("Headers/yahui_ffiFFI.h", "yahui_ffiFFI.h"),
        ("Headers/module.modulemap", "module.modulemap"),
    ] {
        assert!(
            read(&pkg.join(committed)) == read(&out.path().join(generated)),
            "apple/Packages/YahuiKit/{committed} is stale: run apple/scripts/gen-bindings.sh"
        );
    }
}
