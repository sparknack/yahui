#if os(macOS)
import AppKit
import AppState
import Foundation
import Testing
@testable import ChatHost

/// A reader of bodies held by reference that answers when the test says.
@MainActor
private final class EventReader {
    typealias Part = (data: Data, nextOffset: UInt64, eof: Bool)
    private(set) var calls: [String] = []
    private var waiting: [(id: String, cont: CheckedContinuation<Part, Error>)] = []

    var reader: ZeroKitChatController.ContentReader {
        { [unowned self] ref, _, _ in
            self.calls.append(ref.id)
            return try await withCheckedThrowingContinuation { self.waiting.append((ref.id, $0)) }
        }
    }

    func answer(_ id: String, _ text: String) {
        guard let i = waiting.firstIndex(where: { $0.id == id }) else { Issue.record("no read of \(id) waits"); return }
        let data = Data(text.utf8)
        waiting.remove(at: i).cont.resume(returning: (data, UInt64(data.count), true))
    }

    func fail(_ id: String) {
        guard let i = waiting.firstIndex(where: { $0.id == id }) else { Issue.record("no read of \(id) waits"); return }
        waiting.remove(at: i).cont.resume(throwing: CancellationError())
    }
}

/// Retry on a gap answered when the test says.
@MainActor
private final class Rereads {
    private(set) var calls: [String] = []
    private var waiting: [CheckedContinuation<String?, Never>] = []
    var rereader: ZeroKitChatController.Rereader {
        { [unowned self] id in
            self.calls.append(id)
            return await withCheckedContinuation { self.waiting.append($0) }
        }
    }
    func answer(_ json: String?) { waiting.removeFirst().resume(returning: json) }
}

/// Event rows: a command's and a hook's output opened from their row, one task's notices folded into one row with a
/// count, a history gap's Retry, a long recap cut with Show more, a peer message's route and its payload as Markdown or
/// JSON, and a diff held by reference read whole on open.
@Suite("ZeroKit event rows", .serialized)
@MainActor
struct ZeroKitEventRowsTests {
    typealias F = ZeroKitToolViewsTests
    typealias B = ZeroKitContentBodiesTests

    static func item(_ id: String, _ pos: Int, turn: String = "t1", _ fields: String) -> (String, String) {
        (id, #"{"id":"\#(id)","position":"\#(pos)","revision":"2","turn_id":"\#(turn)",\#(fields)}"#)
    }

    static let commandOutput = "Model: example-large\nContext: 12% used\nSession: 4 turns"
    static let command = item("c1", 110, #""kind":"command","name":"/status","exit_code":0,"duration_ms":120,"output":{"text":\#(F.json(commandOutput))}"#)
    static let hookText = "lint: 2 errors\nSources/App/Model.swift:12: unused value"
    static let hook = item("h1", 120, #""kind":"hook","event":"Stop","name":"lint","outcome":"failed","exit_code":1,"output":{"content":\#(B.ref("hook-1", size: hookText.utf8.count, mime: "text/plain")),"preview":"lint: 2 errors"}"#)

    static func notice(_ id: String, _ pos: Int, title: String, state: String) -> (String, String) {
        item(id, pos, #""kind":"task_notice","task_id":"task-1","title":\#(F.json(title)),"state":"\#(state)","summary":"Index the docs""#)
    }
    static let notices = [notice("n1", 110, title: "Indexing started", state: "running"),
                          notice("n2", 120, title: "Waiting on the build", state: "waiting_background"),
                          notice("n3", 130, title: "Indexing finished", state: "completed")]

    static let gap = item("g1", 110, #""kind":"gap","reason":"unreadable","records":3,"bytes":2048,"retryable":true"#)
    static let reread = #"{"available":["agent.reread"]}"#

    static let recapText = (1...9).map { "Step \($0) of the work went on while you were away, and the agent wrote it down." }.joined(separator: " ")
    static let recap = item("r1", 110, #""kind":"recap","body":{"text":\#(F.json(recapText))}"#)
    static let shortRecap = item("r2", 110, #""kind":"recap","body":{"text":"Tests pass."}"#)
    static let refRecapText = "The cache now loads once.\nThe tests pass."
    static let refRecap = item("r3", 110, #""kind":"recap","body":{"content":\#(B.ref("recap-1", size: refRecapText.utf8.count, mime: "text/plain")),"preview":"The cache now"}"#)

    static let markdownPayload = "## Findings\n\n- The **cache** misses on a cold start\n- `load()` runs twice"
    static let peerMarkdown = item("p1", 110, #""kind":"peer_message","from":"lead-agent","to":"reviewer-agent","message_type":"handback","state":"held","body":{"text":\#(F.json(markdownPayload))}"#)
    static let jsonPayload = #"{"status":"ok","files":["a.swift","b.swift"]}"#
    static let peerJSON = item("p2", 110, #""kind":"peer_message","from":"reviewer-agent","to":"lead-agent","message_type":"report","state":"delivered","body":{"text":\#(F.json(jsonPayload))}"#)

    static let diffText = "@@ -1,3 +1,3 @@\n let a = 1\n-let b = 2\n+let b = 3\n let c = 4"
    static let diff = F.tool("d1", 110, name: "Edit", kind: "edit", summary: "Sources/App/Model.swift",
                             display: #"{"type":"diff","files":[{"path":"/Users/example/project/Sources/App/Model.swift","op":"modify","added":1,"removed":1,"diff":{"content":\#(B.ref("diff-1", size: diffText.utf8.count, mime: "text/x-diff")),"preview":"@@ -1,3 +1,3 @@\n let a = 1"}}]}"#)

    // MARK: Commands and hooks

    /// A command's row says its name and its output's first line and opens to the output as a card with its facts
    /// and Copy output; a hook's output held by reference is read when its row opens, Retry after a failed read.
    /// Before: one line, no way in, a referenced output shown as its preview only.
    @Test func commandAndHookRowsOpenToTheirOutput() async throws {
        for mode in F.modes {
            let reads = EventReader()
            let f = try F.Fixture(items: [Self.command, Self.hook], light: mode.light, width: mode.width)
            f.controller.contentReader = reads.reader
            f.controller.showHooks = true
            var hits = try f.settle(shot: "event-command-closed-\(mode.name)")
            let closed = f.height("c1") ?? 0
            #expect(F.hit(hits, "ev:c1")?.label == "/status", "\(mode.name)")
            #expect((F.hit(hits, "ev:c1")?.rectPt.height ?? 0) >= 26, "\(mode.name): as tall as a tool row's header")
            #expect(f.lines("c1").isEmpty)
            await B.spin()
            #expect(reads.calls.isEmpty, "\(mode.name): a closed row reads nothing")

            f.click("ev:c1")
            f.click("ev:h1")
            hits = try f.settle()
            await B.spin()
            #expect(reads.calls == ["hook-1"], "\(mode.name): opening the hook reads its output")
            reads.fail("hook-1")
            await B.spin()
            hits = try f.settle(shot: "event-command-open-\(mode.name)")
            #expect((f.height("c1") ?? 0) > closed + 60, "\(mode.name)")
            #expect(f.lines("c1").map(\.text) == Self.commandOutput.components(separatedBy: "\n"), "\(mode.name)")
            #expect(F.hit(hits, "copy:tool:c1:ev0")?.label == "Copy output")
            #expect(F.hit(hits, "content-retry:h1:ev0")?.label == "Retry", "\(mode.name): a failed read offers Retry")
            f.expectLaidOut("\(mode.name) open, failed")

            f.click("content-retry:h1:ev0")
            await B.spin()
            reads.answer("hook-1", Self.hookText)
            await B.spin()
            hits = try f.settle()
            #expect(f.lines("h1").map(\.text) == Self.hookText.components(separatedBy: "\n"), "\(mode.name)")
            f.expectLaidOut("\(mode.name) hook read")

            NSPasteboard.yahui.clearContents()
            f.click("copy:tool:c1:ev0")
            #expect(NSPasteboard.yahui.string(forType: .string) == Self.commandOutput, "\(mode.name): copy gives the output as it is")

            f.click("ev:c1")
            _ = try f.settle()
            #expect(abs((f.height("c1") ?? 0) - closed) < 0.5, "\(mode.name): closed again")
        }
    }

    // MARK: Task notices

    /// Notices of one task next to each other are one row: the latest and how many there are, opening to the earlier
    /// ones in their order; the row keeps the first notice's id. Before: three rows.
    @Test func oneTasksNoticesFoldIntoOneRow() throws {
        for mode in F.modes {
            let f = try F.Fixture(items: Self.notices, light: mode.light, width: mode.width, prompts: false)
            var hits = try f.settle(shot: "event-notices-closed-\(mode.name)")
            let ids = f.controller.rowsOnScreenForTesting().map(\.id)
            #expect(ids.contains("n1") && !ids.contains("n2") && !ids.contains("n3"), "\(mode.name): \(ids)")
            #expect(F.hit(hits, "ev:n1")?.label == "Indexing finished", "\(mode.name): the latest notice")
            let closed = f.height("n1") ?? 0

            f.click("ev:n1")
            hits = try f.settle(shot: "event-notices-open-\(mode.name)")
            #expect(f.lines("n1").map(\.text) == ["Indexing started", "Waiting on the build"], "\(mode.name): the earlier ones")
            #expect((f.height("n1") ?? 0) > closed + 40)
            #expect(F.hit(hits, "ev:n1")?.isSelected == true)
            f.expectLaidOut("\(mode.name) open")
        }
    }

    // MARK: Gaps

    /// A gap the source can read again offers Retry: Loading while it is asked, the reason and Retry again when it
    /// recovered nothing, Loading until the reset once it recovered; none without the capability. Before: one line.
    @Test func aHistoryGapOffersRetry() async throws {
        for mode in F.modes {
            let rereads = Rereads()
            let f = try F.Fixture(items: [Self.gap], light: mode.light, width: mode.width, capabilities: Self.reread)
            f.controller.showUnrenderable = true
            f.controller.rereader = rereads.rereader
            var hits = try f.settle(shot: "event-gap-\(mode.name)")
            let h = f.height("g1") ?? 0
            #expect(F.hit(hits, "gap-retry:g1")?.label == "Retry", "\(mode.name)")
            f.expectLaidOut("\(mode.name) gap")

            f.click("gap-retry:g1")
            await B.spin()
            hits = try f.settle()
            #expect(rereads.calls == ["g1"] && F.hit(hits, "gap-retry:g1") == nil, "\(mode.name): Loading while asked")
            rereads.answer(#"{"outcome":"not_recovered","reason":"still_unreadable","generation":"g1"}"#)
            await B.spin()
            hits = try f.settle(shot: "event-gap-failed-\(mode.name)")
            #expect(F.hit(hits, "gap-retry:g1")?.label == "Retry", "\(mode.name): Retry again")
            #expect(abs((f.height("g1") ?? 0) - h) < 0.5)
            f.expectLaidOut("\(mode.name) not recovered")

            f.click("gap-retry:g1")
            await B.spin()
            rereads.answer(#"{"outcome":"recovered","generation":"g2"}"#)
            await B.spin()
            hits = try f.settle()
            #expect(rereads.calls.count == 2 && F.hit(hits, "gap-retry:g1") == nil, "\(mode.name): Loading until the reset")

            let plain = try F.Fixture(items: [Self.gap], light: mode.light, width: mode.width)
            plain.controller.showUnrenderable = true
            #expect(F.hit(try plain.settle(), "gap-retry:g1") == nil, "\(mode.name): no Retry without agent.reread")
        }
    }

    // MARK: Recaps

    /// A long recap shows three lines and "Show more", "Show less" after it opens; a short one has neither; one held by
    /// reference is read when drawn. Before: one cut line.
    @Test func aLongRecapIsCutWithShowMore() async throws {
        for mode in F.modes {
            let reads = EventReader()
            let f = try F.Fixture(items: [Self.recap, Self.shortRecap, Self.refRecap], light: mode.light, width: mode.width, height: 1200)
            f.controller.contentReader = reads.reader
            var hits = try f.settle(shot: "event-recap-cut-\(mode.name)")
            let cut = f.height("r1") ?? 0
            #expect(f.lines("r1").count == 3, "\(mode.name)")
            #expect(F.hit(hits, "ev:r1")?.label == "Show more")
            #expect(F.hit(hits, "ev:r2") == nil && f.lines("r2").map(\.text) == ["Tests pass."], "\(mode.name)")
            f.expectLaidOut("\(mode.name) cut")

            f.click("ev:r1")
            hits = try f.settle(shot: "event-recap-whole-\(mode.name)")
            #expect(f.lines("r1").count > 3 && (f.height("r1") ?? 0) > cut + 15, "\(mode.name)")
            #expect(f.lines("r1").map(\.text).joined(separator: " ").replacingOccurrences(of: "  ", with: " ")
                        .trimmingCharacters(in: .whitespaces).hasSuffix("wrote it down."), "\(mode.name)")
            #expect(F.hit(hits, "ev:r1")?.label == "Show less")
            f.expectLaidOut("\(mode.name) whole")

            await B.spin()
            #expect(reads.calls == ["recap-1"], "\(mode.name): a recap held by reference is read when drawn")
            reads.answer("recap-1", Self.refRecapText)
            await B.spin()
            _ = try f.settle()
            #expect(f.lines("r3").map(\.text) == Self.refRecapText.components(separatedBy: "\n"), "\(mode.name)")
            f.expectLaidOut("\(mode.name) read")
        }
    }

    // MARK: Side questions

    static func raw(_ id: String, _ pos: Int, _ fields: String) -> (String, String) {
        (id, #"{"id":"\#(id)","position":"\#(pos)","revision":"2",\#(fields)}"#)
    }
    static func text(_ s: String) -> String { #"[{"type":"text","body":{"text":\#(F.json(s))}}]"# }
    static let asideLong = (1...8).map { "Point \($0): the cache is keyed by the runtime epoch, so a restart drops it." }.joined(separator: " ")
        + "\n\n- `pages.go` reads it\n- `cache.go` holds it"
    static let asideRefText = "The keys move with the epoch."
    /// Asides between two answers of a turn, after its reply, after the next prompt and last: with question and answer,
    /// the answer only, running without an answer, a long answer, an answer held by reference.
    static let asides: [(String, String)] = [
        raw("u1", 100, #""turn_id":"t1","kind":"user_message","blocks":\#(text("Tidy the cache."))"#),
        raw("a1", 110, #""turn_id":"t1","kind":"assistant_message","phase":"answer","blocks":\#(text("One choice first."))"#),
        raw("q1", 120, #""kind":"side_question","state":"completed","question":{"text":"Where does the cache live?"},"answer":{"text":"In `cache.go`, behind **one** lock."}"#),
        raw("a2", 130, #""turn_id":"t1","kind":"assistant_message","phase":"answer","final":true,"blocks":\#(text("Kept one lock."))"#),
        raw("q2", 140, #""kind":"side_question","state":"completed","answer":{"text":"It runs on the main branch."}"#),
        raw("u2", 150, #""turn_id":"t2","kind":"user_message","blocks":\#(text("Now the keys."))"#),
        raw("q3", 160, #""kind":"side_question","state":"running","question":{"text":"And the old keys?"}"#),
        raw("q4", 170, #""kind":"side_question","state":"completed","question":{"text":"Why one lock?"},"answer":{"text":\#(F.json(asideLong))}"#),
        raw("q5", 180, #""kind":"side_question","state":"completed","question":{"text":"Where do the keys go?"},"answer":{"content":\#(B.ref("aside-1", size: asideRefText.utf8.count, mime: "text/markdown")),"preview":"The keys"}"#),
    ]

    /// The words of a side question's state: "Answering…" while it runs, "No answer" when it failed, none otherwise;
    /// the answer a Markdown document. Before: an unknown kind, drawn as an "Item" line.
    @Test func aSideQuestionReadsItsFields() {
        let ev = ZeroKitChatTimeline.sideQuestionEvent(["state": "running", "question": ["text": " Why? "]])
        #expect(ev.badge == "Aside" && ev.aside?.question == "Why?" && ev.aside?.answer == nil && ev.aside?.stateWord == "Answering…")
        #expect(ZeroKitChatTimeline.sideQuestionEvent(["state": "failed"]).aside?.stateWord == "No answer")
        let done = ZeroKitChatTimeline.sideQuestionEvent(["state": "unknown", "answer": ["text": "**Yes**"]])
        #expect(done.aside?.stateWord == nil && done.aside?.answer?.markdown == "**Yes**" && done.aside?.question == nil && done.isCard)
        #expect(ZeroKitChatTimeline.displayClass(kind: "side_question", visibility: nil) == .plain)
    }

    /// A side question is a block of its own where it sits (between two answers of a turn, after the reply, after
    /// the next prompt, last): the question's words, the answer's Markdown wrapped in the pane and drawn whole, an
    /// answer held by reference read when drawn; nothing to press; its words selectable and copied as they read.
    /// Before: one "Item" line with the kind's name.
    @Test func aSideQuestionIsABlockOfItsOwn() async throws {
        for mode in F.modes {
            let reads = EventReader()
            let f = try F.Fixture(items: Self.asides, light: mode.light, width: mode.width, height: 1800, prompts: false)
            f.controller.contentReader = reads.reader
            let hits = try f.settle(shot: "event-aside-\(mode.name)")
            let ids = f.controller.rowsOnScreenForTesting().map(\.id)
            for (a, b) in [("u1", "q1"), ("q1", "a2"), ("a2", "q2"), ("q2", "u2"), ("u2", "q3"), ("q3", "q4"), ("q4", "q5")] {
                #expect((ids.firstIndex(of: a) ?? .max) < (ids.firstIndex(of: b) ?? -1), "\(mode.name): \(a) before \(b) in \(ids)")
            }
            #expect(f.lines("q1").first?.text == "Where does the cache live?", "\(mode.name)")
            #expect(f.lines("q1").dropFirst().map(\.text).joined(separator: " ").contains("cache.go"), "\(mode.name): the answer's words")
            #expect(f.lines("q2").map(\.text) == ["It runs on the main branch."], "\(mode.name): the answer only")
            #expect(f.lines("q3").map(\.text) == ["And the old keys?"], "\(mode.name): running, no answer yet")
            #expect((f.height("q4") ?? 0) > (f.height("q1") ?? 0) + 60, "\(mode.name): the long answer drawn whole")
            for l in ["q1", "q4"].flatMap({ f.lines($0) }) { #expect(l.rectPt.maxX <= mode.width, "\(mode.name): \(l.text) inside the pane") }
            #expect(!hits.contains { h in ["q1", "q2", "q3", "q4"].contains { h.id.hasSuffix($0) } }, "\(mode.name): nothing to press")
            f.expectLaidOut("\(mode.name) drawn")
            let q4 = f.lines("q4")
            if let first = q4.first, let last = q4.last {
                let copied = try f.copy(from: first, to: last)
                // The drag ends where the last line measures in one font; its code span is wider, so its last word stays out.
                #expect(copied?.hasPrefix("Why one lock?\nPoint 1:") == true && copied?.contains("pages.go reads it\ncache.go holds") == true,
                        "\(mode.name): \(copied ?? "nil")")
            }

            await B.spin()
            #expect(reads.calls == ["aside-1"], "\(mode.name): an answer held by reference is read when drawn")
            reads.answer("aside-1", Self.asideRefText)
            await B.spin()
            _ = try f.settle(shot: "event-aside-read-\(mode.name)")
            #expect(f.lines("q5").map(\.text) == ["Where do the keys go?", Self.asideRefText], "\(mode.name)")
            f.expectLaidOut("\(mode.name) read")
        }
    }

    // MARK: Peer messages

    /// A peer message's row shows its route, type and state and opens to its fields and its payload: Markdown drawn
    /// as the chat's blocks, JSON as highlighted code, each with Copy payload. Before: "From X", no way in.
    @Test func peerMessagesShowTheRouteAndOpenToThePayload() throws {
        for mode in F.modes {
            let f = try F.Fixture(items: [Self.peerMarkdown, Self.peerJSON], light: mode.light, width: mode.width, height: 1200)
            var hits = try f.settle(shot: "event-peer-closed-\(mode.name)")
            #expect(F.hit(hits, "ev:p1")?.label == "lead-agent → reviewer-agent", "\(mode.name)")
            let closed = f.height("p1") ?? 0

            f.click("ev:p1")
            f.click("ev:p2")
            hits = try f.settle(shot: "event-peer-open-\(mode.name)")
            let md = f.lines("p1").map(\.text)
            #expect(Array(md.prefix(4)) == ["handback", "lead-agent", "reviewer-agent", "held"], "\(mode.name): \(md)")
            #expect(md.contains("Findings") && md.contains { $0.contains("cache") && !$0.contains("**") }, "\(mode.name): \(md)")
            #expect(F.hit(hits, "copy:tool:p1:ev1")?.label == "Copy payload")
            #expect((f.height("p1") ?? 0) > closed + 100)
            let js = f.lines("p2").map(\.text)
            #expect(js.contains { $0.contains(#""status""#) } && js.contains { $0.contains("a.swift") }, "\(mode.name): \(js)")
            f.expectLaidOut("\(mode.name) open")

            NSPasteboard.yahui.clearContents()
            f.click("copy:tool:p1:ev1")
            #expect(NSPasteboard.yahui.string(forType: .string) == Self.markdownPayload)
        }
    }

    // MARK: Diffs by reference

    /// A diff held by reference is read whole when its row opens and then drawn as any diff; before that its
    /// preview, Loading, and Retry after a failed read. Before: the preview's rows only.
    @Test func aDiffByReferenceIsReadWholeOnOpen() async throws {
        for mode in F.modes {
            let reads = EventReader()
            let f = try F.Fixture(items: [Self.diff], light: mode.light, width: mode.width)
            f.controller.contentReader = reads.reader
            f.click("tool:d1")
            _ = try f.settle()
            await B.spin()
            #expect(reads.calls == ["diff-1"], "\(mode.name)")
            #expect(f.lines("d1").map(\.text) == ["@@ -1,3 +1,3 @@", "let a = 1"], "\(mode.name): the preview while loading")
            f.expectLaidOut("\(mode.name) loading")
            reads.fail("diff-1")
            await B.spin()
            var hits = try f.settle()
            #expect(F.hit(hits, "content-retry:d1:diff0")?.label == "Retry", "\(mode.name)")
            f.expectLaidOut("\(mode.name) failed")

            f.click("content-retry:d1:diff0")
            await B.spin()
            reads.answer("diff-1", Self.diffText)
            await B.spin()
            hits = try f.settle(shot: "event-diff-read-\(mode.name)")
            #expect(f.lines("d1").map(\.text) == ["@@ -1,3 +1,3 @@", "let a = 1", "let b = 2", "let b = 3", "let c = 4"], "\(mode.name)")
            #expect(F.hit(hits, "content-retry:d1:diff0") == nil)
            f.expectLaidOut("\(mode.name) read")
        }
    }
}
#endif
