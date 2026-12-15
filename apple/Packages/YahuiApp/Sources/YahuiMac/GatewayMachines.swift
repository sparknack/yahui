import AppState
import Foundation

/// The app's machine management through the bundled gateway
/// (`yahui-gateway machines … --home HOME`, JSON lines on stdout). The
/// gateway does the ssh work with the user's own ssh in BatchMode; nothing
/// here asks for or keeps a password or key.
final class GatewayMachines: MachineManaging, @unchecked Sendable {
    let gateway: URL
    let home: URL

    init(gateway: URL, home: URL) {
        self.gateway = gateway
        self.home = home
    }

    /// Runs the gateway with `args`; every JSON line goes to `line` as it
    /// comes; the last one is returned (nil if there was none).
    private func run(_ args: [String], line: (@Sendable ([String: Any]) -> Void)? = nil) async -> [String: Any]? {
        let gateway = gateway
        let last: String? = await Task.detached { () -> String? in
            let p = Process()
            p.executableURL = gateway
            p.arguments = args
            p.environment = BuiltInHub.environment()
            let out = Pipe()
            p.standardOutput = out
            p.standardError = FileHandle.nullDevice
            p.standardInput = FileHandle.nullDevice
            do { try p.run() } catch { return nil }
            var last: String?
            while let text = BuiltInHub.readLine(out.fileHandleForReading) {
                guard let v = (try? JSONSerialization.jsonObject(with: Data(text.utf8))) as? [String: Any] else { continue }
                line?(v)
                last = text
            }
            p.waitUntilExit()
            return last
        }.value
        return last.flatMap { (try? JSONSerialization.jsonObject(with: Data($0.utf8))) as? [String: Any] }
    }

    private func machines(_ args: [String]) -> [String] {
        ["machines", "--home", home.path] + args
    }

    private static func problem(_ v: [String: Any]?) -> SetupProblem {
        guard let v, v["event"] as? String == "error" else {
            return SetupProblem(code: "failed", message: "Yahui’s gateway did not answer.", remedy: "Quit Yahui and open it again.")
        }
        return SetupProblem(code: v["code"] as? String ?? "failed", message: v["message"] as? String ?? "",
                            remedy: v["remedy"] as? String ?? "")
    }

    static func machine(_ o: [String: Any]?) -> ManagedMachine? {
        guard let o, let id = o["id"] as? String else { return nil }
        return ManagedMachine(id: id, label: o["label"] as? String ?? id, isThisMac: o["kind"] as? String == "local",
                              target: o["target"] as? String, installDir: o["install_dir"] as? String)
    }

    private static func done(_ v: [String: Any]?) -> Result<ManagedMachine, SetupProblem> {
        if v?["event"] as? String == "done", let m = machine(v?["machine"] as? [String: Any]) { return .success(m) }
        return .failure(problem(v))
    }

    func herdrStatus() async -> Result<HerdrPresence, SetupProblem> {
        let v = await run(["herdr-status"])
        guard let s = v?["state"] as? String, let p = HerdrPresence(rawValue: s) else { return .failure(Self.problem(v)) }
        return .success(p)
    }

    func herdrProfiles() async -> [HerdrProfile] {
        let v = await run(machines(["herdr-profiles"]))
        guard v?["event"] as? String == "herdr_profiles", let rows = v?["profiles"] as? [[String: Any]] else { return [] }
        return rows.compactMap { r in
            guard let label = r["label"] as? String, let target = r["target"] as? String else { return nil }
            return HerdrProfile(id: r["id"] as? String ?? target, label: label, target: target,
                                session: r["session"] as? String ?? "default", enabledInHerdr: r["enabled"] as? Bool ?? true)
        }
    }

    func addThisMac() async -> Result<ManagedMachine, SetupProblem> {
        Self.done(await run(machines(["add-local"])))
    }

    func add(target: String, label: String?, progress: @escaping @Sendable (SetupProgress) -> Void) async -> Result<ManagedMachine, SetupProblem> {
        var args = ["add", "--target=\(target)"]
        if let label { args.append("--label=\(label)") }
        let v = await run(machines(args)) { v in
            if v["event"] as? String == "step", let step = v["step"] as? String {
                progress(SetupProgress(step: step, message: v["message"] as? String ?? ""))
            }
        }
        return Self.done(v)
    }

    /// The machines file. Its rows' `link` (the hub's link, read on request)
    /// is not used: link states come from the app's own hub connection.
    func list() async -> Result<[ManagedMachine], SetupProblem> {
        let v = await run(machines(["list"]))
        guard v?["event"] as? String == "list", let rows = v?["machines"] as? [[String: Any]] else { return .failure(Self.problem(v)) }
        return .success(rows.compactMap { Self.machine($0["machine"] as? [String: Any]) })
    }

    func rename(id: String, label: String) async -> Result<ManagedMachine, SetupProblem> {
        Self.done(await run(machines(["rename", "--id=\(id)", "--label=\(label)"])))
    }

    func remove(id: String, deleteRemoteFiles: Bool) async -> Result<MachineRemoval, SetupProblem> {
        var args = ["remove", "--id=\(id)"]
        if deleteRemoteFiles { args.append("--delete-remote-files") }
        let v = await run(machines(args))
        if v?["event"] as? String == "done" {
            return .success(MachineRemoval(remoteFiles: v?["remote_files"] as? String, message: v?["message"] as? String ?? ""))
        }
        return .failure(Self.problem(v))
    }
}
