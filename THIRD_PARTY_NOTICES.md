# Third-party notices

Yahui itself is licensed under the MIT License; see [LICENSE](LICENSE). This file lists the third-party components that Yahui ships or compiles in, and the license of each. Full license texts are in the files referenced below or in each upstream repository.

Shipped artifacts:

- The Mac app and the iPhone/iPad app, which link `YahuiFFI.xcframework` (Rust, `core/yahui-ffi`; its iOS slices also carry the device's Tailscale node, written in Go, [section 4](#4-go-modules-in-the-tailscale-node)) and `GhosttyKit.xcframework` (Ghostty), and carry the web resources in `apple/Packages/YahuiApp/Sources/ChatHost/Resources/`. The Mac app also carries `Sparkle.framework` (its update; [section 6](#6-swift-packages)).
- `yahui-gateway` (Rust): a macOS binary in the Mac app, and static Linux binaries (x86_64 and aarch64, musl) that the Mac app installs on remote machines.
- `yahui` (Rust, `core/yahui-cli`), a command-line client in the same workspace. The Mac release does not package it; its crates are included in section 1.
- The relay Worker in `relay/cloudflare/`, which users deploy to their own Cloudflare account.

Contents:

1. [Rust crates](#1-rust-crates)
2. [Herdr upstream](#2-herdr-upstream)
3. [Ghostty and GhosttyKit](#3-ghostty-and-ghosttykit)
4. [Go modules in the Tailscale node](#4-go-modules-in-the-tailscale-node)
5. [JavaScript](#5-javascript)
6. [Swift packages](#6-swift-packages)
7. [Other resources and trademarks](#7-other-resources-and-trademarks)
8. [License files in this repository](#8-license-files-in-this-repository)
9. [Programs downloaded at run time](#9-programs-downloaded-at-run-time)
10. [Tools the release build downloads](#10-tools-the-release-build-downloads)

## Machine resource sampling

The source uses [sysinfo 0.33.1](https://github.com/GuillaumeGomez/sysinfo/tree/v0.33.1)
(MIT; [license](https://github.com/GuillaumeGomez/sysinfo/blob/v0.33.1/LICENSE))
with only its `system` feature enabled. CPU and physical RAM are sampled; process,
disk and network inventories are not collected. Its Apple dependency
`core-foundation-sys 0.8.7` is MIT OR Apache-2.0. These are runtime dependencies
of the gateway, not the Apple UI library. Windows-only transitive dependencies
in Cargo.lock are not built for Yahui's shipped targets.

## 1. Rust crates

Rust entries are generated from `core/Cargo.lock` with `cargo metadata`. The workspace's own path crates (`yahui-*`, `herdr-*`, `hc-*`) are Yahui code and are not listed; the Herdr sources that some of them compile are listed in [section 2](#2-herdr-upstream).

Shipped targets: `aarch64-apple-darwin`, `aarch64-apple-ios` (and its simulator), `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`.

- **runtime**: reached through normal dependencies and linked into a shipped binary or library on at least one shipped target. `yahui-ffi` also builds the `uniffi-bindgen-swift` helper binary that generates the Swift bindings, so the UniFFI code generator crates are counted here.
- **build**: reached only through build dependencies or procedural macros; used while compiling and not linked into the output.
- Dev-only: none. Every crate that the workspace's dev-dependencies use is also reached through normal or build dependencies, so it is listed below.

### 1.1 Summary of shipped crates by license

`MIT/Apache-2.0`, `Apache-2.0/MIT` and `Apache-2.0 OR MIT` are counted as `MIT OR Apache-2.0`. The full table shows each crate's license field as declared.

| License (normalized) | Crates |
|---|---:|
| `MIT OR Apache-2.0` | 140 |
| `MIT` | 52 |
| `MPL-2.0` | 9 |
| `Apache-2.0` | 4 |
| `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | 2 |
| `CDLA-Permissive-2.0` | 2 |
| `ISC` | 2 |
| `Zlib` | 2 |
| `(MIT OR Apache-2.0) AND Unicode-3.0` | 1 |
| `0BSD OR MIT OR Apache-2.0` | 1 |
| `Apache-2.0 AND ISC` | 1 |
| `Apache-2.0 OR BSL-1.0` | 1 |
| `Apache-2.0 OR ISC OR MIT` | 1 |
| `BSD-2-Clause OR Apache-2.0 OR MIT` | 1 |
| `BSD-3-Clause` | 1 |
| `MIT OR Zlib OR Apache-2.0` | 1 |
| `Unlicense OR MIT` | 1 |
| **Total** | **222** |

### 1.2 Code in shipped crates that is not Rust or has its own license

- `libsqlite3-sys` 0.35.0 (through `rusqlite` with the `bundled` feature) compiles the SQLite amalgamation 3.50.2. SQLite is in the public domain; the crate's own code is MIT.
- `ring` 0.17.14 contains C and assembly code from BoringSSL. Its license files (`LICENSE`, `LICENSE-BoringSSL`, `LICENSE-other-bits`) cover ring's own code (ISC), code from BoringSSL (Apache-2.0 or ISC, stated at the top of each file) and code from `once_cell` (Apache-2.0 or MIT).
- `webpki-roots` 0.26.11 and 1.0.12 contain the Mozilla CA certificate list under CDLA-Permissive-2.0.
- `unicode-ident` 1.0.27 contains Unicode data under Unicode-3.0.
- The UniFFI crates (`uniffi*` 0.32.2, MPL-2.0) do not include a license file in their published packages; the license comes from their `Cargo.toml` and the repository https://github.com/mozilla/uniffi-rs.
- Toolchain: every Rust binary links the Rust standard library (MIT OR Apache-2.0). The Linux `yahui-gateway` binaries are statically linked against musl libc (MIT).

### 1.3 Shipped crates

| Crate | Version | License (as declared) | Use | Repository |
|---|---|---|---|---|
| adler2 | 2.0.1 | `0BSD OR MIT OR Apache-2.0` | runtime | https://github.com/oyvindln/adler2 |
| allocator-api2 | 0.2.21 | `MIT OR Apache-2.0` | runtime | https://github.com/zakarumych/allocator-api2 |
| anstream | 1.0.0 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-cli/anstyle |
| anstyle | 1.0.14 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-cli/anstyle |
| anstyle-parse | 1.0.0 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-cli/anstyle |
| anstyle-query | 1.1.5 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-cli/anstyle |
| anyhow | 1.0.104 | `MIT OR Apache-2.0` | runtime | https://github.com/dtolnay/anyhow |
| arrayvec | 0.7.8 | `MIT OR Apache-2.0` | runtime | https://github.com/bluss/arrayvec |
| askama | 0.16.1 | `MIT OR Apache-2.0` | runtime | https://github.com/askama-rs/askama |
| askama_derive | 0.16.1 | `MIT OR Apache-2.0` | build | https://github.com/askama-rs/askama |
| askama_macros | 0.16.1 | `MIT OR Apache-2.0` | build | https://github.com/askama-rs/askama |
| askama_parser | 0.16.1 | `MIT OR Apache-2.0` | build | https://github.com/askama-rs/askama |
| autocfg | 1.5.1 | `Apache-2.0 OR MIT` | build | https://github.com/cuviper/autocfg |
| base64 | 0.22.1 | `MIT OR Apache-2.0` | runtime | https://github.com/marshallpierce/rust-base64 |
| basic-toml | 0.1.10 | `MIT OR Apache-2.0` | build | https://github.com/dtolnay/basic-toml |
| bincode | 2.0.1 | `MIT` | runtime | https://github.com/bincode-org/bincode |
| bincode_derive | 2.0.1 | `MIT` | build | https://github.com/bincode-org/bincode |
| bitflags | 2.13.2 | `MIT OR Apache-2.0` | runtime | https://github.com/bitflags/bitflags |
| block-buffer | 0.10.4 | `MIT OR Apache-2.0` | runtime | https://github.com/RustCrypto/utils |
| bytes | 1.12.1 | `MIT` | runtime | https://github.com/tokio-rs/bytes |
| camino | 1.2.6 | `MIT OR Apache-2.0` | runtime | https://github.com/camino-rs/camino |
| cargo-platform | 0.3.3 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-lang/cargo |
| cargo_metadata | 0.23.1 | `MIT` | runtime | https://github.com/oli-obk/cargo_metadata |
| castaway | 0.2.4 | `MIT` | runtime | https://github.com/sagebind/castaway |
| cc | 1.11.2 | `MIT OR Apache-2.0` | build | https://github.com/rust-lang/cc-rs |
| cfg-if | 1.0.5 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-lang/cfg-if |
| clap | 4.6.7 | `MIT OR Apache-2.0` | runtime | https://github.com/clap-rs/clap |
| clap_builder | 4.6.7 | `MIT OR Apache-2.0` | runtime | https://github.com/clap-rs/clap |
| clap_derive | 4.6.7 | `MIT OR Apache-2.0` | build | https://github.com/clap-rs/clap |
| clap_lex | 1.1.1 | `MIT OR Apache-2.0` | runtime | https://github.com/clap-rs/clap |
| codespace | 0.1.0 | `Apache-2.0` | build | https://github.com/oxidecomputer/codespace |
| colorchoice | 1.0.5 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-cli/anstyle |
| compact_str | 0.9.1 | `MIT` | runtime | https://github.com/ParkMyCar/compact_str |
| convert_case | 0.10.0 | `MIT` | build | https://github.com/rutrum/convert-case |
| core-foundation-sys | 0.8.7 | `MIT OR Apache-2.0` | runtime | https://github.com/servo/core-foundation-rs |
| cpufeatures | 0.2.17 | `MIT OR Apache-2.0` | runtime | https://github.com/RustCrypto/utils |
| crossterm | 0.29.0 | `MIT` | runtime | https://github.com/crossterm-rs/crossterm |
| crypto-common | 0.1.7 | `MIT OR Apache-2.0` | runtime | https://github.com/RustCrypto/traits |
| darling | 0.24.1 | `MIT` | build | https://github.com/TedDriggs/darling |
| darling_core | 0.24.1 | `MIT` | build | https://github.com/TedDriggs/darling |
| darling_macro | 0.24.1 | `MIT` | build | https://github.com/TedDriggs/darling |
| data-encoding | 2.11.1 | `MIT` | runtime | https://github.com/ia0/data-encoding |
| deranged | 0.5.9 | `MIT OR Apache-2.0` | runtime | https://github.com/jhpratt/deranged |
| derive_more | 2.1.1 | `MIT` | runtime | https://github.com/JelteF/derive_more |
| derive_more-impl | 2.1.1 | `MIT` | build | https://github.com/JelteF/derive_more |
| digest | 0.10.7 | `MIT OR Apache-2.0` | runtime | https://github.com/RustCrypto/traits |
| document-features | 0.2.12 | `MIT OR Apache-2.0` | build | https://github.com/slint-ui/document-features |
| dyn-clone | 1.0.20 | `MIT OR Apache-2.0` | runtime | https://github.com/dtolnay/dyn-clone |
| either | 1.19.0 | `MIT OR Apache-2.0` | runtime | https://github.com/rayon-rs/either |
| equivalent | 1.0.3 | `Apache-2.0 OR MIT` | runtime | https://github.com/indexmap-rs/equivalent |
| errno | 0.3.15 | `MIT OR Apache-2.0` | runtime | https://github.com/lambda-fairy/rust-errno |
| fallible-iterator | 0.3.0 | `MIT/Apache-2.0` | runtime | https://github.com/sfackler/rust-fallible-iterator |
| fallible-streaming-iterator | 0.1.9 | `MIT/Apache-2.0` | runtime | https://github.com/sfackler/fallible-streaming-iterator |
| fastrand | 2.5.0 | `Apache-2.0 OR MIT` | runtime | https://github.com/smol-rs/fastrand |
| find-msvc-tools | 0.1.15 | `MIT OR Apache-2.0` | build | https://github.com/rust-lang/cc-rs |
| foldhash | 0.1.5 | `Zlib` | runtime | https://github.com/orlp/foldhash |
| foldhash | 0.2.0 | `Zlib` | runtime | https://github.com/orlp/foldhash |
| fs-err | 3.3.2 | `MIT OR Apache-2.0` | runtime | https://github.com/andrewhickman/fs-err |
| futures-core | 0.3.34 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-lang/futures-rs |
| futures-sink | 0.3.34 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-lang/futures-rs |
| futures-task | 0.3.34 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-lang/futures-rs |
| futures-util | 0.3.34 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-lang/futures-rs |
| generic-array | 0.14.7 | `MIT` | runtime | https://github.com/fizyk20/generic-array |
| getrandom | 0.2.17 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-random/getrandom |
| getrandom | 0.3.4 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-random/getrandom |
| getrandom | 0.4.3 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-random/getrandom |
| glob | 0.3.4 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-lang/glob |
| goblin | 0.8.2 | `MIT` | runtime | https://github.com/m4b/goblin |
| hashbrown | 0.15.5 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-lang/hashbrown |
| hashbrown | 0.17.1 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-lang/hashbrown |
| hashlink | 0.10.0 | `MIT OR Apache-2.0` | runtime | https://github.com/kyren/hashlink |
| heck | 0.5.0 | `MIT OR Apache-2.0` | runtime | https://github.com/withoutboats/heck |
| hmac | 0.12.1 | `MIT OR Apache-2.0` | runtime | https://github.com/RustCrypto/MACs |
| http | 1.5.0 | `MIT OR Apache-2.0` | runtime | https://github.com/hyperium/http |
| httparse | 1.10.1 | `MIT OR Apache-2.0` | runtime | https://github.com/seanmonstar/httparse |
| ident_case | 1.0.1 | `MIT/Apache-2.0` | build | https://github.com/TedDriggs/ident_case |
| indexmap | 2.14.2 | `Apache-2.0 OR MIT` | runtime | https://github.com/indexmap-rs/indexmap |
| indoc | 2.0.8 | `MIT OR Apache-2.0` | build | https://github.com/dtolnay/indoc |
| instability | 0.3.14 | `MIT` | build | https://github.com/ratatui/instability |
| is_terminal_polyfill | 1.70.2 | `MIT OR Apache-2.0` | runtime | https://github.com/polyfill-rs/is_terminal_polyfill |
| itertools | 0.14.0 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-itertools/itertools |
| itoa | 1.0.19 | `MIT OR Apache-2.0` | runtime | https://github.com/dtolnay/itoa |
| kasuari | 0.4.13 | `MIT OR Apache-2.0` | runtime | https://github.com/ratatui/kasuari |
| lazy_static | 1.5.1 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-lang-nursery/lazy-static.rs |
| libc | 0.2.191 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-lang/libc |
| libsqlite3-sys | 0.35.0 | `MIT` | runtime | https://github.com/rusqlite/rusqlite |
| line-clipping | 0.3.8 | `MIT OR Apache-2.0` | runtime | https://github.com/ratatui/line-clipping |
| linux-raw-sys | 0.12.1 | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | runtime | https://github.com/sunfishcode/linux-raw-sys |
| litrs | 1.0.1 | `MIT OR Apache-2.0` | build | https://github.com/LukasKalbertodt/litrs |
| lock_api | 0.4.14 | `MIT OR Apache-2.0` | runtime | https://github.com/Amanieu/parking_lot |
| log | 0.4.35 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-lang/log |
| lru | 0.18.5 | `MIT` | runtime | https://github.com/jeromefroe/lru-rs |
| memchr | 2.8.3 | `Unlicense OR MIT` | runtime | https://github.com/BurntSushi/memchr |
| minimal-lexical | 0.2.1 | `MIT/Apache-2.0` | runtime | https://github.com/Alexhuszagh/minimal-lexical |
| miniz_oxide | 0.8.9 | `MIT OR Zlib OR Apache-2.0` | runtime | https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide |
| mio | 1.2.5 | `MIT` | runtime | https://github.com/tokio-rs/mio |
| nom | 7.1.3 | `MIT` | runtime | https://github.com/Geal/nom |
| num-conv | 0.2.2 | `MIT OR Apache-2.0` | runtime | https://github.com/jhpratt/num-conv |
| once_cell | 1.21.4 | `MIT OR Apache-2.0` | runtime | https://github.com/matklad/once_cell |
| parking_lot | 0.12.5 | `MIT OR Apache-2.0` | runtime | https://github.com/Amanieu/parking_lot |
| parking_lot_core | 0.9.12 | `MIT OR Apache-2.0` | runtime | https://github.com/Amanieu/parking_lot |
| pem | 3.0.6 | `MIT` | runtime | https://github.com/jcreekmore/pem-rs |
| percent-encoding | 2.3.2 | `MIT OR Apache-2.0` | runtime | https://github.com/servo/rust-url |
| pin-project-lite | 0.2.17 | `Apache-2.0 OR MIT` | runtime | https://github.com/taiki-e/pin-project-lite |
| pkg-config | 0.3.34 | `MIT OR Apache-2.0` | build | https://github.com/rust-lang/pkg-config-rs |
| plain | 0.2.3 | `MIT/Apache-2.0` | runtime | https://github.com/randomites/plain |
| powerfmt | 0.2.1 | `MIT OR Apache-2.0` | runtime | https://github.com/jhpratt/powerfmt |
| ppv-lite86 | 0.2.21 | `MIT OR Apache-2.0` | runtime | https://github.com/cryptocorrosion/cryptocorrosion |
| prettyplease | 0.2.37 | `MIT OR Apache-2.0` | build | https://github.com/dtolnay/prettyplease |
| proc-macro2 | 1.0.107 | `MIT OR Apache-2.0` | build | https://github.com/dtolnay/proc-macro2 |
| quote | 1.0.47 | `MIT OR Apache-2.0` | build | https://github.com/dtolnay/quote |
| rand | 0.9.5 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-random/rand |
| rand_chacha | 0.9.0 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-random/rand |
| rand_core | 0.9.5 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-random/rand |
| ratatui | 0.30.2 | `MIT` | runtime | https://github.com/ratatui/ratatui |
| ratatui-core | 0.1.2 | `MIT` | runtime | https://github.com/ratatui/ratatui |
| ratatui-widgets | 0.3.2 | `MIT` | runtime | https://github.com/ratatui/ratatui |
| rcgen | 0.13.2 | `MIT OR Apache-2.0` | runtime | https://github.com/rustls/rcgen |
| ref-cast | 1.0.27 | `MIT OR Apache-2.0` | runtime | https://github.com/dtolnay/ref-cast |
| ref-cast-impl | 1.0.27 | `MIT OR Apache-2.0` | build | https://github.com/dtolnay/ref-cast |
| regress | 0.12.0 | `MIT OR Apache-2.0` | build | https://github.com/ridiculousfish/regress |
| ring | 0.17.14 | `Apache-2.0 AND ISC` | runtime | https://github.com/briansmith/ring |
| rusqlite | 0.37.0 | `MIT` | runtime | https://github.com/rusqlite/rusqlite |
| rustc-hash | 2.1.3 | `Apache-2.0 OR MIT` | build | https://github.com/rust-lang/rustc-hash |
| rustc_version | 0.4.1 | `MIT OR Apache-2.0` | build | https://github.com/djc/rustc-version-rs |
| rustix | 1.1.6 | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | runtime | https://github.com/bytecodealliance/rustix |
| rustls | 0.23.46 | `Apache-2.0 OR ISC OR MIT` | runtime | https://github.com/rustls/rustls |
| rustls-pki-types | 1.16.0 | `MIT OR Apache-2.0` | runtime | https://github.com/rustls/pki-types |
| rustls-webpki | 0.103.17 | `ISC` | runtime | https://github.com/rustls/webpki |
| rustversion | 1.0.23 | `MIT OR Apache-2.0` | build | https://github.com/dtolnay/rustversion |
| ryu | 1.0.23 | `Apache-2.0 OR BSL-1.0` | runtime | https://github.com/dtolnay/ryu |
| schemars | 0.8.22 | `MIT` | build | https://github.com/GREsau/schemars |
| schemars | 1.2.3 | `MIT` | runtime | https://github.com/GREsau/schemars |
| schemars_derive | 0.8.22 | `MIT` | build | https://github.com/GREsau/schemars |
| schemars_derive | 1.2.3 | `MIT` | build | https://github.com/GREsau/schemars |
| scopeguard | 1.2.0 | `MIT OR Apache-2.0` | runtime | https://github.com/bluss/scopeguard |
| scroll | 0.12.0 | `MIT` | runtime | https://github.com/m4b/scroll |
| scroll_derive | 0.12.1 | `MIT` | build | https://github.com/m4b/scroll |
| semver | 1.0.28 | `MIT OR Apache-2.0` | runtime | https://github.com/dtolnay/semver |
| serde | 1.0.229 | `MIT OR Apache-2.0` | runtime | https://github.com/serde-rs/serde |
| serde_core | 1.0.229 | `MIT OR Apache-2.0` | runtime | https://github.com/serde-rs/serde |
| serde_derive | 1.0.229 | `MIT OR Apache-2.0` | build | https://github.com/serde-rs/serde |
| serde_derive_internals | 0.29.1 | `MIT OR Apache-2.0` | build | https://github.com/serde-rs/serde |
| serde_derive_internals | 0.30.0 | `MIT OR Apache-2.0` | build | https://github.com/serde-rs/serde |
| serde_json | 1.0.154 | `MIT OR Apache-2.0` | runtime | https://github.com/serde-rs/json |
| serde_spanned | 1.1.3 | `MIT OR Apache-2.0` | runtime | https://github.com/toml-rs/toml |
| sha1 | 0.10.7 | `MIT OR Apache-2.0` | runtime | https://github.com/RustCrypto/hashes |
| sha2 | 0.10.9 | `MIT OR Apache-2.0` | runtime | https://github.com/RustCrypto/hashes |
| sharded-slab | 0.1.7 | `MIT` | runtime | https://github.com/hawkw/sharded-slab |
| shlex | 2.0.1 | `MIT OR Apache-2.0` | build | https://github.com/comex/rust-shlex |
| signal-hook | 0.3.18 | `Apache-2.0/MIT` | runtime | https://github.com/vorner/signal-hook |
| signal-hook-mio | 0.2.5 | `MIT OR Apache-2.0` | runtime | https://github.com/vorner/signal-hook |
| signal-hook-registry | 1.4.8 | `MIT OR Apache-2.0` | runtime | https://github.com/vorner/signal-hook |
| siphasher | 1.0.4 | `MIT OR Apache-2.0` | runtime | https://github.com/jedisct1/rust-siphash |
| slab | 0.4.12 | `MIT` | runtime | https://github.com/tokio-rs/slab |
| smallvec | 1.16.5 | `MIT OR Apache-2.0` | runtime | https://github.com/servo/rust-smallvec |
| smawk | 0.3.3 | `MIT` | runtime | https://github.com/mgeisler/smawk |
| socket2 | 0.6.5 | `MIT OR Apache-2.0` | runtime | https://github.com/rust-lang/socket2 |
| static_assertions | 1.1.0 | `MIT OR Apache-2.0` | runtime | https://github.com/nvzqz/static-assertions-rs |
| strsim | 0.11.1 | `MIT` | runtime | https://github.com/rapidfuzz/strsim-rs |
| strum | 0.28.0 | `MIT` | runtime | https://github.com/Peternator7/strum |
| strum_macros | 0.28.0 | `MIT` | build | https://github.com/Peternator7/strum |
| subtle | 2.6.1 | `BSD-3-Clause` | runtime | https://github.com/dalek-cryptography/subtle |
| syn | 2.0.119 | `MIT OR Apache-2.0` | build | https://github.com/dtolnay/syn |
| syn | 3.0.10 | `MIT OR Apache-2.0` | build | https://github.com/dtolnay/syn |
| sysinfo | 0.33.1 | `MIT` | runtime | https://github.com/GuillaumeGomez/sysinfo |
| tempfile | 3.27.0 | `MIT OR Apache-2.0` | runtime | https://github.com/Stebalien/tempfile |
| textwrap | 0.16.4 | `MIT` | runtime | https://github.com/mgeisler/textwrap |
| thiserror | 2.0.21 | `MIT OR Apache-2.0` | runtime | https://github.com/dtolnay/thiserror |
| thiserror-impl | 2.0.21 | `MIT OR Apache-2.0` | build | https://github.com/dtolnay/thiserror |
| thread_local | 1.1.10 | `MIT OR Apache-2.0` | runtime | https://github.com/Amanieu/thread_local-rs |
| time | 0.3.55 | `MIT OR Apache-2.0` | runtime | https://github.com/time-rs/time |
| time-core | 0.1.9 | `MIT OR Apache-2.0` | runtime | https://github.com/time-rs/time |
| tokio | 1.54.1 | `MIT` | runtime | https://github.com/tokio-rs/tokio |
| tokio-macros | 2.7.2 | `MIT` | build | https://github.com/tokio-rs/tokio |
| tokio-rustls | 0.26.6 | `MIT OR Apache-2.0` | runtime | https://github.com/rustls/tokio-rustls |
| tokio-tungstenite | 0.26.2 | `MIT` | runtime | https://github.com/snapview/tokio-tungstenite |
| toml | 1.2.1+spec-1.1.0 | `MIT OR Apache-2.0` | runtime | https://github.com/toml-rs/toml |
| toml_datetime | 1.1.3+spec-1.1.0 | `MIT OR Apache-2.0` | runtime | https://github.com/toml-rs/toml |
| toml_parser | 1.1.5+spec-1.1.0 | `MIT OR Apache-2.0` | runtime | https://github.com/toml-rs/toml |
| toml_writer | 1.2.0+spec-1.1.0 | `MIT OR Apache-2.0` | runtime | https://github.com/toml-rs/toml |
| tracing | 0.1.44 | `MIT` | runtime | https://github.com/tokio-rs/tracing |
| tracing-attributes | 0.1.31 | `MIT` | build | https://github.com/tokio-rs/tracing |
| tracing-core | 0.1.36 | `MIT` | runtime | https://github.com/tokio-rs/tracing |
| tracing-subscriber | 0.3.23 | `MIT` | runtime | https://github.com/tokio-rs/tracing |
| tungstenite | 0.26.2 | `MIT OR Apache-2.0` | runtime | https://github.com/snapview/tungstenite-rs |
| typenum | 1.20.1 | `MIT OR Apache-2.0` | runtime | https://github.com/paholg/typenum |
| typespace | 0.1.2 | `Apache-2.0` | build | https://github.com/oxidecomputer/typespace |
| typify | 0.10.1 | `Apache-2.0` | build | https://github.com/oxidecomputer/typify |
| typify-impl | 0.10.1 | `Apache-2.0` | build | https://github.com/oxidecomputer/typify |
| unicode-ident | 1.0.27 | `(MIT OR Apache-2.0) AND Unicode-3.0` | build | https://github.com/dtolnay/unicode-ident |
| unicode-segmentation | 1.13.3 | `MIT OR Apache-2.0` | runtime | https://github.com/unicode-rs/unicode-segmentation |
| unicode-truncate | 2.0.1 | `MIT OR Apache-2.0` | runtime | https://github.com/Aetf/unicode-truncate |
| unicode-width | 0.1.14 | `MIT OR Apache-2.0` | runtime | https://github.com/unicode-rs/unicode-width |
| unicode-width | 0.2.3 | `MIT OR Apache-2.0` | runtime | https://github.com/unicode-rs/unicode-width |
| uniffi | 0.32.2 | `MPL-2.0` | runtime | https://github.com/mozilla/uniffi-rs |
| uniffi_bindgen | 0.32.2 | `MPL-2.0` | runtime | https://github.com/mozilla/uniffi-rs |
| uniffi_core | 0.32.2 | `MPL-2.0` | runtime | https://github.com/mozilla/uniffi-rs |
| uniffi_internal_macros | 0.32.2 | `MPL-2.0` | build | https://github.com/mozilla/uniffi-rs |
| uniffi_macros | 0.32.2 | `MPL-2.0` | build | https://github.com/mozilla/uniffi-rs |
| uniffi_meta | 0.32.2 | `MPL-2.0` | runtime | https://github.com/mozilla/uniffi-rs |
| uniffi_pipeline | 0.32.2 | `MPL-2.0` | runtime | https://github.com/mozilla/uniffi-rs |
| uniffi_udl | 0.32.2 | `MPL-2.0` | runtime | https://github.com/mozilla/uniffi-rs |
| untrusted | 0.9.0 | `ISC` | runtime | https://github.com/briansmith/untrusted |
| unty | 0.0.4 | `MIT OR Apache-2.0` | runtime | https://github.com/bincode-org/unty |
| utf-8 | 0.7.6 | `MIT OR Apache-2.0` | runtime | https://github.com/SimonSapin/rust-utf8 |
| utf8parse | 0.2.2 | `Apache-2.0 OR MIT` | runtime | https://github.com/alacritty/vte |
| vcpkg | 0.2.15 | `MIT/Apache-2.0` | build | https://github.com/mcgoo/vcpkg-rs |
| version-ranges | 0.1.3 | `MPL-2.0` | build | https://github.com/pubgrub-rs/pubgrub |
| version_check | 0.9.5 | `MIT/Apache-2.0` | build | https://github.com/SergioBenitez/version_check |
| virtue | 0.0.18 | `MIT` | build | https://github.com/bincode-org/virtue |
| vt100 | 0.15.2 | `MIT` | runtime | https://github.com/doy/vt100-rust |
| vte | 0.11.1 | `Apache-2.0 OR MIT` | runtime | https://github.com/alacritty/vte |
| vte_generate_state_changes | 0.1.2 | `Apache-2.0 OR MIT` | build | https://github.com/alacritty/vte |
| webpki-roots | 0.26.11 | `CDLA-Permissive-2.0` | runtime | https://github.com/rustls/webpki-roots |
| webpki-roots | 1.0.12 | `CDLA-Permissive-2.0` | runtime | https://github.com/rustls/webpki-roots |
| weedle2 | 5.0.0 | `MIT` | runtime | https://github.com/mozilla/uniffi-rs |
| winnow | 1.0.5 | `MIT` | runtime | https://github.com/winnow-rs/winnow |
| yasna | 0.5.2 | `MIT OR Apache-2.0` | runtime | https://github.com/qnighy/yasna.rs |
| zerocopy | 0.8.66 | `BSD-2-Clause OR Apache-2.0 OR MIT` | runtime | https://github.com/google/zerocopy |
| zeroize | 1.9.1 | `Apache-2.0 OR MIT` | runtime | https://github.com/RustCrypto/utils |
| zmij | 1.0.23 | `MIT` | runtime | https://github.com/dtolnay/zmij |

### 1.4 Crates in `Cargo.lock` that are not compiled for the shipped targets

These are dependencies for Windows, WebAssembly, UEFI and other platforms. They are in the lockfile but are not built for the targets above.

| Crate | Version | License (as declared) | Repository |
|---|---|---|---|
| anstyle-wincon | 3.0.11 | `MIT OR Apache-2.0` | https://github.com/rust-cli/anstyle |
| crossterm_winapi | 0.9.1 | `MIT` | https://github.com/crossterm-rs/crossterm-winapi |
| once_cell_polyfill | 1.70.2 | `MIT OR Apache-2.0` | https://github.com/polyfill-rs/once_cell_polyfill |
| r-efi | 5.3.0 | `MIT OR Apache-2.0 OR LGPL-2.1-or-later` | https://github.com/r-efi/r-efi |
| r-efi | 6.0.0 | `MIT OR Apache-2.0 OR LGPL-2.1-or-later` | https://github.com/r-efi/r-efi |
| redox_syscall | 0.5.18 | `MIT` | https://gitlab.redox-os.org/redox-os/syscall |
| wasi | 0.11.1+wasi-snapshot-preview1 | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | https://github.com/bytecodealliance/wasi |
| wasip2 | 1.0.4+wasi-0.2.12 | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | https://github.com/bytecodealliance/wasi-rs |
| winapi | 0.3.9 | `MIT/Apache-2.0` | https://github.com/retep998/winapi-rs |
| winapi-i686-pc-windows-gnu | 0.4.0 | `MIT/Apache-2.0` | https://github.com/retep998/winapi-rs |
| winapi-x86_64-pc-windows-gnu | 0.4.0 | `MIT/Apache-2.0` | https://github.com/retep998/winapi-rs |
| windows-link | 0.2.1 | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| windows-sys | 0.52.0 | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| windows-sys | 0.61.2 | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| windows-targets | 0.52.6 | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| windows_aarch64_gnullvm | 0.52.6 | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| windows_aarch64_msvc | 0.52.6 | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| windows_i686_gnu | 0.52.6 | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| windows_i686_gnullvm | 0.52.6 | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| windows_i686_msvc | 0.52.6 | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| windows_x86_64_gnu | 0.52.6 | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| windows_x86_64_gnullvm | 0.52.6 | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| windows_x86_64_msvc | 0.52.6 | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| wit-bindgen | 0.57.1 | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | https://github.com/bytecodealliance/wit-bindgen |
| zerocopy-derive | 0.8.66 | `BSD-2-Clause OR Apache-2.0 OR MIT` | https://github.com/google/zerocopy |

## 2. Herdr upstream

Three Herdr projects are git submodules under `third_party/upstream/`. All three are licensed under Apache-2.0; each keeps its `LICENSE` file in its directory, and `third_party/herdr/LICENSE` is a copy of Herdr's.

| Project | Repository | Pinned commit | License | License file |
|---|---|---|---|---|
| Herdr (0.9.5) | https://github.com/herdrdev/herdr | `2ecf19a92fc3a7fff75b6ce3655ef04f4625ec01` | Apache-2.0 | `third_party/upstream/herdr/LICENSE` |
| herdr-core | https://github.com/herdrdev/herdr-core | `dfde1504b29ee046dee61d5ac9635724dcad2c84` | Apache-2.0 | `third_party/upstream/herdr-core/LICENSE` |
| herdr-app (0.1.16) | https://github.com/herdrdev/herdr-app | `00a48dba1d7956feabac22448c7390504e05585d` | Apache-2.0 | `third_party/upstream/herdr-app/LICENSE` |

How Yahui uses them:

- `core/herdr-wire` compiles Herdr's source files unchanged through `#[path]`: `src/protocol/`, `src/api/`, `src/input/`, `src/raw_input.rs`, `src/terminal_theme.rs`, `src/popup_size.rs`, `src/render_prof.rs` and `src/build_info.rs`. Small shims in `core/herdr-wire/src/shim/` replace upstream modules that the included files import. This code is linked into `yahui-gateway`.
- `core/hc-client` compiles herdr-core's `crates/herdr-core/src/wire.rs` and `crates/herdr-core/src/rpc.rs` through `#[path]`, and its build script generates Rust types from herdr-core's OpenRPC description `schema/hc.openrpc.json`. This code is linked into `yahui-gateway`.
- `core/herdr-app-doc` is Yahui's own implementation of herdr-app's layout document format. Its tests and the tests of `core/hc-backend` compile herdr-app's `src/layout.rs`, `src/mirror.rs` and `src/model.rs` to check compatibility; these files are not in any shipped artifact.
- `core/hc-backend` contains functions derived from herdr-app's `src/layout.rs`, `src/model.rs` and `src/window.rs`, modified for Yahui: removing, splitting and swapping layout nodes (`src/tree.rs`), generated ids, placing a labelled terminal, moving a pane into a tab and ending a pane's terminals (`src/edit.rs`), and naming a workspace after its folder (`src/arrange.rs`). Each of these files says so in its header. This code is linked into `yahui-gateway`.
- No other code from the submodules is compiled. In particular, the code that the submodules vendor themselves (for example `vendor/` in Herdr) is not used by Yahui's build.

## 3. Ghostty and GhosttyKit

The terminal view uses Ghostty, built as `GhosttyKit.xcframework` (a static library) and linked into the Mac app and the iPhone/iPad app.

| Component | Version | License | License file |
|---|---|---|---|
| Ghostty, https://github.com/ghostty-org/ghostty | commit `7a8ff4d992edd2aad7537e5bef73ec911aa126bf` (`third_party/ghostty.pin`) | MIT, Copyright (c) 2024 Mitchell Hashimoto, Ghostty contributors | `LICENSE` in the Ghostty repository |

- `apple/scripts/build-ghosttykit.sh` fetches the pinned commit, applies Yahui's patches in `apple/ghostty/patches/` and builds with Zig 0.17.1 (`-Doptimize=ReleaseFast -Demit-xcframework=true -Demit-macos-app=false -Di18n=false -Dsentry=false`, target `native-ios` or `native`). `-Dsentry=false` turns off Ghostty's Sentry crash reporting, which is on by default for macOS and iOS. Other build options keep Ghostty's defaults, such as the Core Text font backend on Apple platforms.
- The patches modify Ghostty's MIT-licensed files: `src/apprt/none.zig`, `src/global.zig`, `src/termio.zig`, `src/termio/Manual.zig` (new), `src/termio/Termio.zig`, `src/termio/backend.zig`, `src/termio/stream_handler.zig`, `src/Surface.zig`, `include/ghostty.h`, `src/apprt/embedded.zig`, `pkg/macos/build.zig` and files in `src/build/`.
- `apple/Packages/YahuiApp/Sources/TerminalKit` is Yahui's code; it follows the embedding steps of Ghostty's macOS app (`macos/Sources/`, MIT) as described in `apple/ghostty/EMBEDDING.md`.

### 3.1 Libraries and data compiled into GhosttyKit for macOS and iOS

The list follows Ghostty's build description (`src/build/SharedDeps.zig`) for Apple targets with the options above, as of a Ghostty revision close to the pinned commit; check it again against the pinned commit, and take the exact versions from that commit's `build.zig.zon` and `pkg/*/build.zig.zon`. In the last column, "license text checked" means the license text of a copy of that project was read; "upstream documentation" means the license is taken from the project's published information and was not checked against a copy of its source.

| Component | Upstream | License | Use in GhosttyKit | License source |
|---|---|---|---|---|
| Ghostty `pkg/` packages (`macos`, `apple-sdk`, `opengl` and the build wrappers of the libraries below) | Ghostty repository | MIT | build glue and Apple bindings | license text checked |
| stb_image, stb_image_resize (`src/stb/`) | https://github.com/nothings/stb | MIT OR Unlicense | image decoding | license text checked |
| FreeType | https://gitlab.freedesktop.org/freetype/freetype | FTL OR GPL-2.0-or-later (used under the FreeType License) | always linked (Dear ImGui uses it) | upstream documentation |
| libpng | https://github.com/pnggroup/libpng | libpng-2.0 | linked with FreeType | upstream documentation |
| zlib | https://github.com/madler/zlib | Zlib | linked with libpng | license text checked |
| Oniguruma | https://github.com/kkos/oniguruma | BSD-2-Clause | regular expressions (link detection) | upstream documentation |
| glslang | https://github.com/KhronosGroup/glslang | BSD-3-Clause AND BSD-2-Clause AND MIT AND Apache-2.0, with GPL-3.0-or-later WITH Bison-exception-2.2 for its Bison-generated parser | shader compilation | upstream documentation |
| SPIRV-Cross | https://github.com/KhronosGroup/SPIRV-Cross | Apache-2.0 (some files MIT) | shader translation to Metal | upstream documentation |
| simdutf | https://github.com/simdutf/simdutf | Apache-2.0 OR MIT | SIMD UTF-8 handling | license text checked |
| Highway | https://github.com/google/highway | Apache-2.0 OR BSD-3-Clause | SIMD | license text checked |
| Dear ImGui and Dear Bindings | https://github.com/ocornut/imgui, https://github.com/dearimgui/dear_bindings | MIT | terminal inspector | upstream documentation |
| Wuffs | https://github.com/google/wuffs | Apache-2.0 OR MIT | image decoding (Kitty graphics) | license text checked |
| uucode | https://github.com/jacobsandlund/uucode | MIT; Unicode data under Unicode-3.0; UTF-8 decoder by Bjoern Hoehrmann under MIT | Unicode properties | license text checked |
| libxev | https://github.com/mitchellh/libxev | MIT | event loop | upstream documentation |
| z2d | https://github.com/vancluever/z2d | MPL-2.0 | 2D drawing of box and sprite glyphs | upstream documentation |
| zig-objc | https://github.com/mitchellh/zig-objc | MIT | Objective-C runtime bindings | upstream documentation |
| libvaxis | https://github.com/rockorager/libvaxis | MIT | Zig module imported by Ghostty | upstream documentation |
| zf | https://github.com/natecraddock/zf | MIT | fuzzy matching | upstream documentation |
| GNU gettext `libintl` | https://www.gnu.org/software/gettext/ | LGPL-2.1-or-later | Ghostty's build puts it into the GhosttyKit static library on Apple platforms (their libc has no libintl). Yahui builds with `-Di18n=false`, nothing references it, and it is not linked into the app: the linker drops unreferenced archive members, and Yahui never links GhosttyKit with `-all_load` or `-force_load` | upstream documentation |
| JetBrains Mono | https://github.com/JetBrains/JetBrainsMono | OFL-1.1 | embedded default font | license text checked |
| Symbols Nerd Font | https://github.com/ryanoasis/nerd-fonts | MIT (the glyphs come from icon sets with their own licenses) | embedded symbol fallback font | license text checked |

FreeType credit, as its license asks: Portions of this software are copyright © The FreeType Project (https://freetype.org). All rights reserved.

### 3.2 Ghostty dependencies that are not in the macOS/iOS GhosttyKit

Ghostty also declares these dependencies; with the build options above they are not compiled for Apple targets: Sentry Native with Breakpad and mpack (`-Dsentry=false`), HarfBuzz (used only by the FreeType and HarfBuzz font backends), fontconfig, libxml2, GTK and libadwaita bindings (zig-gobject), gtk4-layer-shell, Wayland, wayland-protocols, plasma-wayland-protocols, zig-wayland, glad (executables only), zig-js (WebAssembly only), the Android NDK wrapper, AFL++ (fuzzing), and the iTerm2 color schemes (only with `-Demit-themes`).

### 3.3 Build tools

Used to build GhosttyKit and not part of it as source: Zig 0.17.1 (MIT), translate-c (MIT) and Aro (MIT). Zig also provides the compiler runtime (`compiler_rt`, MIT) and, because Ghostty links C++ code, LLVM's libc++ and libc++abi (Apache-2.0 WITH LLVM-exception); parts of these may be included in the static library.

## 4. Go modules in the Tailscale node

The iPhone/iPad app carries the device's own Tailscale node (`core/yahui-tailnet/go`, Yahui code over Tailscale's `tsnet` package; docs/02-gateway/02.09-device-tailnet.md). `apple/scripts/build-tailnet.sh` builds it with Go 1.27.5 and the build tags in `core/yahui-tailnet/go/build-tags.txt` as the static library `libyahui_tailnet.a`, which is bundled into the iOS slices of `YahuiFFI.xcframework`. The Mac app does not carry it.

The list is generated from that build with `go list -deps` (`GOOS=ios GOARCH=arm64 CGO_ENABLED=1` and those tags); each license was read from the license file in the module's download. The iOS Simulator slice has the same modules.

| Module | Version | License | Notes |
|---|---|---|---|
| Go standard library and runtime, https://go.dev | 1.27.5 | BSD-3-Clause | includes the C code of `runtime/cgo` and the `golang.org/x` packages that the standard library vendors |
| tailscale.com, https://github.com/tailscale/tailscale | v1.106.5 | BSD-3-Clause | `tsnet` and what it uses: control client, DERP client, magicsock, netstack, LocalAPI |
| github.com/tailscale/wireguard-go | v0.0.0-20261204003109-5d2f71d36889 | MIT | WireGuard |
| gvisor.dev/gvisor | v0.0.0-20261117040555-0303b2605d5e | Apache-2.0; the files of `pkg/sync` that come from Go are BSD-3-Clause | the user-space TCP/IP stack |
| golang.org/x/crypto | v0.59.0 | BSD-3-Clause | |
| golang.org/x/exp | v0.0.0-20260908205506-85c1c2202aba | BSD-3-Clause | |
| golang.org/x/net | v0.62.0 | BSD-3-Clause | |
| golang.org/x/sys | v0.50.0 | BSD-3-Clause | |
| golang.org/x/term | v0.48.0 | BSD-3-Clause | |
| golang.org/x/text | v0.44.0 | BSD-3-Clause | |
| golang.org/x/time | v0.16.0 | BSD-3-Clause | |
| filippo.io/edwards25519 | v1.2.0 | BSD-3-Clause | |
| github.com/hdevalence/ed25519consensus | v0.2.0 | BSD-3-Clause | |
| github.com/go-json-experiment/json | v0.0.0-20260820222146-c27c302e5fc3 | BSD-3-Clause | |
| github.com/klauspost/compress | v1.20.2 | BSD-3-Clause; `zstd/internal/xxhash` is MIT | only `zstd` and the packages it uses |
| go4.org/netipx | v0.0.0-20260823151212-3075585bcbeb | BSD-3-Clause | |
| go4.org/mem | v0.0.0-20240501181205-ae6ca9944745 | Apache-2.0 | |
| github.com/google/btree | v1.1.3 | Apache-2.0 | |
| github.com/golang/groupcache | v0.0.0-20241129210726-2c02b8208cf8 | Apache-2.0 | only `lru` |
| github.com/fxamacker/cbor/v2 | v2.9.3 | MIT | |
| github.com/x448/float16 | v0.8.4 | MIT | |
| github.com/gaissmai/bart | v0.29.0 | MIT | |

- The test network `core/yahui-tailnet/go/cmd/yahui-testnet` and the package's tests are not shipped. Besides the modules above they use tailscale.com's test control server, DERP server and STUN code and these modules: github.com/axiomhq/hyperloglog v0.2.6 (MIT), github.com/coder/websocket v1.8.15 (ISC), github.com/dgryski/go-metro v0.0.0-20250106013310-edb8663e5e33 (MIT), github.com/go4org/hashtriemap v0.0.0-20260925222741-44e5305f85d9 (BSD-3-Clause), github.com/kamstrup/intmap v0.5.2 (BSD-2-Clause).
- The macOS build of the library (`aarch64-apple-darwin`), used only by tests, also contains github.com/tailscale/certstore v0.1.1-0.20260409135935-3638fb84b77d (MIT).
- Other modules in `core/yahui-tailnet/go/go.sum` are not compiled into either.

## 5. JavaScript

### 5.1 Vendored bundles in the app

These minified files are in the app bundle (`Resources/Chat` and `Resources/Viewer` are copied as they are). Each one has a license file next to it, which is also in the app bundle.

| File | Contents | License | License file |
|---|---|---|---|
| `Chat/vendor/highlight.min.js` | highlight.js 11.13.0, https://github.com/highlightjs/highlight.js; 19 grammars, built with `Tools/chat-highlight` | BSD-3-Clause | `apple/Packages/YahuiApp/Sources/ChatHost/Resources/Chat/vendor/highlight.LICENSE.md` |
| `Chat/vendor/marked.min.js` | marked 15.0.12, https://github.com/markedjs/marked | MIT; the license file also carries the original Markdown license (BSD-3-Clause, John Gruber) | `apple/Packages/YahuiApp/Sources/ChatHost/Resources/Chat/vendor/marked.LICENSE.md` |
| `Chat/vendor/katex/` | KaTeX 0.19.1, https://github.com/KaTeX/KaTeX: `katex.min.js`, `katex.min.css` (its font sources trimmed to woff2), `copy-tex.min.js` (contrib/copy-tex) and the KaTeX fonts as woff2 (`fonts/`) | MIT (the code); SIL Open Font License 1.1 (the fonts, Design Science and Khan Academy) | `apple/Packages/YahuiApp/Sources/ChatHost/Resources/Chat/vendor/katex.LICENSE.md` |
| `Chat/vendor/mermaid.min.js` | mermaid 11.17.2, https://github.com/mermaid-js/mermaid, with its runtime dependencies | MIT; bundled packages below | `apple/Packages/YahuiApp/Sources/ChatHost/Resources/Chat/vendor/mermaid.LICENSE.md` |
| `Viewer/vendor/codemirror.min.js` | CodeMirror 6 and the Lezer parsers, built from `apple/Packages/YahuiApp/Tools/viewer-vendor` | MIT (every bundled package) | `apple/Packages/YahuiApp/Sources/ChatHost/Resources/Viewer/vendor/codemirror.LICENSE.md` |

Packages bundled in `mermaid.min.js`, by license (from `mermaid.LICENSE.md`; the bundle contains DOMPurify 3.4.12, used under its Apache-2.0 option):

```
MIT (37): @antfu/install-pkg@2.1.0, @braintree/sanitize-url@7.1.2, @iconify/types@2.0.0, @iconify/utils@3.1.7, @mermaid-js/parser@1.2.1, @upsetjs/venn.js@2.0.0, commander@7.2.0, commander@8.3.0, cose-base@1.0.3, cose-base@2.2.0, cytoscape-cose-bilkent@4.1.0, cytoscape-fcose@2.2.0, cytoscape@3.35.0, dagre-d3-es@7.0.14, dayjs@1.11.23, es-toolkit@1.53.2, fastdom@1.0.12, hachure-fill@0.5.2, iconv-lite@0.6.3, import-meta-resolve@4.2.0, katex@0.16.47, layout-base@1.0.2, layout-base@2.0.1, lodash-es@4.18.1, marked@16.4.2, mermaid@11.17.2, package-manager-detector@1.10.0, path-data-parser@0.1.0, points-on-curve@0.2.0, points-on-path@0.2.1, roughjs@4.6.6, safer-buffer@2.1.2, strictdom@1.0.1, stylis@4.4.0, tinyexec@1.4.0, ts-dedent@2.3.0, uuid@14.0.3
Apache-2.0 (1): @chevrotain/types@11.1.2
BSD-3-Clause (6): d3-array@2.12.1, d3-ease@3.0.2, d3-path@1.0.9, d3-sankey@0.12.3, d3-shape@1.3.7, rw@1.3.3
ISC (33): d3-array@3.2.5, d3-axis@3.0.1, d3-brush@3.0.1, d3-chord@3.0.2, d3-color@3.1.1, d3-contour@4.0.3, d3-delaunay@6.0.6, d3-dispatch@3.0.2, d3-drag@3.0.1, d3-dsv@3.0.2, d3-fetch@3.0.2, d3-force@3.0.1, d3-format@3.1.3, d3-geo@3.1.2, d3-hierarchy@3.1.3, d3-interpolate@3.0.2, d3-path@3.1.1, d3-polygon@3.0.2, d3-quadtree@3.0.2, d3-random@3.0.2, d3-scale-chromatic@3.1.1, d3-scale@4.0.3, d3-selection@3.0.1, d3-shape@3.2.1, d3-time-format@4.1.1, d3-time@3.1.1, d3-timer@3.0.2, d3-transition@3.0.2, d3-zoom@3.0.1, d3@7.9.2, delaunator@5.1.0, internmap@1.0.1, internmap@2.0.3
(MPL-2.0 OR Apache-2.0) (1): dompurify@3.5.0
MIT (1): khroma@2.1.0 (no licence field in its package.json; its repository, github.com/fabiospampinato/khroma, is MIT)
Unlicense (1): robust-predicates@3.0.3
```

Packages bundled in `codemirror.min.js` (39, all MIT): @codemirror/autocomplete@6.20.4, @codemirror/commands@6.11.2, @codemirror/lang-cpp@6.0.3, @codemirror/lang-css@6.3.1, @codemirror/lang-go@6.0.1, @codemirror/lang-html@6.4.12, @codemirror/lang-java@6.0.2, @codemirror/lang-javascript@6.2.5, @codemirror/lang-json@6.0.2, @codemirror/lang-markdown@6.5.3, @codemirror/lang-python@6.2.1, @codemirror/lang-rust@6.0.2, @codemirror/lang-sql@6.10.0, @codemirror/lang-yaml@6.1.3, @codemirror/language@6.13.1, @codemirror/legacy-modes@6.5.5, @codemirror/merge@6.13.0, @codemirror/search@6.7.3, @codemirror/state@6.7.6, @codemirror/streamparser@6.0.0, @codemirror/view@6.44.2, @lezer/common@1.5.7, @lezer/cpp@1.1.6, @lezer/css@1.3.9, @lezer/go@1.0.1, @lezer/highlight@1.2.5, @lezer/html@1.3.13, @lezer/java@1.2.1, @lezer/javascript@1.5.7, @lezer/json@1.0.3, @lezer/lr@1.4.13, @lezer/markdown@1.8.3, @lezer/python@1.1.20, @lezer/rust@1.0.3, @lezer/yaml@1.0.4, @marijn/find-cluster-break@1.0.4, crelt@1.0.7, style-mod@4.1.5, w3c-keyname@2.2.8.

### 5.2 `apple/Packages/YahuiApp/Tools/viewer-vendor`

A build tool that produces `codemirror.min.js`; it is not shipped. Its `package-lock.json` resolves 67 packages, all MIT. 39 of them are in the bundle (list above). `@codemirror/lint` 6.9.8 is resolved but not included in the bundle. `esbuild` 0.28.2 and its 26 platform packages (`@esbuild/*` 0.28.2) are the bundler.

The chat highlighter is built separately by `apple/Packages/YahuiApp/Tools/chat-highlight`.
Its runtime dependency is highlight.js 11.13.0 (BSD-3-Clause); esbuild 0.28.2
and its platform packages (MIT) are build tools only and are not shipped.

### 5.3 `relay/cloudflare`

The Worker has no runtime dependencies: the deployed code is `src/index.js` and `src/auth.js`, which are Yahui code. `package.json` has only `devDependencies`, `cf` 1.0.0-rc.6 and `wrangler` 4.169.1 (both MIT OR Apache-2.0), which bundle and deploy the Worker. With their transitive dependencies, `package-lock.json` resolves 146 packages, all marked dev. They are used on the deploying machine and are not part of the deployed Worker. Licenses as recorded in `package-lock.json`:

<details>
<summary>All 146 packages by license</summary>

- `MIT` (94): @cloudflare/build-output-utils@1.0.0-rc.4, @cloudflare/config@1.0.0-rc.4, @cloudflare/runtime-types@0.1.34, @cspotcode/source-map-support@0.8.1, @emnapi/runtime@1.11.3, @esbuild/aix-ppc64@0.28.2, @esbuild/android-arm64@0.28.2, @esbuild/android-arm@0.28.2, @esbuild/android-x64@0.28.2, @esbuild/darwin-arm64@0.28.2, @esbuild/darwin-x64@0.28.2, @esbuild/freebsd-arm64@0.28.2, @esbuild/freebsd-x64@0.28.2, @esbuild/linux-arm64@0.28.2, @esbuild/linux-arm@0.28.2, @esbuild/linux-ia32@0.28.2, @esbuild/linux-loong64@0.28.2, @esbuild/linux-mips64el@0.28.2, @esbuild/linux-ppc64@0.28.2, @esbuild/linux-riscv64@0.28.2, @esbuild/linux-s390x@0.28.2, @esbuild/linux-x64@0.28.2, @esbuild/netbsd-arm64@0.28.2, @esbuild/netbsd-x64@0.28.2, @esbuild/openbsd-arm64@0.28.2, @esbuild/openbsd-x64@0.28.2, @esbuild/openharmony-arm64@0.28.2, @esbuild/sunos-x64@0.28.2, @esbuild/win32-arm64@0.28.2, @esbuild/win32-ia32@0.28.2, @esbuild/win32-x64@0.28.2, @img/colour@1.1.0, @jridgewell/resolve-uri@3.1.3, @jridgewell/sourcemap-codec@1.6.0, @jridgewell/trace-mapping@0.3.9, @poppinss/colors@4.1.6, @poppinss/dumper@0.6.5, @poppinss/exception@1.2.3, @sindresorhus/is@7.2.0, @types/node-fetch@2.6.13, @types/node@18.19.130, @types/yargs-parser@21.0.3, @types/yargs@17.0.24, abort-controller@3.0.0, agentkeepalive@4.6.0, asynckit@0.4.0, blake3-wasm@2.1.5, call-bind-apply-helpers@1.0.2, chalk@5.3.0, combined-stream@1.0.8, cookie@1.1.1, delayed-stream@1.0.0, dunder-proto@1.0.1, error-stack-parser-es@1.0.5, es-define-property@1.0.1, es-errors@1.3.0, es-object-atoms@1.1.2, es-set-tostringtag@2.1.0, esbuild@0.28.2, event-target-shim@5.0.1, form-data-encoder@1.7.2, form-data@4.0.6, formdata-node@4.4.1, fsevents@2.3.3, function-bind@1.1.2, get-intrinsic@1.3.0, get-proto@1.0.1, gopd@1.2.0, has-symbols@1.1.0, has-tostringtag@1.0.2, hasown@2.0.4, humanize-ms@1.2.1, kleur@4.1.5, math-intrinsics@1.1.0, mime-db@1.52.0, mime-types@2.1.35, miniflare@5.20261123.1-beta, miniflare@5.20261127.1-beta, ms@2.1.3, node-domexception@1.0.0, node-fetch@2.7.0, path-to-regexp@6.3.0, pathe@2.0.3, supports-color@10.2.2, tr46@0.0.3, undici-types@5.26.5, undici@7.30.2, unenv@2.0.0-rc.24, web-streams-polyfill@4.0.0-beta.3, whatwg-url@5.0.0, ws@8.21.0, youch-core@0.3.3, youch@4.1.0-beta.10, zod@4.6.6
- `Apache-2.0` (27): @cloudflare/workerd-darwin-64@1.20261123.1, @cloudflare/workerd-darwin-64@1.20261127.1, @cloudflare/workerd-darwin-arm64@1.20261123.1, @cloudflare/workerd-darwin-arm64@1.20261127.1, @cloudflare/workerd-linux-64@1.20261123.1, @cloudflare/workerd-linux-64@1.20261127.1, @cloudflare/workerd-linux-arm64@1.20261123.1, @cloudflare/workerd-linux-arm64@1.20261127.1, @cloudflare/workerd-windows-64@1.20261123.1, @cloudflare/workerd-windows-64@1.20261127.1, @img/sharp-darwin-arm64@0.35.5, @img/sharp-darwin-x64@0.35.5, @img/sharp-freebsd-wasm32@0.35.5, @img/sharp-linux-arm64@0.35.5, @img/sharp-linux-arm@0.35.5, @img/sharp-linux-ppc64@0.35.5, @img/sharp-linux-riscv64@0.35.5, @img/sharp-linux-s390x@0.35.5, @img/sharp-linux-x64@0.35.5, @img/sharp-linuxmusl-arm64@0.35.5, @img/sharp-linuxmusl-x64@0.35.5, @img/sharp-webcontainers-wasm32@0.35.5, cloudflare@5.2.0, detect-libc@2.1.2, sharp@0.35.5, workerd@1.20261123.1, workerd@1.20261127.1
- `LGPL-3.0-or-later` (10): @img/sharp-libvips-darwin-arm64@1.3.4, @img/sharp-libvips-darwin-x64@1.3.4, @img/sharp-libvips-linux-arm64@1.3.4, @img/sharp-libvips-linux-arm@1.3.4, @img/sharp-libvips-linux-ppc64@1.3.4, @img/sharp-libvips-linux-riscv64@1.3.4, @img/sharp-libvips-linux-s390x@1.3.4, @img/sharp-libvips-linux-x64@1.3.4, @img/sharp-libvips-linuxmusl-arm64@1.3.4, @img/sharp-libvips-linuxmusl-x64@1.3.4
- `MIT OR Apache-2.0` (5): @cloudflare/kv-asset-handler@0.5.1, @cloudflare/unenv-preset@2.16.2, @cloudflare/workers-utils@0.59.0, cf@1.0.0-rc.6, wrangler@4.169.1
- `Apache-2.0 AND LGPL-3.0-or-later` (3): @img/sharp-win32-arm64@0.35.5, @img/sharp-win32-ia32@0.35.5, @img/sharp-win32-x64@0.35.5
- `BSD-2-Clause` (2): dotenv@16.3.1, webidl-conversions@3.0.1
- `0BSD` (1): tslib@2.9.1
- `Apache-2.0 AND LGPL-3.0-or-later AND MIT` (1): @img/sharp-wasm32@0.35.5
- `BSD-3-Clause` (1): devtools-protocol@0.0.1182435
- `CC0-1.0` (1): @speed-highlight/core@1.2.24
- `ISC` (1): semver@7.8.6

</details>

## 6. Swift packages

- The Swift packages are local: `apple/Packages/YahuiApp`, `apple/Packages/YahuiKit`, and `apple/Packages/YahuiPhone` (Yahui code).
- One remote package: **Sparkle** 2.10.1 (https://github.com/sparkle-project/Sparkle), pinned to that exact version in `apple/Packages/YahuiApp/Package.swift` (resolved in its `Package.resolved`), a dependency of the Mac app's executable only. SwiftPM fetches Sparkle's prebuilt binary framework (`Sparkle-for-Swift-Package-Manager.zip`, checked against the checksum in Sparkle's manifest); no Sparkle source is in this repository. The Mac app carries `Contents/Frameworks/Sparkle.framework` (without its XPC services) and uses it to update itself. License: MIT (Copyright (c) 2006-2013 Andy Matuschak and others, as listed in Sparkle's `LICENSE`); the same file lists the code inside Sparkle under other permissive licenses: bsdiff/bspatch 4.3 (BSD-2-Clause), sais-lite (MIT), the portable Ed25519 implementation by Orson Peters (zlib) and `SUSignatureVerifier` (BSD-2-Clause). The full texts are in Sparkle's `LICENSE` at https://github.com/sparkle-project/Sparkle/blob/2.10.1/LICENSE.
- One pinned source dependency fetched at build time: **ZeroKit** (https://github.com/OskarGroth/ZeroKit), pinned to the commit in `third_party/zerokit.pin` and checked out into `apple/build/ZeroKit` by `apple/scripts/prepare-zerokit.sh` with the patches in `apple/zerokit/patches/` (`ZeroKitCore` and `ZeroKitMac` linked into the Mac app, `ZeroKitCore` and `ZeroKitIOS` linked into the iPhone and iPad app); no ZeroKit source is in this repository. License: MIT (Copyright (c) Oskar Groth, in ZeroKit's `LICENSE`).
- Binary targets: `GhosttyKit.xcframework` ([section 3](#3-ghostty-and-ghosttykit)) and `YahuiFFI.xcframework`, built from `core/yahui-ffi` ([section 1](#1-rust-crates)); its iOS slices also contain the Go library of [section 4](#4-go-modules-in-the-tailscale-node).
- `apple/Packages/YahuiKit/Sources/YahuiFFI/yahui_ffi.swift` and `apple/Packages/YahuiKit/Headers/yahui_ffiFFI.h` are generated by UniFFI 0.32.2 (MPL-2.0, https://github.com/mozilla/uniffi-rs) from Yahui's Rust interface. They contain code from UniFFI's templates and have no license header.
- Apple's system frameworks are used from the operating system and are not bundled.

## 7. Other resources and trademarks

### 7.1 Agent brand marks

`apple/Packages/YahuiApp/Sources/ProviderMarks/Resources/Brands/` holds the marks shown next to an agent's name, and they are in the app bundle. They are trademarks of their owners. They identify the agent only and do not imply sponsorship or endorsement. Yahui's MIT License and the repository licenses listed here do not grant any trademark rights. `Brands/SOURCES.md` records each mark's source and terms, and `Brands/SHA256SUMS` records the files.

| Mark | Files | Trademark owner | Source | Terms |
|---|---|---|---|---|
| Codex app icon | `codex-light.png`, `codex-dark.png`, `Sources/codex-icon-light.png`, `Sources/codex-icon-dark.png` | OpenAI | the official Codex desktop app for macOS, version 26.1212.41730 | OpenAI's trademark; no open-source license |
| Claude logo | `claude.png`, `Sources/claude.svg` | Anthropic | `.github/logo.svg` in https://github.com/anthropics/anthropic-sdk-typescript | repository license Apache-2.0, kept as `Sources/LICENSE-Anthropic-SDK` |
| Pi badge | `pi.png`, `Sources/pi.svg` | the Pi project | Pi press kit, https://pi.dev/press-kit | repository license MIT, kept as `Sources/LICENSE-Pi` |
| OpenCode logo | `opencode-light.png`, `opencode-dark.png`, `Sources/opencode-logo-light.svg`, `Sources/opencode-logo-dark.svg`, `Sources/opencode-logo-light.png`, `Sources/opencode-logo-dark.png` | Anomaly | OpenCode brand page, https://opencode.ai/brand | brand page terms |
| Oh My Pi icon | `omp.png`, `Sources/omp-favicon.svg`, `Sources/omp-favicon.png` | the Oh My Pi project | site icon of https://omp.sh | repository license MIT; no brand terms stated |
| Google Antigravity icon | `agy.png`, `Sources/antigravity-logo.png`, `Sources/antigravity-favicon.svg` | Google | site icon of https://antigravity.google | Google's site terms and brand permissions |
| Grok mark (shown for Grok Build) | `grok.png`, `Sources/grok.svg`, `Sources/grok-favicon.svg`, `Sources/grok-android-chrome-512x512.png` | xAI | site icon of https://grok.com | xAI's site terms; no open-source license |

### 7.2 Fonts, icons and other resources

- The KaTeX fonts (woff2, `Chat/vendor/katex/fonts/`) draw math in the chat page and the file viewer; they come with KaTeX and are under the SIL Open Font License 1.1, whose text is in `katex.LICENSE.md` ([section 5.1](#51-vendored-bundles-in-the-app)). Yahui ships no other third-party font of its own. The fonts embedded in GhosttyKit are listed in [section 3.1](#31-libraries-and-data-compiled-into-ghosttykit-for-macos-and-ios).
- The app icons (`design/app-icons/`, and the icons drawn in code in `apple/Packages/YahuiApp/Sources/AppState/AppIcon.swift` and `apple/Packages/YahuiApp/Sources/ShellUI/AppIconMac.swift`) and the inline SVG icons in the chat page's CSS are Yahui's own.

## 8. License files in this repository

- `LICENSE` and `NOTICE`: Yahui.
- `third_party/herdr/LICENSE`: Herdr (Apache-2.0).
- `third_party/upstream/herdr/LICENSE`, `third_party/upstream/herdr-core/LICENSE`, `third_party/upstream/herdr-app/LICENSE`: the Herdr submodules (Apache-2.0).
- `apple/Packages/YahuiApp/Sources/ChatHost/Resources/Chat/vendor/highlight.LICENSE.md`
- `apple/Packages/YahuiApp/Sources/ChatHost/Resources/Chat/vendor/marked.LICENSE.md`
- `apple/Packages/YahuiApp/Sources/ChatHost/Resources/Chat/vendor/katex.LICENSE.md`
- `apple/Packages/YahuiApp/Sources/ChatHost/Resources/Chat/vendor/mermaid.LICENSE.md`
- `apple/Packages/YahuiApp/Sources/ChatHost/Resources/Viewer/vendor/codemirror.LICENSE.md`
- `apple/Packages/YahuiApp/Sources/ProviderMarks/Resources/Brands/Sources/LICENSE-Anthropic-SDK` (Apache-2.0)
- `apple/Packages/YahuiApp/Sources/ProviderMarks/Resources/Brands/Sources/LICENSE-Pi` (MIT)

The license texts of the Rust crates are in each crate's published package and repository, those of the Go modules in each module's download and repository; the license texts of Ghostty and its dependencies, and Sparkle's, are in their repositories.

## 9. Programs downloaded at run time

These are not shipped with Yahui, not compiled into it and not in this repository. A Yahui component downloads them on the user's machine when a feature that needs them is turned on, and runs them there as separate programs.

| Program | Used for | Downloaded by | From | License |
|---|---|---|---|---|
| tokscale (https://github.com/junhoyeo/tokscale) | reading the agents' account usage (`protocol/account-usage.md`) | `yahui-gateway`'s source, only on a machine that an agent's account usage is assigned to, the version the user's settings pin | the npm registry: the platform package `@tokscale/cli-<os>-<arch>[-libc]`, checked against the registry's SHA-512 integrity | MIT |

## 10. Tools the release build downloads

Used only while making a release (`apple/scripts/release-mac.sh`, docs/06-release/06.04-release-workflow.md); not shipped with Yahui, not compiled into it and not in this repository.

| Tool | Used for | From | License |
|---|---|---|---|
| Sparkle's `sign_update` (Sparkle 2.10.1, https://github.com/sparkle-project/Sparkle) | the EdDSA signatures of the image and of the update feed | Sparkle's release archive `Sparkle-2.10.1.tar.xz` on GitHub, checked by SHA-256 | MIT, with the parts listed in [section 6](#6-swift-packages) |
