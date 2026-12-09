import Foundation
import Testing
@testable import AppState

/// The Test Run window's data: what `yahui-gateway testrun` prints and what the window sends back.
@Suite("Test Run")
struct TestRunTests {
    static let catalogJSON = """
    {"sources": [{"page": "matrix-claude", "url": "https://example.com/matrix-claude", "fetched": "2026-12-04"}],
     "agents": [
      {"agent": "claude", "name": "Claude Code", "page": "matrix-claude",
       "recordings": [
        {"id": "claude", "name": "Main conversation", "about": "…", "points": 3,
         "timeline": [{"id": "hello", "kind": "user text", "wait": false, "covers": ["claude-01"]},
                      {"id": "edit", "kind": "permission request", "wait": true, "covers": ["claude-25"]},
                      {"id": "final", "kind": "assistant text", "wait": false, "covers": ["claude-05", "claude-01"]}]},
        {"id": "claude-compact", "name": "Compaction", "about": "…", "points": 1,
         "timeline": [{"id": "compact", "kind": "compaction", "wait": false, "covers": ["claude-30"]}]}],
       "types": [
        {"id": "claude-01", "name": "User text", "yahui": "ok", "yahui_text": "✓", "result": "renders", "note": null,
         "recording": "claude", "point": "hello", "index": 0, "via": null, "needs": []},
        {"id": "claude-25", "name": "Permission request", "yahui": "ok", "yahui_text": "✓", "result": "unsupported", "note": "a card",
         "recording": "claude", "point": "edit", "index": 1, "via": null, "needs": ["hello"]},
        {"id": "claude-40", "name": "Remote session", "yahui": "no", "yahui_text": "✗", "result": "na",
         "note": "never reaches the records", "recording": null, "point": null, "index": null, "via": null, "needs": []},
        {"id": "claude-41", "name": "Plan file", "yahui": "no", "yahui_text": "✗", "result": "not_done", "note": "",
         "recording": null, "point": null, "index": null, "via": null, "needs": []}]},
      {"agent": "pi", "name": "Pi", "page": "matrix-pi", "recordings": [], "types": []}]}
    """

    @Test func catalogMakesTheMenu() throws {
        let catalog = try TestRunCatalog.decode(Data(Self.catalogJSON.utf8))
        let menu = TestRunMenu(catalog)
        #expect(menu.agents.map(\.id) == ["claude", "pi"])
        #expect(menu.agents.map(\.name) == ["Claude Code", "Pi"])
        let claude = menu.agents[0]
        // One whole-conversation entry per recording: from the start, then played.
        #expect(claude.conversations.map(\.title) == ["Main conversation", "Compaction"])
        #expect(claude.conversations.map(\.choice) == [
            TestRunMenu.Choice(recording: "claude", index: 0, play: true),
            TestRunMenu.Choice(recording: "claude-compact", index: 0, play: true)
        ])
        // A type: right after its point, not played.
        #expect(claude.types.map(\.title) == ["User text", "Permission request", "Remote session", "Plan file"])
        #expect(claude.types[0].choice == TestRunMenu.Choice(recording: "claude", index: 1, play: false, type: "claude-01"))
        #expect(claude.types[0].detail == nil)
        #expect(claude.types[1].choice == TestRunMenu.Choice(recording: "claude", index: 2, play: false, type: "claude-25"))
        #expect(claude.types[1].detail == "unsupported")
        // No scenario: disabled, with its result and note.
        #expect(claude.types[2].choice == nil)
        #expect(claude.types[2].detail == "na · never reaches the records")
        #expect(claude.types[3].choice == nil)
        #expect(claude.types[3].detail == "not_done")
        #expect(menu.agents[1].conversations.isEmpty && menu.agents[1].types.isEmpty)
        #expect(Set(claude.types.map(\.id)).count == claude.types.count)
    }

    @Test func actionsMakeCtlCalls() {
        let whole = TestRunMenu.Choice(recording: "claude", index: 0, play: true)
        #expect(TestRunAction.choose(whole).calls.map(\.arguments) == [["load", #"{"index":0,"recording":"claude"}"#], ["play"]])
        let type = TestRunMenu.Choice(recording: "claude", index: 2, type: "claude-25")
        #expect(TestRunAction.choose(type).calls.map(\.arguments) == [["load", #"{"index":2,"recording":"claude"}"#]])
        #expect(TestRunAction.seek(5).calls.map(\.arguments) == [["seek", #"{"index":5}"#]])
        #expect(TestRunAction.speed(0.25).calls.map(\.arguments) == [["speed", #"{"value":0.25}"#]])
        #expect(TestRunAction.speed(16).calls.map(\.arguments) == [["speed", #"{"value":16}"#]])
        #expect(TestRunAction.play.calls.map(\.arguments) == [["play"]])
        #expect(TestRunAction.pause.calls.map(\.arguments) == [["pause"]])
        #expect(TestRunAction.step.calls.map(\.arguments) == [["step"]])
        #expect(TestRunAction.restart.calls.map(\.arguments) == [["restart"]])
        #expect(TestRunAction.back.calls.map(\.arguments) == [["back"]])
        #expect(TestRunAction.take(point: 5, rule: 1).calls.map(\.arguments) == [["take", #"{"index":5,"rule":1}"#]])
        #expect(TestRunAction.speeds.first == 0.25 && TestRunAction.speeds.last == 16)
        #expect(TestRunAction.speeds.map(TestRunAction.speedTitle) == ["0.25×", "0.5×", "1×", "2×", "4×", "8×", "16×"])
    }

    @Test func ctlErrorsGiveTheirMessage() {
        #expect(TestRunAction.errorMessage(#"{"error":{"code":"no_recording","message":"No recording named x"}}"#) == "No recording named x")
        #expect(TestRunAction.errorMessage(#"{"error":{"code":"bad_index"}}"#) == "bad_index")
        #expect(TestRunAction.errorMessage(#"{"index":3}"#) == nil)
        #expect(TestRunAction.errorMessage("not json") == nil)
    }

    static let stateJSON = """
    {"recording":"claude","agent":"claude","name":"Main conversation","index":2,"total":3,"at":"edit",
     "kind":"permission request","covers":["claude-25"],"branch":[],"waiting":true,"hint":"Allow or deny the edit",
     "expects":["answer 0: allow","answer 2: deny"],"dialog":[1,3],"playing":false,"speed":2.0,"generation":4,
     "ended":false,"log":[{"at":"hello","input":"prompt \\"hi\\" + enter","reaction":"moved"},
                          {"at":"edit","input":"key down","reaction":"moved"},
                          {"at":"edit","input":"key up","reaction":"moved"},
                          {"at":"edit","input":"key esc","reaction":"ignored"}],
     "version":17,"loaded":true,"playback_error":null,"pid":4242,
     "timeline":[{"id":"hello","kind":"user text","wait":false,"covers":["claude-01"]},
                 {"id":"edit","kind":"permission request","wait":true,"covers":["claude-25"]},
                 {"id":"final","kind":"assistant text","wait":false,"covers":["claude-05"]}]}
    """

    @Test func stateDecodes() throws {
        let s = try #require(TestRunState.parse(Self.stateJSON.replacingOccurrences(of: "\n", with: "")))
        #expect(s.recording == "claude" && s.agent == "claude" && s.name == "Main conversation")
        #expect(s.index == 2 && s.total == 3)
        #expect(s.at == "edit" && s.kind == "permission request")
        #expect(s.covers == ["claude-25"] && s.branch.isEmpty)
        #expect(s.waiting && s.hint == "Allow or deny the edit")
        #expect(s.expects.count == 2)
        #expect(s.dialog == TestRunState.Dialog(selected: 1, count: 3))
        #expect(!s.playing && s.speed == 2 && !s.ended)
        #expect(s.timeline.map(\.id) == ["hello", "edit", "final"])
        #expect(s.timeline[1].wait && !s.timeline[0].wait)
        #expect(s.position() == "2 / 3 · permission request")
        // While the scrubber is dragged: the point at that position.
        #expect(s.position(at: 3) == "3 / 3 · assistant text")
        #expect(s.position(at: 0) == "0 / 3")
        #expect(s.recentLog().map(\.input) == ["key down", "key up", "key esc"])
        #expect(s.recentLog(1).first == TestRunState.LogEntry(at: "edit", input: "key esc", reaction: "ignored"))
        // A gateway without branches, forks and Step Back.
        #expect(s.fork == nil && s.backTo == nil && s.timeline.allSatisfy(\.branches.isEmpty))
    }

    static let branchJSON = """
    {"recording":"claude","agent":"claude","name":"Main conversation","index":2,"total":3,"at":"edit-denied",
     "kind":"permission denied","branch":["edit-denied"],"waiting":false,"playing":true,"speed":1,"ended":false,
     "fork":{"point":1,"rule":2},"back_to":2,"version":18,"loaded":true,
     "timeline":[{"id":"hello","kind":"user text","wait":false,"covers":[],"branches":[]},
                 {"id":"edit","kind":"permission request","wait":true,"covers":["claude-25"],
                  "branches":[{"rule":2,"note":"deny: the turn stops","match":"answer 3","takes":true},
                              {"rule":3,"note":null,"match":"key esc","takes":true},
                              {"rule":4,"note":"another message","match":"any prompt","takes":false}]},
                 {"id":"final","kind":"assistant text","wait":false,"covers":["claude-05"]}]}
    """

    @Test func branchesAndTheForkDecode() throws {
        let s = try #require(TestRunState.parse(Self.branchJSON.replacingOccurrences(of: "\n", with: "")))
        #expect(s.fork == TestRunFork(point: 1, rule: 2))
        #expect(s.backTo == 2)
        #expect(s.timeline[0].branches.isEmpty && s.timeline[2].branches.isEmpty)
        #expect(s.timeline[1].branches == [
            TestRunBranch(rule: 2, note: "deny: the turn stops", match: "answer 3", takes: true),
            TestRunBranch(rule: 3, note: nil, match: "key esc", takes: true),
            TestRunBranch(rule: 4, note: "another message", match: "any prompt", takes: false)
        ])
        // The label: the note, else the input that takes it.
        #expect(s.timeline[1].branches.map(\.label) == ["deny: the turn stops", "key esc", "another message"])
        // On a branch: the position names it.
        #expect(s.position() == "2 / 3 · edit: deny: the turn stops")
        // A fork hovered: where its click goes.
        #expect(s.position(fork: TestRunFork(point: 1, rule: 3)) == "2 / 3 · edit: key esc")
        // The scrubber dragged: the point there.
        #expect(s.position(at: 3) == "3 / 3 · assistant text")
        // A fork the timeline does not have: the kind, as off a branch.
        var other = s
        other.fork = TestRunFork(point: 0, rule: 9)
        #expect(other.position() == "2 / 3 · permission denied")
    }

    @Test func controlsAndTheirShortcuts() {
        #expect(TestRunControl.allCases == [.stepBack, .step, .playPause])
        // Not ←, → and Space: the composer and the terminals keep those (and ⌘← / ⌘→).
        #expect(TestRunControl.allCases.map(\.chord.display) == ["⌘[", "⌘]", "⌘."])
        var s = TestRunState(recording: "claude", index: 2, total: 3, backTo: 1)
        #expect(s.action(.stepBack) == .back)
        #expect(s.action(.step) == .step)
        #expect(s.action(.playPause) == .play)
        #expect(TestRunControl.allCases.map { $0.title(s) } == ["Step Back", "Step", "Play"])
        s.playing = true
        #expect(s.action(.playPause) == .pause && TestRunControl.playPause.title(s) == "Pause")
        // At the start: no Step Back.
        let start = TestRunState(recording: "claude", index: 0, total: 3)
        #expect(start.action(.stepBack) == nil && start.action(.step) == .step && start.action(.playPause) == .play)
        // At the end: Step Back only.
        let end = TestRunState(recording: "claude", index: 3, total: 3, ended: true, backTo: 2)
        #expect(end.action(.stepBack) == .back && end.action(.step) == nil && end.action(.playPause) == nil)
        // Nothing loaded (or no state yet): nothing.
        #expect(TestRunControl.allCases.allSatisfy { TestRunState().action($0) == nil })
        #expect(TestRunControl.allCases.map { $0.title(nil) } == ["Step Back", "Step", "Play"])
    }

    /// Points with `branches[i]` branches at point i.
    private func points(_ n: Int, branches: [Int: Int], takes: Bool = true) -> [TestRunPoint] {
        (0..<n).map { i in
            TestRunPoint(id: "p\(i)", kind: "k", wait: branches[i] != nil,
                         branches: (0..<(branches[i] ?? 0)).map { TestRunBranch(rule: $0 + 1, note: "b\($0)", match: "key \($0)", takes: takes) })
        }
    }

    @Test func forksHangFromTheirPointsAndKeepClearOfTheNext() {
        // 129 points on 1000 pt (7.75 pt apart): a point whose neighbour has
        // branches too stacks its own in rows; one with room lays them out to the right.
        let dense = TestRunForks.layout(points(129, branches: [53: 2, 54: 1, 55: 2, 82: 3]), total: 129, width: 1000)
        let x = { (i: Int) in TestRunScrub.x(position: i + 1, width: 1000, total: 129) }
        let c = TestRunForks.cell
        #expect(dense.map(\.fork) == [TestRunFork(point: 53, rule: 1), TestRunFork(point: 53, rule: 2), TestRunFork(point: 54, rule: 1),
                                     TestRunFork(point: 55, rule: 1), TestRunFork(point: 55, rule: 2),
                                     TestRunFork(point: 82, rule: 1), TestRunFork(point: 82, rule: 2), TestRunFork(point: 82, rule: 3)])
        #expect(dense.map(\.row) == [0, 1, 0, 0, 0, 0, 0, 0])
        #expect(dense.map(\.x) == [x(53), x(53), x(54), x(55), x(55) + c, x(82), x(82) + c, x(82) + 2 * c])
        #expect(TestRunForks.rows(dense) == 2)
        // One dot per branch, in the layout's order, at any width (the window's views follow this order).
        #expect(TestRunForks.forks(points(129, branches: [53: 2, 54: 1, 55: 2, 82: 3]), total: 129) == dense.map(\.fork))
        #expect(TestRunForks.forks(points(129, branches: [53: 2, 128: 1]), total: 100) == [TestRunFork(point: 53, rule: 1), TestRunFork(point: 53, rule: 2)])
        // Dots right of their point stay a cell clear of the next point with forks.
        for m in dense where m.column > 0 {
            let next = [53, 54, 55, 82].first { $0 > m.fork.point }.map(x) ?? 1000
            #expect(m.x + c <= next + 0.001, "\(m)")
        }
        // Few points, many branches: rows only where the next point is near.
        let wide = TestRunForks.layout(points(22, branches: [0: 7, 1: 8, 4: 5]), total: 22, width: 990)
        #expect(wide.filter { $0.fork.point == 0 }.map(\.row) == [0, 0, 0, 0, 0, 0, 1])
        #expect(wide.filter { $0.fork.point == 0 }.map(\.x) == [45, 52, 59, 66, 73, 80, 45])
        #expect(wide.filter { $0.fork.point == 1 }.allSatisfy { $0.row == 0 })
        #expect(wide.filter { $0.fork.point == 4 }.map(\.x) == [225, 232, 239, 246, 253])
        #expect(TestRunForks.rows(wide) == 2)
        // Nothing to draw.
        #expect(TestRunForks.layout(points(5, branches: [:]), total: 5, width: 300).isEmpty)
        #expect(TestRunForks.layout(points(5, branches: [1: 2]), total: 5, width: 0).isEmpty)
        // A layout's sizing offers infinity too.
        #expect(TestRunForks.layout(points(5, branches: [1: 2]), total: 5, width: .infinity).isEmpty)
        #expect(TestRunForks.layout([], total: 0, width: 300).isEmpty)
        #expect(TestRunForks.rows([]) == 0)
    }

    @Test func aForkTakesItsBranchOrGoesToItsPoint() throws {
        let s = try #require(TestRunState.parse(Self.branchJSON.replacingOccurrences(of: "\n", with: "")))
        #expect(TestRunForks.action(TestRunFork(point: 1, rule: 2), in: s) == .take(point: 1, rule: 2))
        // A branch that waits for the user's own message: to its point; the message is the user's.
        #expect(TestRunForks.action(TestRunFork(point: 1, rule: 4), in: s) == .seek(2))
        #expect(TestRunForks.action(TestRunFork(point: 1, rule: 9), in: s) == nil)
        #expect(TestRunForks.action(TestRunFork(point: 7, rule: 2), in: s) == nil)
        #expect(TestRunForks.help(TestRunFork(point: 1, rule: 2), in: s) == "edit: deny: the turn stops\nClick to take it (answer 3)")
        #expect(TestRunForks.help(TestRunFork(point: 1, rule: 4), in: s)
                == "edit: another message\nClick to go to edit, then send a message to take it (any prompt)")
        #expect(TestRunForks.help(TestRunFork(point: 1, rule: 9), in: s) == "")
    }

    @Test func stateBeforeAnyLoadAndWithoutOptionalFields() throws {
        // Nothing loaded yet.
        let none = try #require(TestRunState.parse(#"{"loaded":false,"version":0,"playback_error":null}"#))
        #expect(none.recording == nil && none.total == 0 && none.playbackError == nil && none.position() == "0 / 0")
        let s = try #require(TestRunState.parse(#"{"recording":null,"index":0,"total":0,"at":null,"kind":null,"dialog":null,"hint":null,"playing":false,"speed":1,"playback_error":"seek past the end"}"#))
        #expect(s.recording == nil && s.name == nil && s.dialog == nil && s.hint == nil)
        #expect(s.playbackError == "seek past the end")
        #expect(s.timeline.isEmpty && s.log.isEmpty && s.covers.isEmpty)
        #expect(s.position() == "0 / 0")
        // An error line, or one that is no state, gives none.
        #expect(TestRunState.parse(#"{"error":{"code":"x","message":"y"}}"#) == nil)
        #expect(TestRunState.parse("[1,2]") == nil)
        #expect(TestRunState.parse("") == nil)
    }

    @Test func readyLineMakesTheLocalInvite() throws {
        let line = #"{"event":"ready","gateway_id":"gw-test","socket":"/private/tmp/ytr-abc123/run/hub.sock","source_socket":"/private/tmp/ytr-abc123/run/source.sock","version":"0.0.8"}"#
        let ready = try #require(TestRunHubLine(line))
        #expect(ready == .ready(gatewayId: "gw-test", socket: "/private/tmp/ytr-abc123/run/hub.sock"))
        guard case let .ready(id, socket) = ready else { return }
        let invite = try #require(JSONSerialization.jsonObject(with: Data(LocalHubInvite.text(gatewayId: id, socket: socket).utf8)) as? [String: Any])
        // The app's own hub's invite shape (BuiltInHub uses the same function).
        #expect(invite["gateway_id"] as? String == "gw-test")
        #expect(invite["addresses"] as? [String] == ["unix:/private/tmp/ytr-abc123/run/hub.sock"])
        #expect(invite["cert_sha256"] as? String == "")
        #expect(invite["device_id"] as? String == "local-owner")
        #expect(invite["device_key"] as? String == "")
        #expect(invite["permission"] as? String == "control")
        #expect(invite.count == 6)
        // Read-only it is not: the window drives the fake agent through the hub.
        #expect(InvitePermissions.readOnlyGateways(LocalHubInvite.text(gatewayId: id, socket: socket)).isEmpty)
    }

    @Test func hubErrorAndGarbage() {
        #expect(TestRunHubLine(#"{"event":"error","code":"no_recordings","message":"Nothing to play"}"#)
                == .error(code: "no_recordings", message: "Nothing to play"))
        #expect(TestRunHubLine(#"{"event":"error"}"#) == .error(code: "failed", message: ""))
        #expect(TestRunHubLine(#"{"event":"ready","gateway_id":"g"}"#) == nil)
        #expect(TestRunHubLine("starting…") == nil)
        #expect(TestRunHubLine(#"{"event":"stopped"}"#) == nil)
    }

    @Test func keysTheWindowSwallows() {
        let menu: Set<KeyChord> = [
            KeyChord("t", [.command]), KeyChord("n", [.command]), KeyChord("w", [.command]), KeyChord("q", [.command]),
            KeyChord("c", [.command]), KeyChord("v", [.command]), KeyChord("a", [.command]), KeyChord("z", [.command]),
            KeyChord("z", [.shift, .command]), KeyChord("h", [.command]), KeyChord("m", [.command]),
            KeyChord("/", [.option]), KeyChord(.leftArrow, [.option, .command]), KeyChord("w", [.control, .option, .command]),
            KeyChord("1", [.command])
        ]
        // The main shell's commands: swallowed.
        for c in [KeyChord("t", [.command]), KeyChord("n", [.command]), KeyChord("/", [.option]),
                  KeyChord(.leftArrow, [.option, .command]), KeyChord("w", [.control, .option, .command]), KeyChord("1", [.command])] {
            #expect(TestRunKeys.swallows(c, menu: menu), "\(c.display)")
        }
        // Copy, paste, select all, undo, close, quit, hide, minimise: kept.
        for c in [KeyChord("c", [.command]), KeyChord("v", [.command]), KeyChord("a", [.command]), KeyChord("z", [.command]),
                  KeyChord("z", [.shift, .command]), KeyChord("w", [.command]), KeyChord("q", [.command]),
                  KeyChord("h", [.command]), KeyChord("m", [.command])] {
            #expect(!TestRunKeys.swallows(c, menu: menu), "\(c.display)")
        }
        // The Test Run menu's own: kept, whatever else the menu bar holds. None
        // is a key a terminal or the system keeps, nor one of the app's commands.
        for c in TestRunControl.allCases.map(\.chord) {
            #expect(!TestRunKeys.swallows(c, menu: menu.union([c])), "\(c.display)")
            #expect(!c.isTerminalReserved && !c.isSystemReserved && !c.runsBeforeViews, "\(c.display)")
            #expect(!ShortcutCommand.allCases.contains { $0.defaultChord == c || $0.aliases.contains(c) }, "\(c.display)")
        }
        // Not a menu item: the focused view's (text editing, a terminal).
        #expect(!TestRunKeys.swallows(KeyChord(.leftArrow, [.command]), menu: menu))
        #expect(!TestRunKeys.swallows(KeyChord("k", [.command]), menu: menu))
        #expect(!TestRunKeys.swallows(KeyChord("t"), menu: menu))
    }

    @Test func scrubberPositions() {
        #expect(TestRunScrub.position(x: 0, width: 300, total: 10) == 0)
        #expect(TestRunScrub.position(x: 300, width: 300, total: 10) == 10)
        #expect(TestRunScrub.position(x: 44, width: 300, total: 10) == 1)
        #expect(TestRunScrub.position(x: 46, width: 300, total: 10) == 2)
        #expect(TestRunScrub.position(x: -20, width: 300, total: 10) == 0)
        #expect(TestRunScrub.position(x: 900, width: 300, total: 10) == 10)
        #expect(TestRunScrub.position(x: 50, width: 300, total: 0) == 0)
        #expect(TestRunScrub.position(x: 50, width: 0, total: 5) == 0)
        #expect(TestRunScrub.x(position: 5, width: 300, total: 10) == 150)
        #expect(TestRunScrub.x(position: 12, width: 300, total: 10) == 300)
        #expect(TestRunScrub.x(position: 3, width: 300, total: 0) == 0)
        for p in 0...10 { #expect(TestRunScrub.position(x: TestRunScrub.x(position: p, width: 317, total: 10), width: 317, total: 10) == p) }
    }

    @Test func gate() {
        let plain = LaunchConfiguration(arguments: ["YahuiMac"])
        let flagged = LaunchConfiguration(arguments: ["YahuiMac", "--test-run"])
        #expect(!plain.testRun && flagged.testRun)
        #expect(TestRunGate.offered(debug: true, launch: plain, environment: [:]))
        #expect(!TestRunGate.offered(debug: false, launch: plain, environment: [:]))
        #expect(TestRunGate.offered(debug: false, launch: flagged, environment: [:]))
        #expect(TestRunGate.offered(debug: false, launch: plain, environment: ["YAHUI_TEST_RUN": "1"]))
        #expect(!TestRunGate.offered(debug: false, launch: plain, environment: ["YAHUI_TEST_RUN": "0"]))
    }
}
