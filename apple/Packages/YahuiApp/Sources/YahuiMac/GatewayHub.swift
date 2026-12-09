import AppState
import Foundation

/// The hub, its listener, pairing and the device list through the bundled
/// gateway (`yahui-gateway hub-ctl | pair | devices | login-item --home
/// HOME`, JSON lines on stdout; docs/02-gateway/02.07).
final class GatewayHub: HubManaging, RelayManaging, @unchecked Sendable {
    let gateway: URL
    let home: URL
    /// `--launch-agents-dir` for every `login-item` call (tests); nil: the user's LaunchAgents.
    let launchAgentsDir: String?
    /// `--port` when listening is turned on (tests); nil: the hub's own (7443 or the saved one).
    let devicePort: Int?

    init(gateway: URL, home: URL, launchAgentsDir: String? = nil, devicePort: Int? = nil) {
        self.gateway = gateway
        self.home = home
        self.launchAgentsDir = launchAgentsDir
        self.devicePort = devicePort
    }

    private var agentsArg: [String] { launchAgentsDir.map { ["--launch-agents-dir", $0] } ?? [] }

    /// Runs the gateway; the last JSON line.
    private func run(_ args: [String]) async -> [String: Any]? {
        let gateway = gateway
        let text: String? = await Task.detached { () -> String? in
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
            while let line = BuiltInHub.readLine(out.fileHandleForReading) { last = line }
            p.waitUntilExit()
            return last
        }.value
        return text.flatMap { (try? JSONSerialization.jsonObject(with: Data($0.utf8))) as? [String: Any] }
    }

    private var homeArg: [String] { ["--home", home.path] }

    static func problem(_ v: [String: Any]?) -> SetupProblem {
        guard let v, v["event"] as? String == "error" else {
            return SetupProblem(code: "failed", message: "Yahui’s gateway did not answer.", remedy: "Quit Yahui and open it again.")
        }
        return SetupProblem(code: v["code"] as? String ?? "failed", message: v["message"] as? String ?? "",
                            remedy: v["remedy"] as? String ?? "")
    }

    static func hubState(_ v: [String: Any]?) -> HubState {
        guard let v, v["running"] as? Bool == true || v["event"] as? String == "ready" else { return .stopped }
        let l = v["listening"] as? [String: Any] ?? [:]
        return HubState(running: true, version: v["version"] as? String ?? "", gatewayId: v["gateway_id"] as? String ?? "",
                        name: v["hub_name"] as? String ?? "", listening: l["enabled"] as? Bool ?? false,
                        listenError: l["error"] as? String, port: l["port"] as? Int ?? 7443,
                        addresses: v["addresses"] as? [String] ?? [],
                        connectedDevices: v["connected_devices"] as? Int ?? 0, pairedDevices: v["paired_devices"] as? Int ?? 0)
    }

    static func device(_ o: [String: Any]) -> PairedDevice? {
        guard let id = o["id"] as? String else { return nil }
        let conns = (o["connections"] as? [[String: Any]] ?? []).compactMap { $0["via"] as? String }
        let seen = (o["last_seen_unix"] as? NSNumber).map { Date(timeIntervalSince1970: $0.doubleValue) }
        // What the device reported of its routes (step 2), on any live connection.
        let routes = (o["connections"] as? [[String: Any]] ?? [])
            .flatMap { $0["routes"] as? [[String: Any]] ?? [] }
            .compactMap { r -> DeviceRouteReport? in
                guard let m = r["machine_id"] as? String, let k = (r["route"] as? String).flatMap(MachineRouteKind.init(rawValue:))
                else { return nil }
                return DeviceRouteReport(machineId: m, kind: k, address: r["address"] as? String)
            }
        return PairedDevice(id: id, name: o["name"] as? String ?? id, kind: o["kind"] as? String ?? "",
                            permission: DevicePermission(rawValue: o["permission"] as? String ?? "") ?? .read,
                            revoked: o["revoked"] as? Bool ?? false, lastSeen: seen, connectedVia: conns,
                            lastVia: o["last_via"] as? String, routes: routes)
    }

    func status() async -> HubState {
        Self.hubState(await run(["hub-ctl", "status"] + homeArg))
    }

    func start() async -> Result<HubState, SetupProblem> {
        let v = await run(["hub-ctl", "start"] + homeArg)
        guard v?["event"] as? String == "ready" else { return .failure(Self.problem(v)) }
        return .success(await status())
    }

    func stop() async -> Result<Void, SetupProblem> {
        let v = await run(["hub-ctl", "stop"] + homeArg)
        return v?["event"] as? String == "stopped" ? .success(()) : .failure(Self.problem(v))
    }

    func setListening(_ on: Bool) async -> Result<HubState, SetupProblem> {
        let port = on ? (devicePort.map { ["--port", String($0)] } ?? []) : []
        let v = await run(["hub-ctl", "listen", on ? "--on" : "--off"] + port + homeArg)
        return v?["event"] as? String == "status" ? .success(Self.hubState(v)) : .failure(Self.problem(v))
    }

    func devices() async -> Result<DeviceList, SetupProblem> {
        let v = await run(["devices", "list"] + homeArg)
        guard v?["event"] as? String == "devices", let rows = v?["devices"] as? [[String: Any]] else { return .failure(Self.problem(v)) }
        // Each machine's copy of the registry (the Mac's replicator, step 2).
        let machines = (v?["machines"] as? [String: [String: Any]] ?? [:]).map { id, r in
            MachineSync(id: id, label: r["label"] as? String ?? id, revision: (r["revision"] as? NSNumber)?.intValue,
                        online: r["online"] as? Bool ?? false, error: r["error"] as? String,
                        directEnabled: r["direct_enabled"] as? Bool ?? true, listening: r["listening"] as? Bool ?? false,
                        addresses: r["addresses"] as? [String] ?? [],
                        relayEnabled: r["relay_enabled"] as? Bool ?? true,
                        relayLink: RelayLink(word: r["relay_state"] as? String))
        }.sorted { $0.label < $1.label }
        return .success(DeviceList(devices: rows.compactMap(Self.device), revision: (v?["revision"] as? NSNumber)?.intValue ?? 0,
                                   machines: machines))
    }

    func rename(deviceId: String, name: String) async -> Result<Void, SetupProblem> {
        let v = await run(["devices", "rename", "--id=\(deviceId)", "--name=\(name)"] + homeArg)
        return v?["event"] as? String == "renamed" ? .success(()) : .failure(Self.problem(v))
    }

    // MARK: Remote Access (step 3: `relay …`, `machines relay`)

    func relay() async -> Result<RelaySetting, SetupProblem> {
        let v = await run(["relay", "show"] + homeArg)
        return v.flatMap(RelaySetting.parse).map { .success($0) } ?? .failure(Self.problem(v))
    }

    func prepareRelay() async -> Result<RelaySetting, SetupProblem> {
        let v = await run(["relay", "prepare"] + homeArg)
        return v.flatMap(RelaySetting.parse).map { .success($0) } ?? .failure(Self.problem(v))
    }

    func prepareRelay(kind: RelayKind, url: String?, ssh: String?, arch: String?) async -> Result<RelaySetting, SetupProblem> {
        var args = ["relay", "prepare", "--kind=\(kind.rawValue)"]
        if let url { args.append("--url=\(url)") }
        if let ssh { args.append("--ssh=\(ssh)") }
        if let arch { args.append("--arch=\(arch)") }
        let v = await run(args + homeArg)
        return v.flatMap(RelaySetting.parse).map { .success($0) } ?? .failure(Self.problem(v))
    }

    func setUpRelay(url: String) async -> Result<RelaySetting, SetupProblem> {
        let v = await run(["relay", "setup", "--url=\(url)"] + homeArg)
        return v.flatMap(RelaySetting.parse).map { .success($0) } ?? .failure(Self.problem(v))
    }

    func checkRelay(url: String?) async -> Result<RelayCheck, SetupProblem> {
        let v = await run(["relay", "check"] + (url.map { ["--url=\($0)"] } ?? []) + homeArg)
        return v.flatMap(RelayCheck.parse).map { .success($0) } ?? .failure(Self.problem(v))
    }

    func relayPrompt(kind: RelayKind, role: RelayRole, url: String?, domain: String?, ssh: String?, arch: String?,
                     task: String) async -> Result<RelayPrompt, SetupProblem> {
        var args = ["relay", "prompt", "--kind=\(kind.rawValue)", "--task=\(task)"]
        if kind == .selfhost { args.append("--role=\(role.rawValue)") }
        if let url { args.append("--url=\(url)") }
        if let domain { args.append("--domain=\(domain)") }
        if let ssh { args.append("--ssh=\(ssh)") }
        if let arch { args.append("--arch=\(arch)") }
        let v = await run(args + homeArg)
        return v.flatMap(RelayPrompt.parse).map { .success($0) } ?? .failure(Self.problem(v))
    }

    func rotateRelay(finish: Bool) async -> Result<RelaySetting, SetupProblem> {
        let v = await run(["relay", "rotate"] + (finish ? ["--finish"] : []) + homeArg)
        return v.flatMap(RelaySetting.parse).map { .success($0) } ?? .failure(Self.problem(v))
    }

    func removeRelay() async -> Result<Void, SetupProblem> {
        await removeRelayReporting().map { _ in () }
    }

    func removeRelayReporting() async -> Result<RelayRemoval?, SetupProblem> {
        let v = await run(["relay", "remove"] + homeArg)
        guard let v, v["event"] as? String == "relay" else { return .failure(Self.problem(v)) }
        return .success(RelayRemoval.parse(v))
    }

    func setRelayAccess(machineId: String, on: Bool) async -> Result<Void, SetupProblem> {
        let v = await run(["machines", "--home", home.path, "relay", "--id=\(machineId)", "--set=\(on ? "on" : "off")"])
        return v?["event"] as? String == "done" ? .success(()) : .failure(Self.problem(v))
    }

    func setDirectAccess(machineId: String, on: Bool) async -> Result<Void, SetupProblem> {
        let v = await run(["machines", "--home", home.path, "direct", "--id=\(machineId)", "--set=\(on ? "on" : "off")"])
        return v?["event"] as? String == "done" ? .success(()) : .failure(Self.problem(v))
    }

    func revoke(deviceId: String) async -> Result<Void, SetupProblem> {
        let v = await run(["devices", "revoke", "--id=\(deviceId)"] + homeArg)
        return v?["event"] as? String == "revoked" ? .success(()) : .failure(Self.problem(v))
    }

    func loginItem() async -> LoginItemState {
        let v = await run(["login-item", "status"] + homeArg + agentsArg)
        return LoginItemState(enabled: v?["enabled"] as? Bool ?? false, upToDate: v?["up_to_date"] as? Bool ?? true)
    }

    func setLoginItem(_ on: Bool) async -> Result<LoginItemState, SetupProblem> {
        let v = await run(["login-item", on ? "enable" : "disable"] + homeArg + agentsArg)
        guard v?["event"] as? String == "login_item" else { return .failure(Self.problem(v)) }
        return .success(LoginItemState(enabled: v?["enabled"] as? Bool ?? false, upToDate: v?["up_to_date"] as? Bool ?? true))
    }

    /// `pair --permission P`: a process that holds the pairing window; its
    /// stdin is the sheet's lifeline (closing it withdraws the code).
    final class Session: PairingSession, @unchecked Sendable {
        let process = Process()
        let stdin = Pipe()
        private let lock = NSLock()
        private var done = false

        func cancel() {
            lock.lock()
            let first = !done
            done = true
            lock.unlock()
            guard first else { return }
            try? stdin.fileHandleForWriting.close()
            if process.isRunning { process.terminate() }
        }

        var cancelled: Bool { lock.lock(); defer { lock.unlock() }; return done }

        /// `allow` / `decline` on `pair`'s stdin answers the claim waiting through the relay.
        func answer(allow: Bool) {
            lock.lock(); let open = !done; lock.unlock()
            guard open else { return }
            try? stdin.fileHandleForWriting.write(contentsOf: Data((allow ? "allow\n" : "decline\n").utf8))
        }
    }

    func pair(permission: DevicePermission, events: @escaping @Sendable (PairingEvent) -> Void) -> any PairingSession {
        let s = Session()
        let p = s.process
        p.executableURL = gateway
        p.arguments = ["pair", "--permission=\(permission.rawValue)"] + homeArg
        p.environment = BuiltInHub.environment()
        let out = Pipe()
        // Only the gateway holds the read end of its stdin.
        _ = fcntl(s.stdin.fileHandleForWriting.fileDescriptor, F_SETFD, FD_CLOEXEC)
        _ = fcntl(out.fileHandleForReading.fileDescriptor, F_SETFD, FD_CLOEXEC)
        p.standardInput = s.stdin
        p.standardOutput = out
        p.standardError = FileHandle.nullDevice
        do { try p.run() } catch {
            events(.failed(SetupProblem(code: "failed", message: "Yahui could not start pairing: \(error.localizedDescription)")))
            return s
        }
        Thread.detachNewThread {
            var ended = false
            while let line = BuiltInHub.readLine(out.fileHandleForReading) {
                guard let v = (try? JSONSerialization.jsonObject(with: Data(line.utf8))) as? [String: Any] else { continue }
                if s.cancelled { break }
                switch v["event"] as? String {
                case "pairing":
                    let exp = (v["expires_at_unix"] as? NSNumber).map { Date(timeIntervalSince1970: $0.doubleValue) } ?? Date()
                    let relay = (v["relay"] as? [String: Any]).map { $0["state"] as? String ?? "connecting" }
                    events(.showing(PairingCode(payload: v["payload"] as? String ?? "", expiresAt: exp,
                                                addresses: v["addresses"] as? [String] ?? [], hubName: v["hub_name"] as? String ?? "",
                                                relayState: relay)))
                case "relay":
                    events(.relay(v["state"] as? String ?? "failed"))
                case "approval":
                    let d = v["device"] as? [String: Any] ?? [:]
                    let exp = (v["expires_at_unix"] as? NSNumber).map { Date(timeIntervalSince1970: $0.doubleValue) } ?? Date().addingTimeInterval(60)
                    events(.approval(PairingApproval(name: d["name"] as? String ?? "", kind: d["kind"] as? String ?? "", expiresAt: exp)))
                case "declined":
                    ended = true
                    events(.declined(v["reason"] as? String ?? "declined"))
                case "paired":
                    ended = true
                    if let d = (v["device"] as? [String: Any]).flatMap(Self.device) { events(.paired(d)) }
                case "expired":
                    ended = true
                    events(.expired)
                case "error":
                    ended = true
                    events(.failed(Self.problem(v)))
                default:
                    break
                }
            }
            p.waitUntilExit()
            if !ended && !s.cancelled {
                events(.failed(SetupProblem(code: "failed", message: "Pairing stopped.", remedy: "Show a new code.")))
            }
        }
        return s
    }
}
