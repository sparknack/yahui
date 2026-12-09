#if os(macOS)
import Foundation

/// The gateway processes of one open Test Run window and its directory:
/// `yahui-gateway testrun hub | watch | ctl --home DIR …` (TestRun.swift has
/// what they print). Pipes are read on threads of their own; nothing here
/// runs on the main actor.
public final class TestRunProcesses: @unchecked Sendable {
    public let gateway: URL
    public let dir: URL
    private let environment: [String: String]
    private let hub = Process()
    private let hubIn = Pipe()
    private let lock = NSLock()
    private var stopped = false
    private var watch: (process: Process, input: Pipe)?
    private var stderrLines: [String] = []
    private let stderrDone = DispatchSemaphore(value: 0)

    /// The directories `makeDirectory` makes (the only ones `stop` removes).
    public static let directoryPrefix = "/private/tmp/ytr-"

    public enum CtlResult: Equatable, Sendable {
        case success(String)
        case failure(String)
    }

    /// `environment`: what the gateway runs with (the app's, without a Herdr pane's variables).
    public init(gateway: URL, dir: URL, environment: [String: String]) {
        self.gateway = gateway
        self.dir = dir
        self.environment = environment
    }

    /// A new `/private/tmp/ytr-XXXXXX` (0700): short, so the sockets in it fit a unix socket address.
    public static func makeDirectory() -> URL? {
        var template = Array((directoryPrefix + "XXXXXX").utf8CString)
        return template.withUnsafeMutableBufferPointer { buf -> URL? in
            guard let p = mkdtemp(buf.baseAddress) else { return nil }
            return URL(fileURLWithPath: String(cString: p), isDirectory: true)
        }
    }

    /// `yahui-gateway testrun COMMAND --home DIR [ARGS]`.
    private func configure(_ p: Process, _ command: String, _ args: [String] = []) {
        p.executableURL = gateway
        p.arguments = ["testrun", command, "--home", dir.path] + args
        p.environment = environment
    }

    /// Starts `testrun hub` with its stdin held open and returns its first line (blocking; nil when it
    /// ended without one: `errorText` has its stderr).
    public func startHub() -> String? {
        lock.lock()
        if stopped { lock.unlock(); return nil }
        configure(hub, "hub")
        let out = Pipe(), err = Pipe()
        // Only the hub holds the read end of its stdin: closing ours is its end.
        Self.closeOnExec(hubIn.fileHandleForWriting, out.fileHandleForReading, err.fileHandleForReading)
        hub.standardInput = hubIn
        hub.standardOutput = out
        hub.standardError = err
        do {
            try hub.run()
        } catch {
            lock.unlock()
            addError(error.localizedDescription)
            return nil
        }
        lock.unlock()
        Thread.detachNewThread { [self] in
            let r = LineReader(err.fileHandleForReading)
            while let l = r.next() { addError(l) }
            stderrDone.signal()
        }
        let r = LineReader(out.fileHandleForReading)
        let first = r.next()
        Thread.detachNewThread { while r.next() != nil {} }
        if first == nil { _ = stderrDone.wait(timeout: .now() + 1) }
        return first
    }

    private func addError(_ line: String) {
        lock.lock(); defer { lock.unlock() }
        stderrLines.append(line)
        if stderrLines.count > 12 { stderrLines.removeFirst(stderrLines.count - 12) }
    }

    /// The hub process runs.
    public var hubRunning: Bool { hub.processIdentifier != 0 && hub.isRunning }

    /// The last lines the hub wrote to stderr.
    public func errorText() -> String {
        lock.lock(); defer { lock.unlock() }
        return stderrLines.joined(separator: "\n")
    }

    /// `testrun watch`: the state now, then one line per change, until its stdin closes. `ended`: it
    /// stopped by itself (with its error's message); not called after `endWatch`.
    public func startWatch(state: @escaping @Sendable (TestRunState) -> Void, ended: @escaping @Sendable (String?) -> Void) {
        let p = Process()
        configure(p, "watch")
        let input = Pipe(), out = Pipe()
        Self.closeOnExec(input.fileHandleForWriting, out.fileHandleForReading)
        p.standardInput = input
        p.standardOutput = out
        p.standardError = FileHandle.nullDevice
        lock.lock()
        if stopped { lock.unlock(); return }
        do { try p.run() } catch { lock.unlock(); ended(error.localizedDescription); return }
        watch = (p, input)
        lock.unlock()
        Thread.detachNewThread { [weak self] in
            let r = LineReader(out.fileHandleForReading)
            var why: String?
            while let line = r.next() {
                if let s = TestRunState.parse(line) { state(s) } else if let e = TestRunAction.errorMessage(line) { why = e }
            }
            p.waitUntilExit()
            guard let self else { return }
            self.lock.lock()
            let ours = self.watch?.process === p
            self.lock.unlock()
            if ours { ended(why) }
        }
    }

    /// Closes the watch's stdin (it ends there); one still running 2 s later is terminated.
    public func endWatch() {
        lock.lock()
        let w = watch
        watch = nil
        lock.unlock()
        guard let w else { return }
        try? w.input.fileHandleForWriting.close()
        DispatchQueue.global().asyncAfter(deadline: .now() + 2) { if w.process.isRunning { w.process.terminate() } }
    }

    /// One `testrun ctl METHOD [PARAMS]`: its result line, or the error's message.
    public func ctl(_ call: TestRunCall) async -> CtlResult {
        await Task.detached { [self] () -> CtlResult in
            let p = Process()
            configure(p, "ctl", call.arguments)
            let out = Pipe()
            Self.closeOnExec(out.fileHandleForReading)
            p.standardOutput = out
            p.standardError = FileHandle.nullDevice
            p.standardInput = FileHandle.nullDevice
            do { try p.run() } catch { return .failure("\(call.method): \(error.localizedDescription)") }
            let data = out.fileHandleForReading.readDataToEndOfFile()
            p.waitUntilExit()
            let text = String(decoding: data, as: UTF8.self).split(separator: "\n").last.map(String.init) ?? ""
            if p.terminationStatus == 0 { return .success(text) }
            return .failure(TestRunAction.errorMessage(text) ?? "\(call.method) failed (exit \(p.terminationStatus)).")
        }.value
    }

    /// Ends the watch, closes the hub's stdin (the hub stops its source and exits), waits `timeout`
    /// seconds for it, then terminates it and 2 s later kills it, and removes the directory. Blocking.
    public func stop(timeout: Double) {
        lock.lock()
        stopped = true
        lock.unlock()
        endWatch()
        try? hubIn.fileHandleForWriting.close()
        if hub.processIdentifier != 0 {
            let deadline = Date().addingTimeInterval(timeout)
            while hub.isRunning && Date() < deadline { usleep(50_000) }
            if hub.isRunning {
                hub.terminate()
                let grace = Date().addingTimeInterval(2)
                while hub.isRunning && Date() < grace { usleep(50_000) }
                if hub.isRunning { kill(hub.processIdentifier, SIGKILL) }
            }
        }
        if dir.path.hasPrefix(Self.directoryPrefix) { try? FileManager.default.removeItem(at: dir) }
    }

    private static func closeOnExec(_ handles: FileHandle...) {
        for h in handles { _ = fcntl(h.fileDescriptor, F_SETFD, FD_CLOEXEC) }
    }
}

/// Lines from a pipe, read in chunks (blocking). One thread reads it at a time.
final class LineReader: @unchecked Sendable {
    private let handle: FileHandle
    private var buffer = Data()

    init(_ handle: FileHandle) { self.handle = handle }

    func next() -> String? {
        while true {
            if let i = buffer.firstIndex(of: 0x0A) {
                let line = String(decoding: buffer[buffer.startIndex..<i], as: UTF8.self)
                buffer = Data(buffer[buffer.index(after: i)...])
                return line
            }
            let chunk = handle.availableData
            if chunk.isEmpty {
                guard !buffer.isEmpty else { return nil }
                let rest = String(decoding: buffer, as: UTF8.self)
                buffer = Data()
                return rest
            }
            buffer.append(chunk)
        }
    }
}
#endif
