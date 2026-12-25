#if os(macOS)
import AppKit
import AppState
import DesignSystem
import Foundation
import SwiftUI
import Testing
import ZeroKitMac
@testable import ChatHost

/// A request card: why it is answered only in the terminal, what holds still while its answer is on its way, where
/// the keyboard goes, and the message box's lines while an input method composes.
@Suite("Request card", .serialized)
@MainActor
struct ZeroKitRequestCardTests {
    typealias Form = ZeroKitRequestForm
    typealias Reply = (receipt: String, reason: String?, message: String?, commandId: String?)

    // MARK: A. Answered in the terminal: words, never the code

    /// Every reason code the protocol lists, as `Tests/chat/request-reasons.json` holds them.
    static func reasons() throws -> [String: [String]] {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("chat/request-reasons.json")
        let o = try #require(try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
        return o.compactMapValues { $0 as? [String] }
    }

    static func expectWords(_ why: (text: String, terminal: Bool)?, _ code: String, terminal: Bool) {
        guard let why else { Issue.record("\(code): answered here"); return }
        #expect(!why.text.contains("_") && why.text != code && why.text.contains(" "), "\(code) drawn as \(why.text)")
        #expect(why.terminal == terminal, "\(code): Open Terminal \(why.terminal ? "offered" : "not offered")")
    }

    @Test func everyReasonIsWordedAndTheTerminalOneOffersTheTerminal() throws {
        let codes = try Self.reasons()
        let details = try #require(codes["answer_in_terminal"]), unavailable = try #require(codes["unavailable"])
        #expect(details.contains("multiple_questions") && unavailable.contains("input_busy"))
        let q = #""questions":[{"id":"q1","text":"Which?","options":[{"id":"a","label":"A"}]},{"id":"q2","text":"When?","options":[{"id":"b","label":"B"}]}],"options":[]"#
        let reqs = details.map { #"{"id":"d-\#($0)","kind":"question","unavailable":"answer_in_terminal","unavailable_detail":"\#($0)",\#(q)}"# }
            + unavailable.map { #"{"id":"u-\#($0)","kind":"question","unavailable":"\#($0)",\#(q)}"# }
        let c = ZeroKitRequestFormTests.chat(reqs)
        let none = ZeroKitChatTimeline.CapabilitiesState()
        for d in details {
            let r = try ZeroKitRequestFormTests.request(c, "d-\(d)")
            Self.expectWords(Form.readReason(r, capabilities: none, agentName: "The agent"), d, terminal: true)
        }
        #expect(Form.readReason(try ZeroKitRequestFormTests.request(c, "d-multiple_questions"), capabilities: none, agentName: "Codex")?.text
                == "Answer in the terminal: Codex asks these one at a time there")
        let open = ZeroKitRequestFormTests.chat([#"{"id":"r","kind":"question",\#(q)}"#])
        let r = try ZeroKitRequestFormTests.request(open, "r")
        for u in unavailable {
            let terminal = u != "view_only" && u != "unreachable"
            Self.expectWords(Form.readReason(try ZeroKitRequestFormTests.request(c, "u-\(u)"), capabilities: none, agentName: "The agent"), u,
                             terminal: terminal)
            var caps = ZeroKitChatTimeline.CapabilitiesState()
            caps.unavailable["request.answer"] = u
            Self.expectWords(Form.readReason(r, capabilities: caps, agentName: "The agent"), u, terminal: terminal)
        }
    }

    // MARK: C. A request the agent dropped

    /// The card's height in the Mac dock (640 wide) and in the touch dock (390 wide, a form that wants a sheet drawn
    /// as the dock draws it).
    static func dockHeights(_ c: ZeroKitChatController) throws -> (mac: CGFloat, touch: CGFloat) {
        let theme = Theme.system(for: .light)
        let dock = ZeroKitRequestDockView(requests: c.requests, theme: theme, preferences: AppPreferences(storage: MemoryStorage()),
                                          autoFocus: false, onLeave: {}).padding(16)
        return (try ZeroKitRequestCardPictureTests.shot(dock, width: 640, .light, nil),
                try ZeroKitRequestCardPictureTests.shot(ZeroKitRequestCardPictureTests.touchCard(c, theme: theme, compact: true), width: 390, .light, nil))
    }

    /// A lapsed request's card draws its sentence (the card grows by its lines, on the Mac and on the touch dock);
    /// Dismiss sits in Submit's row on the Mac (no row of its own), and on the touch dock's card of several questions
    /// (whose form opens in a sheet) it is pressed from the dock: a row of buttons under the question. A request the
    /// agent holds draws neither.
    @Test func aLapsedCardSaysWhyAndOffersDismiss() throws {
        let dropDismiss = { (j: String) in j.replacingOccurrences(of: #",{"id":"dismiss","label":"Dismiss","kind":"dismiss"}"#, with: "") }
        for n in [1, 2] {
            let lapsed = ZeroKitRequestFormTests.chat([ZeroKitRequestFormTests.lapsed(n)])
            let held = ZeroKitRequestFormTests.chat([ZeroKitRequestFormTests.lapsed(n, code: nil)])
            let noButton = ZeroKitRequestFormTests.chat([dropDismiss(ZeroKitRequestFormTests.lapsed(n))])
            #expect(ZeroKitRequestSubject.shows(try ZeroKitRequestFormTests.request(lapsed, "rq_1"), lapsed.requests, plan: true))
            #expect(!ZeroKitRequestSubject.shows(try ZeroKitRequestFormTests.request(held, "rq_1"), held.requests, plan: true))
            let l = try Self.dockHeights(lapsed), h = try Self.dockHeights(held), b = try Self.dockHeights(noButton)
            #expect(l.mac - h.mac > 12 && l.mac - h.mac < 40, "\(n), Mac: the sentence's line, Dismiss beside Submit (\(h.mac) → \(l.mac))")
            #expect(l.mac == b.mac, "\(n), Mac: Dismiss takes no row of its own")
            #expect(l.touch - h.touch > 12, "\(n), touch: the sentence (\(h.touch) → \(l.touch))")
            if n > 1 { #expect(l.touch - b.touch > 30, "touch dock: Dismiss under the question, beside Answer (\(b.touch) → \(l.touch))") }
            let r = try ZeroKitRequestFormTests.request(lapsed, "rq_1")
            #expect(Form.foot(r, lapsed.requests.mode(r)).map(\.id) == ["dismiss"], "the buttons beside Submit")
            #expect(Form.wantsSheet(r, lapsed.requests.mode(r)) == (n > 1))
        }
    }

    /// Dismiss, with nothing chosen, sends its option alone; on its way the card shows it as any answer: in place of
    /// the control pressed, the form held.
    @Test func dismissSendsItsOptionAloneAndIsOnItsWayInPlace() async throws {
        let c = ZeroKitRequestFormTests.chat([ZeroKitRequestFormTests.lapsed(2)])
        let held = Held()
        var sent: [Form.Answer] = []
        c.requests.send = { a in sent.append(a); return await withCheckedContinuation { held.reply = $0 } }
        let r = try ZeroKitRequestFormTests.request(c, "rq_1")
        let before = try Self.heights(c, "rq_1")
        c.requests.press(r, try #require(Form.dismissOptions(r).first))
        await ZeroKitRequestFormTests.until { held.reply != nil }
        #expect(sent == [Form.Answer(requestId: "rq_1", optionId: "dismiss")])
        #expect(sent.first?.answers.isEmpty == true && sent.first?.text == nil)
        #expect(c.requests.sending(r) == .option("dismiss") && c.requests.busy)
        #expect(c.requests.status(r) == .answering("Answering · Dismiss…"))
        #expect(try Self.heights(c, "rq_1") == before, "the card keeps its height")
        held.reply?.resume(returning: ("delivered", nil, nil, "cmd-1"))
        await ZeroKitRequestFormTests.until { c.requests.inflight?.delivered == true }
        c.applyPush(.apply(headerJSON: #"{"live":{"requests":[]}}"#, upserts: [], removed: []))
        #expect(c.requests.inflight == nil && c.requests.pending.isEmpty, "put away, the card leaves")
    }

    // MARK: D. An answer changes the card once

    /// Holds an answer's receipt until the test gives it.
    final class Held: @unchecked Sendable {
        var reply: CheckedContinuation<Reply, Never>?
    }

    /// The card's height in the Mac dock (640 wide) and as the touch form (360 wide).
    static func heights(_ c: ZeroKitChatController, _ id: String) throws -> [CGFloat] {
        let theme = Theme.system(for: .light)
        let r = try ZeroKitRequestFormTests.request(c, id)
        let dock = ZeroKitRequestDockView(requests: c.requests, theme: theme, preferences: AppPreferences(storage: MemoryStorage()),
                                          autoFocus: false, onLeave: {}).padding(16)
        let touch = ZeroKitRequestControls(request: r, requests: c.requests, theme: theme, metrics: ZeroKitRequestMetrics(touch: true))
        return [try ZeroKitRequestCardPictureTests.shot(dock, width: 640, .light, nil),
                try ZeroKitRequestCardPictureTests.shot(touch, width: 360, .light, nil)]
    }

    static func caps(gate: String?) -> String {
        guard let gate else { return #"{"available":["request.answer","prompt.submit"],"unavailable":{}}"# }
        return #"{"available":[],"unavailable":{"request.answer":"input_busy","prompt.submit":"input_busy"},"gate_command":"\#(gate)"}"#
    }

    /// From the click until the card leaves: the form, the height (Mac dock and touch form) and the message box's
    /// line stay as they were at the click, through the gate of an unknown command, the request leaving and coming
    /// back, the receipt, and the gate naming the answer's own command.
    func answerHoldsTheCard(_ json: String, _ id: String, kind: String, prepare: (ZeroKitChatController, Form.Request) -> Void,
                            click: (ZeroKitChatController, Form.Request) -> Void) async throws {
        let c = ZeroKitRequestFormTests.chat([json])
        c.requests.confirmWait = 60
        let held = Held()
        c.requests.send = { _ in await withCheckedContinuation { held.reply = $0 } }
        let box = ComposerState(mode: "send", canSend: true)
        c.applyPush(.composer(box))
        prepare(c, try ZeroKitRequestFormTests.request(c, id))
        let mode = c.requests.mode(try ZeroKitRequestFormTests.request(c, id))
        let before = try Self.heights(c, id)
        click(c, try ZeroKitRequestFormTests.request(c, id))
        await ZeroKitRequestFormTests.until { held.reply != nil }
        try #require(c.requests.inflight != nil, "\(kind): the answer is on its way")
        func expectHeld(_ step: String) throws {
            let r = try ZeroKitRequestFormTests.request(c, id)
            #expect(c.requests.mode(r) == mode, "\(kind), \(step): the form")
            #expect(try Self.heights(c, id) == before, "\(kind), \(step): the height")
            #expect(c.requests.line(c.timeline.composer) == box, "\(kind), \(step): the message box's line")
        }
        try expectHeld("at the click")
        c.applyPush(.apply(headerJSON: #"{"capabilities":"# + Self.caps(gate: "cmd-x") + "}", upserts: [], removed: []))
        c.applyPush(.composer(ComposerState(mode: "send", canSend: false, sendReason: "input_busy")))
        try expectHeld("the gate of a command not known yet")
        c.applyPush(.apply(headerJSON: #"{"live":{"requests":[]}}"#, upserts: [], removed: []))
        c.applyPush(.apply(headerJSON: #"{"live":{"requests":["# + json + "]}}", upserts: [], removed: []))
        try expectHeld("the request read again")
        held.reply?.resume(returning: ("delivered", nil, nil, "cmd-1"))
        await ZeroKitRequestFormTests.until { c.requests.inflight?.delivered == true }
        try expectHeld("at the receipt")
        c.applyPush(.apply(headerJSON: #"{"capabilities":"# + Self.caps(gate: "cmd-1") + "}", upserts: [], removed: []))
        try expectHeld("the gate of its own command")
        c.applyPush(.apply(headerJSON: #"{"live":{"requests":[]}}"#, upserts: [], removed: []))
        #expect(c.requests.inflight == nil, "\(kind): answered, the card leaves")
    }

    @Test func anAnswerChangesTheCardOnce() async throws {
        let first: (ZeroKitChatController, Form.Request) -> Void = { c, r in c.requests.press(r, r.options[0]) }
        try await answerHoldsTheCard(ZeroKitRequestFormTests.permission, "r1", kind: "permission", prepare: { _, _ in }, click: first)
        try await answerHoldsTheCard(ZeroKitRequestFormTests.text, "r2", kind: "one question",
                                     prepare: { c, _ in c.requests.edit("r2") { $0.choice = "c1" } },
                                     click: { c, r in c.requests.submit(r) })
        try await answerHoldsTheCard(ZeroKitRequestFormTests.text, "r2", kind: "one question, typed",
                                     prepare: { c, _ in c.requests.edit("r2") { $0.choice = "c2"; $0.texts["c2"] = "release" } },
                                     click: { c, r in c.requests.submit(r) })
        try await answerHoldsTheCard(ZeroKitRequestFormTests.questions, "r3", kind: "questions",
                                     prepare: { c, r in c.requests.edit("r3") { d in
                                         Form.toggle(r.questions[0], "a", &d); Form.toggle(r.questions[1], "now", &d)
                                     } },
                                     click: { c, r in c.requests.submit(r) })
        try await answerHoldsTheCard(ZeroKitRequestFormTests.plan, "r4", kind: "plan", prepare: { _, _ in }, click: first)
        try await answerHoldsTheCard(ZeroKitRequestFormTests.plan, "r4", kind: "plan, typed",
                                     prepare: { c, r in c.requests.edit("r4") { $0.typing = "p2"; $0.texts["p2"] = "Split step 2" } },
                                     click: { c, r in c.requests.press(r, r.options[1]) })
    }

    /// The typed answer of one question is its own row: picking it adds no row.
    @Test func pickingTheTypedAnswerAddsNoRow() throws {
        let c = ZeroKitRequestFormTests.chat([ZeroKitRequestFormTests.text])
        c.requests.edit("r2") { $0.choice = "c1" }
        let one = try Self.heights(c, "r2")
        c.requests.edit("r2") { $0.choice = "c2" }
        #expect(try Self.heights(c, "r2") == one, "Other picked")
        c.requests.edit("r2") { $0.texts["c2"] = "release" }
        #expect(try Self.heights(c, "r2") == one, "Other typed")
    }

    // MARK: F. Some answers taken: the rest stay on the card

    final class Sent: @unchecked Sendable { var answers: [Form.Answer] = [] }

    static let partQuestions = [
        #"{"id":"c/q1","header":"Scope","text":"Which part goes first?","options":[{"id":"a","label":"Parser"},{"id":"b","label":"Planner"}]}"#,
        #"{"id":"c/q2","header":"Tests","text":"Which tests should run?","multi_select":true,"allows_text":true,"options":[{"id":"u","label":"Unit"},{"id":"i","label":"Integration"}]}"#,
        #"{"id":"c/q3","header":"Notes","text":"Anything else to know?","allows_text":true,"options":[]}"#,
        #"{"id":"c/q4","header":"Branch","text":"Where does it land?","allows_text":true,"options":[{"id":"m","label":"main"},{"id":"r","label":"release"}]}"#,
    ]

    /// One request of the questions from `first` on, as the live state carries it while they are left.
    static func partRequest(from first: Int) -> String {
        #"{"id":"c/ask","kind":"question","answer_by":"questions","types_text":true,"questions":["#
            + partQuestions[first...].joined(separator: ",")
            + #"],"options":[{"id":"submit","label":"Submit answers","kind":"submit"}]}"#
    }

    /// Four questions answered from the card; the agent took some of the answers and refused the rest
    /// (`partly_answered`), and the request comes back under its id with the questions left. What was chosen and
    /// typed for them stays, the card is answered here again, and its line says why. Then once more with one question
    /// left.
    @Test func aPartlyAnsweredCardKeepsTheRest() async throws {
        let c = ZeroKitRequestFormTests.chat([Self.partRequest(from: 0)])
        c.applyPush(.apply(headerJSON: #"{"conversation":{"agent":{"kind":"codex","name":"Codex"}}}"#, upserts: [], removed: []))
        let sent = Sent()
        c.requests.send = { a in sent.answers.append(a); return ("refused", "partly_answered", nil, nil) }
        let all = try ZeroKitRequestFormTests.request(c, "c/ask")
        try #require(all.questions.count == 4)
        c.requests.edit("c/ask") { d in
            Form.toggle(all.questions[0], "b", &d)
            Form.toggle(all.questions[1], "u", &d); Form.toggle(all.questions[1], "i", &d)
            Form.setOther(all.questions[2], "Keep the old index for a day", &d)
            Form.setOther(all.questions[3], "after the nightly run", &d)
        }
        let entries = all.questions.map { Form.answer(all, $0, c.requests.draft("c/ask")) }
        #expect(entries.allSatisfy { $0 != nil }, "an entry for every question")
        let words = "Codex took some of the answers. Answer the rest."

        func answerAndTakeSome(_ r: Form.Request, leaving first: Int, _ step: String) async throws {
            let before = sent.answers.count
            c.requests.submit(r)
            await ZeroKitRequestFormTests.until { sent.answers.count > before && c.requests.inflight == nil && c.requests.status(r) != nil }
            #expect(sent.answers.count == before + 1, "\(step): the answer went")
            #expect(sent.answers.last?.answers.map(\.questionId) == r.questions.map(\.id), "\(step): every question's entry went")
            c.applyPush(.apply(headerJSON: #"{"live":{"requests":["# + Self.partRequest(from: first) + "]}}", upserts: [], removed: []))
            let left = try ZeroKitRequestFormTests.request(c, "c/ask")
            #expect(left.questions.map(\.id) == Self.partQuestions[first...].indices.map { "c/q\($0 + 1)" }, "\(step): the questions left")
            let d = c.requests.draft("c/ask")
            for q in left.questions {
                let i = try #require(all.questions.firstIndex { $0.id == q.id })
                #expect(Form.answer(left, q, d) == entries[i], "\(step): \(q.id)'s entry kept")
            }
            #expect(c.requests.mode(left) == .questions, "\(step): answered here")
            #expect(Form.canSubmit(left, c.requests.mode(left), d), "\(step): Submit sends what is left")
            #expect(c.requests.status(left) == .refused(words), "\(step): the line says why")
            #expect(c.requests.inflight == nil && !c.requests.busy, "\(step): nothing on its way")
            for a in [ColorScheme.light, .dark] {
                let s = a == .light ? "light" : "dark"
                try ZeroKitRequestCardPictureTests.shot(ZeroKitRequestCardPictureTests.touchCard(c, theme: Theme.system(for: a))
                    .padding(.vertical, 12), width: 390, a, "touch-partly-answered-\(left.questions.count)-\(s)")
            }
        }
        try await answerAndTakeSome(all, leaving: 2, "two left")
        try await answerAndTakeSome(try ZeroKitRequestFormTests.request(c, "c/ask"), leaving: 3, "one left")
    }

    // MARK: G. The request as it was at the click, while the answer is on its way

    /// The four questions with an entry each, answered from the card; the answer held on its way.
    func fourAnswered() async throws -> (ZeroKitChatController, Held, Form.Request, [QuestionAnswerValue?], [CGFloat]) {
        let c = ZeroKitRequestFormTests.chat([Self.partRequest(from: 0)])
        c.applyPush(.apply(headerJSON: #"{"conversation":{"agent":{"kind":"codex","name":"Codex"}}}"#, upserts: [], removed: []))
        c.requests.confirmWait = 60
        let held = Held()
        c.requests.send = { _ in await withCheckedContinuation { held.reply = $0 } }
        let all = try ZeroKitRequestFormTests.request(c, "c/ask")
        c.requests.edit("c/ask") { d in
            Form.toggle(all.questions[0], "b", &d)
            Form.toggle(all.questions[1], "u", &d)
            Form.setOther(all.questions[2], "Keep the old index for a day", &d)
            Form.toggle(all.questions[3], "m", &d)
        }
        let entries = all.questions.map { Form.answer(all, $0, c.requests.draft("c/ask")) }
        let before = try Self.heights(c, "c/ask")
        c.requests.submit(all)
        await ZeroKitRequestFormTests.until { held.reply != nil }
        try #require(c.requests.inflight != nil, "the answer is on its way")
        return (c, held, all, entries, before)
    }

    /// While the answer is on its way the agent takes the questions one at a time, and the live state carries the
    /// request under its id with three, two, then one question, and the gate its answer holds: the card draws the
    /// four as they were at the click, at the same height, with their entries, and nothing in it can be pressed.
    /// The request leaves: the card leaves.
    @Test func theCardHoldsTheRequestAsAtTheClick() async throws {
        let (c, held, all, entries, before) = try await fourAnswered()
        for first in 1...3 {
            c.applyPush(.apply(headerJSON: #"{"capabilities":"# + Self.caps(gate: nil) + #","live":{"requests":["#
                               + Self.partRequest(from: first) + "]}}", upserts: [], removed: []))
            if first == 2 {
                c.applyPush(.apply(headerJSON: #"{"capabilities":"# + Self.caps(gate: "cmd-x") + "}", upserts: [], removed: []))
            }
            let step = "\(4 - first) left"
            let r = try ZeroKitRequestFormTests.request(c, "c/ask")
            #expect(r.questions.map(\.id) == all.questions.map(\.id), "\(step): the rows as at the click")
            #expect(try Self.heights(c, "c/ask") == before, "\(step): the height")
            #expect(r.questions.map { Form.answer(r, $0, c.requests.draft("c/ask")) } == entries, "\(step): the entries")
            #expect(c.requests.mode(r) == .questions && c.requests.busy && c.requests.sending(r) == .submit,
                    "\(step): nothing to press, the answer on its way in Submit's place")
        }
        c.applyPush(.apply(headerJSON: #"{"live":{"requests":[]}}"#, upserts: [], removed: []))
        #expect(c.requests.pending.isEmpty, "the request left: the card leaves")
        held.reply?.resume(returning: ("delivered", nil, nil, "cmd-1"))
        await ZeroKitRequestFormTests.until { c.requests.inflight == nil }
        #expect(c.requests.inflight == nil && c.requests.pending.isEmpty)
    }

    /// The agent took two answers and refused the rest (`partly_answered`): with the result the card draws the
    /// request as it is now, the two questions left with their entries, answered here again.
    @Test func aRefusedAnswerGivesTheCardTheQuestionsLeft() async throws {
        let (c, held, _, entries, _) = try await fourAnswered()
        for first in 1...2 {
            c.applyPush(.apply(headerJSON: #"{"live":{"requests":["# + Self.partRequest(from: first) + "]}}", upserts: [], removed: []))
            #expect(try ZeroKitRequestFormTests.request(c, "c/ask").questions.count == 4, "on its way: as at the click")
        }
        held.reply?.resume(returning: ("refused", "partly_answered", nil, nil))
        await ZeroKitRequestFormTests.until { c.requests.inflight == nil }
        let left = try ZeroKitRequestFormTests.request(c, "c/ask")
        #expect(left.questions.map(\.id) == ["c/q3", "c/q4"], "the two left")
        let d = c.requests.draft("c/ask")
        #expect(left.questions.map { Form.answer(left, $0, d) } == Array(entries[2...]), "their entries kept")
        #expect(c.requests.mode(left) == .questions && !c.requests.busy && Form.canSubmit(left, .questions, d), "answered here again")
        #expect(c.requests.status(left) == .refused("Codex took some of the answers. Answer the rest."))
    }

    // MARK: H. The card's height follows its content

    /// `n` questions of two choices each, answered together.
    static func manyQuestions(_ n: Int) -> String {
        let qs = (1...n).map { i in
            #"{"id":"q\#(i)","header":"Step \#(i)","text":"Which way for step \#(i)?","options":[{"id":"a","label":"The short way"},{"id":"b","label":"The long way"}]}"#
        }
        return #"{"id":"m","kind":"question","answer_by":"questions","questions":["# + qs.joined(separator: ",")
            + #"],"options":[{"id":"submit","label":"Submit answers","kind":"submit"}]}"#
    }

    /// In a pane of 1000 pt the dock takes at most half: the card of one, two or four questions is as tall as its
    /// content (each question adds its whole height); the card of twelve is as tall as the half, and its questions
    /// scroll inside it.
    @Test func theCardIsAsTallAsItsContentUpToHalfThePane() throws {
        let pane: CGFloat = 1000, cap = pane * DesignTokens.Scale.requestDockPaneShare
        var heights: [Int: CGFloat] = [:]
        for n in [1, 2, 4, 12] {
            let c = ZeroKitRequestFormTests.chat([Self.manyQuestions(n)])
            func dock(_ max: CGFloat, _ a: ColorScheme, _ name: String?) throws -> CGFloat {
                let theme = Theme.system(for: a)
                return try ZeroKitRequestCardPictureTests.shot(
                    ZeroKitRequestDockView(requests: c.requests, theme: theme, preferences: AppPreferences(storage: MemoryStorage()),
                                           autoFocus: false, onLeave: {}, maxHeight: max).padding(16),
                    width: 640, a, name)
            }
            let free = try dock(.infinity, .light, nil) - 32
            let capped = try dock(cap, .light, "mac-height-\(n)-light") - 32
            heights[n] = capped
            _ = try dock(cap, .dark, "mac-height-\(n)-dark")
            if n < 12 {
                #expect(free <= cap, "\(n): fits in half the pane")
                #expect(capped == free, "\(n): as tall as its content, nothing scrolls")
            } else {
                #expect(free > cap, "\(n): more than half the pane")
                #expect(capped <= cap && capped > cap - 1, "\(n): half the pane, its questions scroll")
            }
            for a in [ColorScheme.light, .dark] {
                let s = a == .light ? "light" : "dark"
                try ZeroKitRequestCardPictureTests.shot(
                    ZeroKitRequestCardPictureTests.touchCard(c, theme: Theme.system(for: a), maxHeight: 760 * DesignTokens.Scale.requestDockPaneShare)
                        .padding(.vertical, 12), width: 390, a, "touch-height-\(n)-\(s)")
            }
        }
        let one = heights[1]!, step = heights[2]! - one
        #expect(abs(heights[4]! - (one + 3 * step)) < 1, "four questions: the whole height of each, nothing scrolls")
    }

    // MARK: B. Where the keyboard goes

    final class Plate: NSView { override var acceptsFirstResponder: Bool { true } }

    /// The pane's activation gives the message box the keyboard only when nothing of the pane holds it: a text field
    /// in the pane and a card holding its keys keep it; a field outside the pane does not. The end of what held it
    /// gives it to the box.
    @Test func thePaneKeepsTheKeyboardWhereItWent() throws {
        let c = ZeroKitRequestFormTests.chat([ZeroKitRequestFormTests.permission])
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 900, height: 500), styleMask: [.titled], backing: .buffered, defer: false)
        let plate = Plate(frame: NSRect(x: 0, y: 0, width: 900, height: 500))
        window.contentView = plate
        let canvas = try ZeroKitCanvasView(frame: NSRect(x: 0, y: 200, width: 600, height: 300))
        plate.addSubview(canvas)
        c.canvasView = canvas
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 600, height: 80))
        let box = NSTextView(frame: scroll.bounds)
        scroll.documentView = box
        plate.addSubview(scroll)
        c.composerTextView = box
        let inner = NSTextField(frame: NSRect(x: 20, y: 120, width: 300, height: 24))
        let outer = NSTextField(frame: NSRect(x: 650, y: 120, width: 200, height: 24))
        plate.addSubview(inner)
        plate.addSubview(outer)
        func editing(_ f: NSTextField) -> Bool { (window.firstResponder as? NSText)?.delegate === f }

        #expect(window.makeFirstResponder(inner) && editing(inner))
        c.restoreFocusIfOutsidePane()
        #expect(editing(inner), "a field of the pane keeps the keyboard")
        c.focusComposerIfLost()
        #expect(editing(inner))
        #expect(window.makeFirstResponder(outer) && editing(outer))
        c.restoreFocusIfOutsidePane()
        #expect(window.firstResponder === box, "a field outside the pane gives it up")

        c.requests.keyboardCard = "r1"
        #expect(window.makeFirstResponder(plate))
        c.restoreFocusIfOutsidePane()
        c.focusComposerIfLost()
        #expect(window.firstResponder === plate, "the card holds its keys")
        c.requests.keyboardCard = nil
        c.focusComposerIfLost()
        #expect(window.firstResponder === box, "the card let them go")
        #expect(window.makeFirstResponder(nil))
        c.focusComposerIfLost()
        #expect(window.firstResponder === box, "nothing held the keyboard")
        c.canvasView = nil
    }

    /// The message box and the conversation are a pane's keyboard views: another pane the focus moved to (a terminal, a
    /// chat page) takes the keyboard from them, as from another pane's terminal.
    @Test func theBoxAndTheConversationHoldAPanesKeyboard() throws {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 900, height: 500), styleMask: [.titled], backing: .buffered, defer: false)
        let canvas = try ZeroKitCanvasView(frame: NSRect(x: 0, y: 100, width: 400, height: 400))
        let box = ZeroKitComposerTextView.ZeroKitInputTextView(frame: NSRect(x: 0, y: 0, width: 400, height: 80))
        let other = Plate(frame: NSRect(x: 450, y: 0, width: 450, height: 500))
        for v: NSView in [canvas, box, other] { window.contentView?.addSubview(v) }
        for v: NSView in [box, canvas] {
            #expect(window.makeFirstResponder(v))
            #expect(KeyboardHandoff.holder(of: window, for: other) == .otherPane, "\(type(of: v))")
        }
    }

    // MARK: E. The message box while an input method composes

    @MainActor @Observable final class Box {
        var text = ""
        var height: CGFloat = 22
        var cursor = 0
        var pass = 0
    }

    struct BoxHost: View {
        @Bindable var box: Box
        var body: some View {
            let _ = box.pass
            // A colour made again in each pass, as the pane's body does.
            ZeroKitComposerTextView(
                text: $box.text, measuredHeight: $box.height, cursorUTF16Offset: $box.cursor,
                textColor: NSColor(srgbRed: 0.1, green: 0.1, blue: 0.12, alpha: 1), placeholderColor: .secondaryLabelColor,
                accentColor: .controlAccentColor, isDisabled: false, canAttach: false, hasPopup: false, hasMenu: false,
                hasActiveFind: false, controller: nil, onActivatePane: {}, onMovePopupSelection: { _ in }, onAcceptPopup: {},
                onCancelPopup: {}, onAttachFileURLs: { _ in }, onAttachImageData: { _, _, _ in }, onRequestFindBar: {},
                onStepFindMatch: { _ in }, onHistoryText: { _ in }, onSubmit: {})
            .frame(width: 320, height: max(22, box.height))
        }
    }

    static func find<T: NSView>(_ type: T.Type, in v: NSView) -> T? {
        if let t = v as? T { return t }
        for s in v.subviews { if let t = find(type, in: s) { return t } }
        return nil
    }

    /// Each character's font and its advance to the next one on its line, but for the `skip` characters after
    /// `head` (the marked text): the head's by offset from the start (negative), the tail's by offset from the end.
    static func tail(_ tv: NSTextView, head: Int = 6, skip: Int) -> [Int: String] {
        guard let lm = tv.layoutManager, let tc = tv.textContainer, let ts = tv.textStorage else { return [:] }
        lm.ensureLayout(for: tc)
        let n = ts.length
        var out: [Int: String] = [:]
        for i in 0..<(n - 1) where i < head - 1 || i >= head + skip {
            let g = lm.glyphIndexForCharacter(at: i), h = lm.glyphIndexForCharacter(at: i + 1)
            guard lm.lineFragmentRect(forGlyphAt: g, effectiveRange: nil) == lm.lineFragmentRect(forGlyphAt: h, effectiveRange: nil) else { continue }
            let font = (ts.attribute(.font, at: i, effectiveRange: nil) as? NSFont).map { "\($0.fontName) \($0.pointSize)" } ?? "-"
            let advance = lm.location(forGlyphAt: h).x - lm.location(forGlyphAt: g).x
            out[i < head ? -1 - i : n - i] = "\(font) \(String(format: "%.2f", advance))"
        }
        return out
    }

    /// What differs between two tails, on the characters both lay out on one line with the next.
    static func moved(_ a: [Int: String], _ b: [Int: String]) -> [String] {
        a.keys.sorted().compactMap { k in b[k].flatMap { $0 == a[k] ? nil : "-\(k): \(a[k]!) → \($0)" } }
    }

    static func settle(_ host: NSView) async {
        for _ in 0..<4 {
            try? await Task.sleep(for: .milliseconds(30))
            host.layoutSubtreeIfNeeded()
        }
    }

    /// Composing a syllable in the first line leaves the text after it as it was: the same fonts, the same space
    /// between its Chinese and Latin runs, on every pass of the box's view while the syllable is marked, and after
    /// it is committed.
    @Test func composingLeavesTheRestOfTheTextInPlace() async throws {
        let box = Box()
        let host = NSHostingView(rootView: BoxHost(box: box))
        host.frame = NSRect(x: 0, y: 0, width: 320, height: 200)
        let window = NSWindow(contentRect: host.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = host
        await Self.settle(host)
        let tv = try #require(Self.find(ZeroKitComposerTextView.ZeroKitInputTextView.self, in: host))
        #expect(window.makeFirstResponder(tv))
        let text = "说明：2. parser 规则在 release 分支之后合并，nightly 测试通过 3 次以后再发布；planner 的 index 交换要保留旧的一天，executor 只在 main 上跑 benchmark，跑之前先 warm up 两分钟，结果写进 notes 里。"
        tv.insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0))
        await Self.settle(host)
        let lines = Int(((tv.layoutManager?.usedRect(for: tv.textContainer!).height ?? 0) / 16).rounded())
        #expect(lines >= 4, "the text wraps over several lines")
        let before = Self.tail(tv, skip: 0)
        #expect(before.count > 60)
        tv.setSelectedRange(NSRange(location: 6, length: 0))
        for marked in ["w", "we", "wen"] {
            tv.setMarkedText(marked, selectedRange: NSRange(location: marked.count, length: 0),
                             replacementRange: NSRange(location: NSNotFound, length: 0))
            // The input method's own edit, laid out before the box's view takes the change, then after.
            let first = Self.moved(before, Self.tail(tv, skip: marked.count))
            #expect(first.isEmpty, "composing \(marked), its own edit: \(first.count) moved, \(first.prefix(4))")
            box.pass += 1
            await Self.settle(host)
            #expect(tv.hasMarkedText())
            let moved = Self.moved(before, Self.tail(tv, skip: marked.count))
            #expect(moved.isEmpty, "composing \(marked): \(moved.count) moved, \(moved.prefix(4))")
        }
        tv.insertText("问", replacementRange: NSRange(location: NSNotFound, length: 0))
        box.pass += 1
        await Self.settle(host)
        let moved = Self.moved(before, Self.tail(tv, skip: 1))
        #expect(moved.isEmpty, "committed: \(moved.count) moved, \(moved.prefix(4))")
    }
}

/// A request card as it is drawn: the four-question card, Mac and touch, written to `YAHUI_REQUEST_SHOTS_DIR`.
@Suite("Request card pictures", .serialized)
@MainActor
struct ZeroKitRequestCardPictureTests {
    typealias Form = ZeroKitRequestForm

    static let fourQuestions = #"{"id":"r5","kind":"question","answer_by":"questions","types_text":true,"questions":[{"id":"q1","header":"Scope","text":"Which part goes first?","options":[{"id":"a","label":"Parser"},{"id":"b","label":"Planner"},{"id":"c","label":"Executor"}]},{"id":"q2","header":"Tests","text":"Which tests should run?","multi_select":true,"options":[{"id":"u","label":"Unit"},{"id":"i","label":"Integration"},{"id":"e","label":"End to end"},{"id":"p","label":"Performance"}]},{"id":"q3","header":"Branch","text":"Where does it land?","allows_text":true,"options":[{"id":"m","label":"main"},{"id":"r","label":"release"},{"id":"f","label":"A feature branch","description":"Merged after review"}]},{"id":"q4","header":"Notes","text":"Anything else to know?","allows_text":true,"options":[]}],"options":[{"id":"submit","label":"Submit answers","kind":"submit"},{"id":"decline","label":"Chat about this","kind":"decline"}]}"#
    /// The same questions, answered only in the terminal (asked one at a time there).
    static let fourInTerminal = fourQuestions.replacingOccurrences(of: #""answer_by":"questions","#,
                                                                     with: #""unavailable":"answer_in_terminal","unavailable_detail":"multiple_questions","#)

    /// The touch card's stack, as the touch dock draws it at iPhone width (Mac text sizes), at most `maxHeight` tall.
    /// `compact`: a form that wants a sheet is drawn as the dock draws it (what it asks and the button to the sheet);
    /// else its whole form.
    static func touchCard(_ c: ZeroKitChatController, theme: Theme, maxHeight: CGFloat = .infinity, compact: Bool = false) -> some View {
        let m = ZeroKitRequestMetrics(touch: true)
        let r = c.requests.pending[0]
        let summary = compact && Form.wantsSheet(r, c.requests.mode(r))
        return VStack(alignment: .leading, spacing: 10) {
            ZeroKitRequestKicker(request: r, mode: c.requests.mode(r), optionsDrawn: !summary, agentName: c.requests.agentName,
                                 index: 0, total: 1, theme: theme, metrics: m)
            ZeroKitRequestScrollArea {
                VStack(alignment: .leading, spacing: 10) {
                    if ZeroKitRequestSubject.shows(r, c.requests, plan: true) {
                        ZeroKitRequestSubject(request: r, requests: c.requests, theme: theme, metrics: m, messageLines: 3, onOpenPlan: {})
                    }
                    if summary {
                        ZeroKitRequestSummary(request: r, requests: c.requests, theme: theme)
                    } else {
                        ZeroKitRequestControls(request: r, requests: c.requests, theme: theme, metrics: m)
                    }
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.top, 6)
        .padding(.bottom, 14)
        .frame(maxHeight: maxHeight)
        .fixedSize(horizontal: false, vertical: true)
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
        .padding(.horizontal, 10)
    }

    /// `view` laid out at `width` in a window of `appearance`; its height.
    @discardableResult
    static func shot<V: View>(_ view: V, width: CGFloat, _ appearance: ColorScheme, _ name: String?) throws -> CGFloat {
        let theme = Theme.system(for: appearance)
        let host = NSHostingView(rootView: AnyView(view.frame(width: width).environment(\.theme, theme)
            .environment(\.colorScheme, theme.appearance.colorScheme)))
        host.frame = NSRect(x: 0, y: 0, width: width, height: 10)
        host.frame.size.height = host.fittingSize.height
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.appearance = NSAppearance(named: appearance == .dark ? .darkAqua : .aqua)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        if let name {
            let rep = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: rep)
            ZeroKitRequestPictureTests.write(rep.cgImage, name, dark: appearance == .dark)
        }
        return host.bounds.height
    }

    @Test func fourQuestionPictures() async throws {
        for a in [ColorScheme.light, .dark] {
            let s = a == .light ? "light" : "dark"
            let theme = Theme.system(for: a)
            for (json, kind) in [(Self.fourQuestions, "questions"), (Self.fourInTerminal, "terminal")] {
                let c = ZeroKitRequestFormTests.chat([json])
                c.requests.edit("r5") { d in d.chosen["q1"] = ["b"]; d.chosen["q2"] = ["u", "i"] }
                try Self.shot(Self.touchCard(c, theme: theme).padding(.vertical, 12), width: 390, a, "touch-four-\(kind)-\(s)")
                try await ZeroKitRequestPictureTests.dock([json], a, "mac-four-\(kind)-\(s)", after: { c in
                    c.requests.edit("r5") { d in d.chosen["q1"] = ["b"]; d.chosen["q2"] = ["u", "i"] }
                })
            }
        }
    }

    /// A request the agent dropped: one question and four, on the Mac dock and the touch dock (the four as the dock
    /// draws them, and their sheet's form), light and dark; Dismiss on its way.
    @Test func lapsedPictures() async throws {
        let four = Self.fourQuestions.replacingOccurrences(of: #""answer_by":"questions","#, with: #""answer_by":"questions","lapsed":"turn_ended","#)
            .replacingOccurrences(of: #"{"id":"decline","label":"Chat about this","kind":"decline"}"#, with: #"{"id":"dismiss","label":"Dismiss","kind":"dismiss"}"#)
        for a in [ColorScheme.light, .dark] {
            let s = a == .light ? "light" : "dark"
            let theme = Theme.system(for: a)
            for (json, kind) in [(ZeroKitRequestFormTests.lapsed(1), "one"), (four, "four")] {
                let c = ZeroKitRequestFormTests.chat([json]) { $0.applyPush(.apply(headerJSON: #"{"conversation":{"agent":{"name":"Codex"}}}"#, upserts: [], removed: [])) }
                try Self.shot(Self.touchCard(c, theme: theme, compact: true).padding(.vertical, 12), width: 390, a, "touch-lapsed-\(kind)-\(s)")
                try Self.shot(Self.touchCard(c, theme: theme).padding(.vertical, 12), width: 390, a, "touch-lapsed-\(kind)-form-\(s)")
                try await ZeroKitRequestPictureTests.dock([json], a, "mac-lapsed-\(kind)-\(s)")
            }
            try await ZeroKitRequestPictureTests.dock([ZeroKitRequestFormTests.lapsed(2)], a, "mac-lapsed-dismissing-\(s)", after: { c in
                await Self.answering(c) { c, r in c.requests.press(r, Form.dismissOptions(r)[0]) }
            })
            let d = ZeroKitRequestFormTests.chat([four])
            await Self.answering(d) { c, r in c.requests.press(r, Form.dismissOptions(r)[0]) }
            try Self.shot(Self.touchCard(d, theme: theme, compact: true).padding(.vertical, 12), width: 390, a, "touch-lapsed-dismissing-\(s)")
        }
    }

    /// The answer on its way, in place of what sent it.
    static func answering(_ c: ZeroKitChatController, _ click: (ZeroKitChatController, Form.Request) -> Void) async {
        let held = ZeroKitRequestCardTests.Held()
        c.requests.send = { _ in await withCheckedContinuation { held.reply = $0 } }
        click(c, c.requests.pending[0])
        await ZeroKitRequestFormTests.until { c.requests.inflight != nil }
    }

    /// The typed answer as its own row (picked, its text wrapping), and answers on their way.
    @Test func typedAnswerAndAnsweringPictures() async throws {
        let long = "release, after the nightly run is green and the notes are written"
        for a in [ColorScheme.light, .dark] {
            let s = a == .light ? "light" : "dark"
            let theme = Theme.system(for: a)
            let pick: (ZeroKitChatController) async -> Void = { c in c.requests.edit("r2") { $0.choice = "c2"; $0.texts["c2"] = long } }
            try await ZeroKitRequestPictureTests.dock([ZeroKitRequestFormTests.text], a, "mac-other-typed-\(s)", after: pick)
            let t = ZeroKitRequestFormTests.chat([ZeroKitRequestFormTests.text])
            await pick(t)
            try Self.shot(Self.touchCard(t, theme: theme).padding(.vertical, 12), width: 390, a, "touch-other-typed-\(s)")
            let q = ZeroKitRequestFormTests.chat([ZeroKitRequestFormTests.questions])
            q.requests.edit("r3") { d in d.chosen["q1"] = ["a"]; d.chosen["q2"] = ["later"] }
            try Self.shot(Self.touchCard(q, theme: theme).padding(.vertical, 12), width: 390, a, "touch-questions-\(s)")
            await Self.answering(q) { c, r in c.requests.submit(r) }
            try Self.shot(Self.touchCard(q, theme: theme).padding(.vertical, 12), width: 390, a, "touch-questions-answering-\(s)")
            try await ZeroKitRequestPictureTests.dock([ZeroKitRequestFormTests.questions], a, "mac-questions-answering-\(s)", after: { c in
                c.requests.edit("r3") { d in d.chosen["q1"] = ["a"]; d.chosen["q2"] = ["later"] }
                await Self.answering(c) { c, r in c.requests.submit(r) }
            })
            try await ZeroKitRequestPictureTests.dock([ZeroKitRequestFormTests.permission], a, "mac-permission-answering-\(s)", after: { c in
                await Self.answering(c) { c, r in c.requests.press(r, r.options[0]) }
            })
            try await ZeroKitRequestPictureTests.dock([ZeroKitRequestFormTests.text], a, "mac-question-answering-\(s)", after: { c in
                c.requests.edit("r2") { $0.choice = "c1" }
                await Self.answering(c) { c, r in c.requests.submit(r) }
            })
            try await ZeroKitRequestPictureTests.dock([ZeroKitRequestFormTests.text], a, "mac-question-refused-\(s)", after: { c in
                c.requests.edit("r2") { $0.choice = "c1" }
                c.requests.send = { _ in ("refused", "request_changed", nil, nil) }
                await c.requests.perform(.send(Form.Answer(requestId: "r2", optionId: "c1")))
            })
        }
    }
}
#endif
