import AppState
import Foundation

/// The app's hub: the bundled `yahui-gateway app-hub`, run on its own
/// (docs/02-gateway/02.07 "Hub lifecycle"). Opening the app starts it when
/// it is not running (or replaces one of another version); quitting the
/// app leaves it running with its machines and devices; Settings › Hub
/// stops and starts it. It listens on the owner's local socket
/// (`<home>/run/hub.sock`, 0600 in a 0700 directory), so the app connects
/// without pairing. Herdr and the agents are never touched.
@MainActor final class BuiltInHub {
    let gateway: URL
    let home: URL
    /// The version of the hub this app replaced at launch, if it did.
    private(set) var replacedVersion: String?

    init(gateway: URL, home: URL) {
        self.gateway = gateway
        self.home = home
    }

    /// The gateway: `--gateway`, `YAHUI_GATEWAY`, else the app's own helper.
    static func gatewayURL(_ launch: LaunchConfiguration) -> URL {
        if let p = launch.gatewayPath { return URL(fileURLWithPath: p) }
        if let p = ProcessInfo.processInfo.environment["YAHUI_GATEWAY"], !p.isEmpty { return URL(fileURLWithPath: p) }
        return Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/yahui-gateway")
    }

    /// The app's directory: `--home`, `YAHUI_HOME`, else Application Support/Yahui.
    static func homeURL(_ launch: LaunchConfiguration) -> URL {
        if let p = launch.homePath { return URL(fileURLWithPath: p) }
        if let p = ProcessInfo.processInfo.environment["YAHUI_HOME"], !p.isEmpty { return URL(fileURLWithPath: p) }
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("Library/Application Support")
        return base.appendingPathComponent("Yahui")
    }

    /// The environment the gateway runs with: the app's, without a Herdr
    /// pane's variables (only Herdr's default session is supported).
    nonisolated static func environment() -> [String: String] {
        var e = ProcessInfo.processInfo.environment.filter { k, _ in !k.hasPrefix("HERDR_") && !k.hasPrefix("HC_") }
        // The relay Worker project this app carries (Contents/Resources/relay/cloudflare):
        // whichever gateway runs (the bundled one, or --gateway=PATH), `relay …` copies it
        // to the relay folder and names that folder in the commands (docs/02-gateway/02.08).
        if e["YAHUI_RELAY_PROJECT"] == nil,
           let r = Bundle.main.resourceURL?.appendingPathComponent("relay/cloudflare"),
           FileManager.default.fileExists(atPath: r.appendingPathComponent("package.json").path) {
            e["YAHUI_RELAY_PROJECT"] = r.path
        }
        return e
    }

    /// Makes sure the hub runs (`hub-ctl start`: starts it detached when it
    /// is not running, replaces one of another version, and otherwise finds
    /// the one already running) and returns the invite text of its local
    /// socket. The hub is not the app's child: quitting the app leaves it
    /// running, with its machines and devices.
    func start() async -> Result<String, SetupProblem> {
        guard FileManager.default.isExecutableFile(atPath: gateway.path) else {
            return .failure(SetupProblem(code: "no_gateway", message: "Yahui’s gateway is missing from the app (\(gateway.path)).",
                                         remedy: "Download Yahui again and copy it to Applications."))
        }
        try? FileManager.default.createDirectory(at: home, withIntermediateDirectories: true,
                                                 attributes: [.posixPermissions: 0o700])
        try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: home.path)
        let gateway = gateway, home = home
        let line: String? = await Task.detached { () -> String? in
            let p = Process()
            p.executableURL = gateway
            p.arguments = ["hub-ctl", "start", "--home", home.path]
            p.environment = Self.environment()
            let out = Pipe()
            p.standardOutput = out
            p.standardError = FileHandle.nullDevice
            p.standardInput = FileHandle.nullDevice
            do { try p.run() } catch { return nil }
            var last: String?
            while let l = Self.readLine(out.fileHandleForReading) { last = l }
            p.waitUntilExit()
            return last
        }.value
        let logPath = home.appendingPathComponent("logs/hub.log").path
        guard let line, let first = (try? JSONSerialization.jsonObject(with: Data(line.utf8))) as? [String: Any] else {
            return .failure(SetupProblem(code: "hub_failed", message: "Yahui’s hub did not start.",
                                         remedy: "Its log is in \(logPath)."))
        }
        if first["event"] as? String == "error" {
            return .failure(SetupProblem(code: first["code"] as? String ?? "hub_failed",
                                         message: first["message"] as? String ?? "Yahui’s hub could not start.",
                                         remedy: first["remedy"] as? String ?? ""))
        }
        guard let gatewayId = first["gateway_id"] as? String, let socket = first["socket"] as? String else {
            return .failure(SetupProblem(code: "hub_failed", message: "Yahui’s hub did not start properly."))
        }
        replacedVersion = first["replaced"] as? String
        return .success(LocalHubInvite.text(gatewayId: gatewayId, socket: socket))
    }

    /// One line from a pipe (blocking; off the main actor).
    nonisolated static func readLine(_ h: FileHandle) -> String? {
        var bytes = Data()
        while true {
            let b = h.readData(ofLength: 1)
            if b.isEmpty { return bytes.isEmpty ? nil : String(decoding: bytes, as: UTF8.self) }
            if b.first == 0x0A { return String(decoding: bytes, as: UTF8.self) }
            bytes.append(b)
        }
    }
}
