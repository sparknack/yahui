#if os(macOS)
import Foundation
import Testing
@testable import AppState

/// The Test Run window's gateway processes, against a stand-in gateway script
/// that prints what `yahui-gateway testrun` prints.
@Suite("Test Run processes")
struct TestRunProcessesTests {
    /// `testrun COMMAND --home DIR [METHOD] [PARAMS]`. FAKE_HUB: `silent` (no ready line), `stubborn`
    /// (ignores its stdin's end and SIGTERM). FAKE_WATCH=fail: the watch ends with an error.
    static let script = #"""
    #!/bin/bash
    cmd="$2"; home="$4"
    case "$cmd" in
    hub)
      if [ "$FAKE_HUB" = silent ]; then echo "cannot open the socket" >&2; exit 3; fi
      echo "{\"event\":\"ready\",\"gateway_id\":\"gw-fake\",\"socket\":\"$home/run/hub.sock\",\"version\":\"0\"}"
      if [ "$FAKE_HUB" = stubborn ]; then trap '' TERM; while true; do sleep 0.2; done; fi
      cat > /dev/null
      echo eof > "$MARK"
      ;;
    watch)
      if [ "$FAKE_WATCH" = fail ]; then echo '{"error":{"code":"not_running","message":"source gone"}}'; exit 1; fi
      echo '{"loaded":false,"version":0,"playback_error":null}'
      echo '{"recording":"claude","index":1,"total":3,"version":1}'
      cat > /dev/null
      ;;
    ctl)
      if [ "$5" = fail ]; then echo '{"error":{"code":"invalid","message":"no such method"}}'; exit 1; fi
      echo "{\"method\":\"$5\",\"params\":${6:-null}}"
      ;;
    esac
    """#

    final class Box<T: Sendable>: @unchecked Sendable {
        private let lock = NSLock()
        private var v: T
        init(_ v: T) { self.v = v }
        var value: T { lock.lock(); defer { lock.unlock() }; return v }
        func mutate(_ f: (inout T) -> Void) { lock.lock(); f(&v); lock.unlock() }
    }

    /// The script and a scratch folder (outside the run's directory) for its marker.
    private func gateway() throws -> (script: URL, scratch: URL) {
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("testrun-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
        let script = scratch.appendingPathComponent("gateway")
        try Self.script.write(to: script, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
        return (script, scratch)
    }

    private func until(_ seconds: Double = 5, _ done: () -> Bool) async -> Bool {
        let end = Date().addingTimeInterval(seconds)
        while Date() < end {
            if done() { return true }
            try? await Task.sleep(for: .milliseconds(20))
        }
        return done()
    }

    @Test func aWindowFromOpenToClose() async throws {
        let (script, scratch) = try gateway()
        defer { try? FileManager.default.removeItem(at: scratch) }
        let mark = scratch.appendingPathComponent("hub-ended")
        let dir = try #require(TestRunProcesses.makeDirectory())
        #expect(dir.path.hasPrefix("/private/tmp/ytr-"))
        #expect((dir.path + "/run/source.sock").utf8.count < 104)
        let p = TestRunProcesses(gateway: script, dir: dir, environment: ["PATH": "/usr/bin:/bin", "MARK": mark.path])
        let first = await Task.detached { p.startHub() }.value
        #expect(first.flatMap(TestRunHubLine.init) == .ready(gatewayId: "gw-fake", socket: dir.path + "/run/hub.sock"))
        #expect(p.hubRunning)

        let states = Box<[TestRunState]>([]), ended = Box<[String?]>([])
        p.startWatch { s in states.mutate { $0.append(s) } } ended: { why in ended.mutate { $0.append(why) } }
        #expect(await until { states.value.count == 2 })
        #expect(states.value.map(\.recording) == [nil, "claude"])
        #expect(states.value.last?.index == 1)

        #expect(await p.ctl(TestRunCall("seek", ["index": 3])) == .success(#"{"method":"seek","params":{"index":3}}"#))
        #expect(await p.ctl(TestRunCall("play")) == .success(#"{"method":"play","params":null}"#))
        #expect(await p.ctl(TestRunCall("fail")) == .failure("no such method"))

        let started = Date()
        p.stop(timeout: 5)
        // The hub ended at its stdin's end (it was not killed), well before the timeout.
        #expect((try? String(contentsOf: mark, encoding: .utf8)) == "eof\n")
        #expect(Date().timeIntervalSince(started) < 4)
        #expect(!p.hubRunning)
        #expect(!FileManager.default.fileExists(atPath: dir.path))
        // The watch the window closed is not reported as ended.
        try? await Task.sleep(for: .milliseconds(300))
        #expect(ended.value.isEmpty)
    }

    @Test func aHubWithoutAReadyLineGivesItsStderr() async throws {
        let (script, scratch) = try gateway()
        defer { try? FileManager.default.removeItem(at: scratch) }
        let dir = try #require(TestRunProcesses.makeDirectory())
        let p = TestRunProcesses(gateway: script, dir: dir, environment: ["PATH": "/usr/bin:/bin", "FAKE_HUB": "silent"])
        let first = await Task.detached { p.startHub() }.value
        #expect(first == nil)
        #expect(p.errorText() == "cannot open the socket")
        p.stop(timeout: 1)
        #expect(!FileManager.default.fileExists(atPath: dir.path))
    }

    @Test func aHubThatDoesNotStopIsKilled() async throws {
        let (script, scratch) = try gateway()
        defer { try? FileManager.default.removeItem(at: scratch) }
        let dir = try #require(TestRunProcesses.makeDirectory())
        let p = TestRunProcesses(gateway: script, dir: dir, environment: ["PATH": "/usr/bin:/bin", "FAKE_HUB": "stubborn"])
        let first = await Task.detached { p.startHub() }.value
        #expect(first != nil)
        let started = Date()
        p.stop(timeout: 0.3)
        // Its stdin's end and SIGTERM ignored: killed after the grace.
        #expect(Date().timeIntervalSince(started) >= 2)
        #expect(await until(3) { !p.hubRunning })
        #expect(!FileManager.default.fileExists(atPath: dir.path))
    }

    @Test func aWatchThatEndsByItselfIsReported() async throws {
        let (script, scratch) = try gateway()
        defer { try? FileManager.default.removeItem(at: scratch) }
        let dir = try #require(TestRunProcesses.makeDirectory())
        let p = TestRunProcesses(gateway: script, dir: dir,
                                 environment: ["PATH": "/usr/bin:/bin", "MARK": scratch.appendingPathComponent("m").path, "FAKE_WATCH": "fail"])
        _ = await Task.detached { p.startHub() }.value
        let ended = Box<[String?]>([])
        p.startWatch { _ in } ended: { why in ended.mutate { $0.append(why) } }
        #expect(await until { !ended.value.isEmpty })
        #expect(ended.value == ["source gone"])
        p.stop(timeout: 5)
        #expect(!FileManager.default.fileExists(atPath: dir.path))
    }

    @Test func stopRemovesOnlyItsOwnKindOfDirectory() throws {
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("testrun-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: scratch) }
        TestRunProcesses(gateway: URL(fileURLWithPath: "/usr/bin/false"), dir: scratch, environment: [:]).stop(timeout: 0)
        #expect(FileManager.default.fileExists(atPath: scratch.path))
    }
}
#endif
