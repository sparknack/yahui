# Yahui on the iPhone and iPad

Build the iPhone/iPad app on your Mac and sign it with your own Apple ID.
A free Apple ID works; the app then runs for 7 days per install. To sign
it for distribution under your own developer team, see
[`docs/06-release/06.03-apple-signing.md`](../../docs/06-release/06.03-apple-signing.md).

## Building it yourself (your own Apple ID)

### Once

1. On the Mac, in this checkout, build the Rust core and the terminal
   library for the iPhone (Xcode with its iOS platform and Metal toolchain,
   Rust with `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`):
   `apple/scripts/build-rust-apple.sh --ios`, then
   `GHOSTTYKIT_TARGET=native-ios apple/scripts/build-ghosttykit.sh` and copy
   the result into the package (`ditto apple/build/GhosttyKit.xcframework
   apple/Packages/YahuiApp/GhosttyKit.xcframework`; `cp -R` into an existing
   copy would nest it instead of replacing it).
2. Xcode › Settings › Accounts: **+** › Apple ID, sign in (or, if your
   Apple ID is listed with an error, select it and sign in again).
3. Connect the iPhone with a cable and unlock it. On the iPhone tap
   **Trust** (Trust This Computer) and enter the passcode.
4. On the iPhone: Settings › Privacy & Security › **Developer Mode** › on,
   restart, then confirm **Turn On** after the restart. (The switch appears
   only after the iPhone has been connected to Xcode once.)

### Install (and reinstall after 7 days)

Either in Terminal, from the repository:

```sh
apple/YahuiPhone/Scripts/device-install.sh YOUR_TEAM_ID
```

(your team id: Xcode › Settings › Accounts › your Apple ID › the team's
"Personal Team"; or put `DEVELOPMENT_TEAM = YOUR_TEAM_ID` into
`apple/YahuiPhone/Signing.local.xcconfig` once and run the script without
it). It builds, signs, installs and opens Yahui on the connected iPhone.

Or in Xcode: `python3 apple/YahuiPhone/gen-project.py`, put
`DEVELOPMENT_TEAM` and an app id of yours (`YAHUI_BUNDLE_ID =
local.yahui.phone.YOUR_TEAM_ID`) into `Signing.local.xcconfig`, open
`apple/YahuiPhone/YahuiPhone.xcodeproj`, pick your iPhone as the run
destination, **Run** (⌘R).

The first time only, on the iPhone: Settings › General › **VPN & Device
Management** › your Apple ID under Developer App › **Trust**, then open
Yahui.

After 7 days the app no longer opens: connect the iPhone and run the same
command (or Run in Xcode) again. Your pairing stays (it is in the iPhone's
Keychain).

### In the Simulator

No Apple ID is needed. After step 1 above:

```sh
python3 apple/YahuiPhone/gen-project.py
xcodebuild -project apple/YahuiPhone/YahuiPhone.xcodeproj -scheme YahuiPhone \
    -destination 'generic/platform=iOS Simulator' ARCHS=arm64 build
```

`ARCHS=arm64` because the Rust and Ghostty frameworks have no x86_64
Simulator slice. Or open `apple/YahuiPhone/YahuiPhone.xcodeproj` in Xcode
and run it on an iPhone or iPad simulator.

### Notes

- The app id is `local.yahui.phone.<your team id>` (`dev.yahui.ios` is
  registered to the project's team; a free Apple ID needs an id no one else
  has). Set
  `YAHUI_BUNDLE_ID = …` in `Signing.local.xcconfig` for another one.
- A free Apple ID can have at most 3 of its own apps installed at a time
  and register 10 app ids per 7 days.
- The Simulator build needs no Apple ID (ad hoc, `local.yahui.phone`).
- Nothing of your Apple ID or team is written into the repository:
  `Signing.local.xcconfig` is git-ignored, and a team picked in Xcode lives
  only in the generated project (not committed).

## What the iPhone asks

- **Local Network** ("Yahui would like to find and connect to devices on
  your local network"): the first time Yahui connects to your Mac or a
  machine on your network (pairing, or opening the app on the same
  network). Allow it, or Yahui reaches your machines only through
  Tailscale or the relay. Changed later in Settings › Privacy & Security ›
  Local Network.
- **Camera**: when you tap Scan on the pairing screen.
- **Face ID**: when you turn on Require Face ID in Yahui's settings.
