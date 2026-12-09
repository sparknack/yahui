import Foundation

/// How the app was started. Normally the app runs its own hub
/// (nothing to pair); `--invites PATH` connects to the hubs of an invite
/// file instead (the tests).
public struct LaunchConfiguration: Equatable, Sendable {
    /// The invite file given on the command line.
    public var invitesPath: String?
    /// The app's directory (`--home`; default
    /// `~/Library/Application Support/Yahui`): the hub's identity, the
    /// machines, this Mac's source. Tests always pass one.
    public var homePath: String?
    /// The gateway to run (`--gateway`; default the app's own,
    /// `Contents/Helpers/yahui-gateway`).
    public var gatewayPath: String?
    /// The debug control socket (`--control PATH`, debug builds only).
    public var controlPath: String?
    /// The window's initial content size (`--window-size WxH`), for checks.
    public var windowSize: (width: Double, height: Double)?
    /// Do not restore the window state (`--fresh`).
    public var fresh: Bool
    /// The app's preferences in this JSON file instead of UserDefaults
    /// (`--prefs-file`): every test run passes one (`FileStorage`).
    public var prefsPath: String?
    /// Where "Start at login" writes its LaunchAgent (`--launch-agents-dir`;
    /// default `~/Library/LaunchAgents`). Every test run passes one, so a test
    /// never touches the user's LaunchAgents.
    public var launchAgentsDir: String?
    /// The device listener's port when "Allow devices to connect" is turned on
    /// (`--device-port`; default the hub's, 7443). Test runs pass another.
    public var devicePort: Int?
    /// `--test-run`: a release build offers the Test Run window (`TestRunGate`).
    public var testRun: Bool

    public init(arguments: [String]) {
        // `--name=value` (preferred: AppKit takes a bare argument such as
        // `1240x800` for a file to open, and then opens no window) or `--name value`.
        func value(_ name: String) -> String? {
            if let a = arguments.first(where: { $0.hasPrefix(name + "=") }) { return String(a.dropFirst(name.count + 1)) }
            guard let i = arguments.firstIndex(of: name), i + 1 < arguments.count else { return nil }
            return arguments[i + 1]
        }
        invitesPath = value("--invites")
        homePath = value("--home")
        gatewayPath = value("--gateway")
        controlPath = value("--control")
        fresh = arguments.contains("--fresh")
        prefsPath = value("--prefs-file")
        launchAgentsDir = value("--launch-agents-dir")
        devicePort = value("--device-port").flatMap { Int($0) }
        testRun = arguments.contains("--test-run")
        if let s = value("--window-size") {
            let parts = s.split(separator: "x").compactMap { Double($0) }
            windowSize = parts.count == 2 ? (parts[0], parts[1]) : nil
        } else {
            windowSize = nil
        }
    }

    public static func == (a: LaunchConfiguration, b: LaunchConfiguration) -> Bool {
        a.invitesPath == b.invitesPath && a.homePath == b.homePath && a.gatewayPath == b.gatewayPath
            && a.controlPath == b.controlPath && a.fresh == b.fresh && a.prefsPath == b.prefsPath
            && a.launchAgentsDir == b.launchAgentsDir && a.devicePort == b.devicePort && a.testRun == b.testRun
            && a.windowSize?.width == b.windowSize?.width && a.windowSize?.height == b.windowSize?.height
    }
}
