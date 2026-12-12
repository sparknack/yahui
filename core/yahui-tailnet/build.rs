//! With the `embedded` feature: links the Go wrapper's static archive
//! (`libyahui_tailnet.a`, built by apple/scripts/build-tailnet.sh for the
//! target being compiled) from `YAHUI_TAILNET_LIB_DIR`. Without it: nothing.

fn main() {
    println!("cargo:rerun-if-env-changed=YAHUI_TAILNET_LIB_DIR");
    if std::env::var_os("CARGO_FEATURE_EMBEDDED").is_none() {
        return;
    }
    let Some(dir) = std::env::var_os("YAHUI_TAILNET_LIB_DIR").filter(|d| !d.is_empty()) else {
        eprintln!(
            "error: the `embedded` feature of yahui-tailnet needs YAHUI_TAILNET_LIB_DIR: \
             the directory holding libyahui_tailnet.a for this target \
             (apple/scripts/build-tailnet.sh builds it)"
        );
        std::process::exit(1);
    };
    let dir = std::path::PathBuf::from(dir);
    println!(
        "cargo:rerun-if-changed={}",
        dir.join("libyahui_tailnet.a").display()
    );
    println!("cargo:rustc-link-search=native={}", dir.display());
    // Bundled into the rlib, and so into a staticlib that depends on it.
    println!("cargo:rustc-link-lib=static=yahui_tailnet");
    // What the Go runtime and its network code need on Apple systems.
    if std::env::var("CARGO_CFG_TARGET_VENDOR").as_deref() == Ok("apple") {
        println!("cargo:rustc-link-lib=resolv");
        println!("cargo:rustc-link-lib=framework=CoreFoundation");
        println!("cargo:rustc-link-lib=framework=Security");
    }
}
