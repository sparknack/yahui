#if os(macOS)
import AppKit
import AppState
import CoreGraphics
import DesignSystem
import Foundation
import Testing
@testable import ChatHost
import ZeroKitCore
import ZeroKitMac

/// A conversation with a constructed header and items.
private final class LiveConversation: ConversationHandle, @unchecked Sendable {
    private let lock = NSLock()
    private var headerValue: ConversationHeaderValue
    private let itemsById: [String: String]
    private let order: [String]

    init(header: ConversationHeaderValue, items: [(String, String)]) {
        headerValue = header
        order = items.map(\.0)
        itemsById = Dictionary(uniqueKeysWithValues: items)
    }

    func setLive(_ live: String?) { lock.withLock { headerValue.liveJSON = live; headerValue.revision = UUID().uuidString } }
    func next() async -> ConversationSignal? { nil }
    func header() -> ConversationHeaderValue? { lock.withLock { headerValue } }
    func itemStamps() -> [String: ItemStampValue] {
        Dictionary(uniqueKeysWithValues: order.map { ($0, ItemStampValue(revision: "2", head: false)) })
    }
    func items(ids: [String]) -> [String] { ids.compactMap { itemsById[$0] } }
    func loadEarlier(limit: UInt32?) async throws -> Int { 0 }
    func loadItems(ids: [String], runs: [String], head: Bool, since: String?) async throws -> Int { 0 }
    func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws -> ContentChunkValue {
        ContentChunkValue(data: Data(), nextOffset: 0, eof: true, size: 0)
    }
    func outbox() -> [OutboxEntryValue] { [] }
    func sendPrompt(_ text: String) async throws -> SentValue { SentValue(commandId: "c1", receipt: "delivered") }
    func sendPrompt(_ text: String, attachments: [String], force: Bool) async throws -> SentValue { try await sendPrompt(text) }
    func stop() async throws -> SentValue { SentValue(commandId: "s1", receipt: "delivered") }
    func steer() async throws -> SentValue { SentValue(commandId: "st1", receipt: "delivered") }
    func answer(requestId: String, optionId: String, text: String?, answers: [QuestionAnswerValue]) async throws -> SentValue {
        SentValue(commandId: "a1", receipt: "delivered")
    }
    func check(commandId: String) async throws {}
    func resolve(commandId: String) async throws {}
    func dismiss(commandId: String) {}
    func close() {}
}

/// The live rows over the message box: the goal, the schedules, the plan and the tasks, their words, their hit
/// regions and what each control does, opened and replaced as the live state changes.
@Suite("ZeroKit live rows", .serialized)
@MainActor
struct ZeroKitLiveRowsTests {
    static func iso(_ offset: TimeInterval) -> String { ISO8601DateFormatter().string(from: Date().addingTimeInterval(offset)) }

    static func goal(_ status: String, objective: String = "Ship the release notes", setAt: String = "2026-01-01T10:00:00Z") -> String {
        #"{"status":"\#(status)","objective":"\#(objective)","tokens_used":40210,"token_budget":200000,"time_used_s":725,"set_at":"\#(setAt)"}"#
    }
    static let schedulesThree = #"[{"id":"s2","kind":"cron","label":"Nightly report","next_at":"\#(iso(7200))","recurring":true,"expression":"0 2 * * *"},{"id":"s1","kind":"wakeup","label":"Check the build","next_at":"\#(iso(900))","recurring":false},{"id":"s3","kind":"cron","expression":"*/30 * * * *","recurring":true}]"#
    static let plan = #"{"kind":"todo","entries":[{"content":"Read the notes","status":"completed"},{"content":"Fix the links","status":"in_progress","active_form":"Fixing the links"},{"content":"Run the checks","status":"pending"}]}"#
    /// A running sub-agent (launched by the call i3), a finished background shell beneath it, a finished one at the top.
    static let tasks = #"[{"id":"t1","kind":"subagent","state":"running","title":"Docs review","launched_by":"i3","child_conversation":"c-child","started_at":"\#(iso(-65))","progress":{"tool_calls":4,"tokens":5200,"current":"Reading the guide"}},{"id":"t2","kind":"background_shell","state":"completed","title":"npm test","parent_task_id":"t3","started_at":"2026-01-01T10:00:00Z","duration_ms":4200},{"id":"t3","kind":"subagent","state":"completed","title":"Link check","started_at":"2026-01-01T09:00:00Z","duration_ms":61000}]"#

    static func live(goal: String? = nil, schedules: String? = nil, plan: String? = nil, tasks: String? = nil) -> String {
        var parts = [#""activity":{"state":"idle"}"#]
        if let goal { parts.append(#""goal":\#(goal)"#) }
        if let schedules { parts.append(#""schedules":\#(schedules)"#) }
        if let plan { parts.append(#""plan":\#(plan)"#) }
        if let tasks { parts.append(#""tasks":\#(tasks)"#) }
        return "{" + parts.joined(separator: ",") + "}"
    }

    @MainActor
    final class Fixture {
        let model = AppModel(storage: MemoryStorage())
        let controller: ZeroKitChatController
        let canvas: ZeroKitCanvasView
        fileprivate let conversation: LiveConversation
        let session: ChatSession
        let viewport: CGSize
        private var now = 10.0

        init(light: Bool = true, width: CGFloat = 760, height: CGFloat = 620, live: String) throws {
            viewport = CGSize(width: width, height: height)
            var items: [(String, String)] = [
                ("i1", #"{"id":"i1","position":"100","revision":"2","turn_id":"t1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Review the docs and check the links"}}]}"#),
                ("w:r1", #"{"id":"w:r1","position":"200","revision":"2","turn_id":"t1","kind":"work","last_position":"300","tool_calls":1}"#),
                ("i3", #"{"id":"i3","position":"300","revision":"2","turn_id":"t1","kind":"tool_call","call_id":"c3","name":"Agent","tool_kind":"other","state":"succeeded","summary":"Docs review"}"#),
            ]
            for i in 0..<10 {
                let kind = i % 2 == 0 ? "assistant_message" : "user_message"
                items.append(("m\(i)", #"{"id":"m\#(i)","position":"\#(400 + i)","revision":"2","turn_id":"t\#(2 + i / 2)","kind":"\#(kind)","blocks":[{"type":"text","body":{"text":"Message \#(i): the notes are up to date and the build passes."}}]}"#))
            }
            let header = ConversationHeaderValue(conversationId: "c1", agentKind: "example", agentName: "Example", generation: "g1", revision: "2",
                                                 title: "Session", infoJSON: #"{"title":"Session","cwd":"/Users/example/project"}"#,
                                                 liveJSON: live, capabilitiesJSON: #"{"available":["prompt.submit"]}"#)
            conversation = LiveConversation(header: header, items: items)
            session = ChatSession(machineId: "m1", conversationId: "c1", handle: conversation)
            controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: model)
            controller.theme = Theme.system(for: light ? .light : .dark)
            canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
            canvas.isLightMode = light
            canvas.controller = controller
            controller.canvasView = canvas
            controller.contentInsetBottom = 90
            session.refresh()
            controller.attach(session: session, launchJSON: nil)
            canvas.layoutSubtreeIfNeeded()
            _ = try settle()
        }

        @discardableResult
        func settle(shot: String? = nil) throws -> [HitRegion] {
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            for _ in 0..<90 {
                _ = controller.step(dt: 1.0 / 60.0, viewportPt: viewport, now: now)
                now += 1.0 / 60.0
            }
            let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            if let shot { save(snap.image, name: shot) }
            return snap.scene.hitRegions
        }

        /// One frame drawn with nothing stepped (right after a click: where a motion starts).
        @discardableResult
        func frame(shot: String? = nil) throws -> [HitRegion] {
            let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            if let shot { save(snap.image, name: shot) }
            return snap.scene.hitRegions
        }

        /// `n` ticks of the canvas's loop at 60 Hz: a step, and a frame drawn when the step is active. Returns the
        /// frames drawn.
        @discardableResult
        func steps(_ n: Int) throws -> Int {
            var frames = 0
            for _ in 0..<n {
                now += 1.0 / 60.0
                if controller.step(dt: 1.0 / 60.0, viewportPt: viewport, now: now) {
                    _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
                    frames += 1
                }
            }
            return frames
        }

        /// The dock's height (its space over the message box less the gap under it).
        var dockH: Float { controller.liveSpaceAtLayout - 8 }

        func click(_ id: String) { controller.handleAction(id: id, pointPt: .zero, modifiers: [], clickCount: 1) }

        func setLive(_ live: String) {
            conversation.setLive(live)
            session.refresh()
        }

        var dismissed: [String] { model.chats.dismissedTasks(machineId: "m1", conversationId: "c1") }

        private func save(_ image: CGImage, name: String) {
            guard let dir = ProcessInfo.processInfo.environment["YAHUI_LIVEROWS_SHOTS_DIR"], !dir.isEmpty,
                  let ctx = CGContext(data: nil, width: image.width, height: image.height, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return }
            let light = controller.theme.appearance == .light
            ctx.setFillColor(light ? CGColor(red: 1, green: 1, blue: 1, alpha: 1) : CGColor(red: 0.11, green: 0.11, blue: 0.12, alpha: 1))
            ctx.fill(CGRect(x: 0, y: 0, width: image.width, height: image.height))
            ctx.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
            guard let flat = ctx.makeImage(), let png = ZeroKitRichBlockRasterizer.encodePNG(flat) else { return }
            try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
            try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
        }
    }

    static func hit(_ hits: [HitRegion], _ id: String) -> HitRegion? { hits.first { $0.id == id } }

    // MARK: - Goal

    /// Each goal state: its word and tone, what follows it, and Dismiss only for a goal no longer pursued; dismissed,
    /// it goes and is kept under the key every client of the conversation uses.
    @Test(arguments: [("active", "Goal", false), ("paused", "Goal paused", false), ("met", "Goal met", true),
                      ("blocked", "Goal blocked", true), ("failed", "Goal failed", true), ("budget_limited", "Goal stopped", true),
                      ("usage_limited", "Goal stopped", true), ("archived", "Goal · archived", true)])
    func goalSaysItsStateAndOffersDismissWhenOver(status: String, title: String, dismissable: Bool) throws {
        let f = try Fixture(live: Self.live(goal: Self.goal(status)))
        let hits = try f.settle()
        #expect(f.controller.liveRowKinds == [.goal])
        let head = f.controller.liveHead(.goal)
        #expect(head.title == title)
        #expect(head.detail.hasSuffix("Ship the release notes"))
        #expect(head.facts == "12m 05s · 40k / 200k")
        if status == "budget_limited" { #expect(head.detail == "token budget reached · Ship the release notes") }
        let row = try #require(Self.hit(hits, "live-toggle:goal"))
        #expect(row.rectPt.maxY <= f.viewport.height - 90 && row.rectPt.minX >= 0 && row.rectPt.maxX <= f.viewport.width)
        let x = Self.hit(hits, "live-goal-x")
        #expect((x != nil) == dismissable)
        guard dismissable, let x else { return }
        #expect(row.rectPt.contains(CGPoint(x: x.rectPt.midX, y: x.rectPt.midY)))
        f.click("live-goal-x")
        #expect(f.dismissed == [ZeroKitGoal.parse(["status": status, "objective": "Ship the release notes", "set_at": "2026-01-01T10:00:00Z"]).key])
        let after = try f.settle()
        #expect(Self.hit(after, "live-toggle:goal") == nil && f.controller.liveRowKinds.isEmpty)
    }

    /// The dismissal key is the chat page's: the state, when it was set, and the objective's FNV-1a hash in base 36.
    @Test func goalKeyIsThePagesKey() {
        let g = ZeroKitGoal.parse(["status": "met", "objective": "Ship the release notes", "set_at": "2026-01-01T10:00:00Z"])
        #expect(g.key == "goal:met:2026-01-01T10:00:00Z:54x8e8")
        #expect(ZeroKitGoal.parse([:]).key == "goal:active::" + String(UInt32(0x811c_9dc5), radix: 36))
    }

    /// A long goal opens to its whole objective; it stays open while the same goal changes state, and a new goal
    /// comes closed. The dock's space grows with it, so the end of the conversation stays above it.
    @Test func goalOpensAndStaysOpenForTheSameGoal() throws {
        let long = "Ship the release notes for every package, with the links checked and the examples run once more"
        let f = try Fixture(width: 420, live: Self.live(goal: Self.goal("active", objective: long)))
        let closed = f.controller.liveSpaceAtLayout
        f.click("live-toggle:goal")
        _ = try f.settle()
        #expect(f.controller.liveOpenRow == .goal)
        #expect(f.controller.liveCardLines(.goal, width: 420, zoom: 1).count >= 2)
        #expect(f.controller.liveSpaceAtLayout > closed)
        f.setLive(Self.live(goal: Self.goal("paused", objective: long)))
        _ = try f.settle()
        #expect(f.controller.liveOpenRow == .goal)
        f.setLive(Self.live(goal: Self.goal("active", objective: long, setAt: "2026-01-02T10:00:00Z")))
        _ = try f.settle()
        #expect(f.controller.liveOpenRow == nil)
        #expect(abs(f.controller.liveSpaceAtLayout - closed) < 0.5)
    }

    // MARK: - Schedules

    /// No schedule draws no row; one says when it runs next and what; several say the soonest and how many more,
    /// and open to the list, soonest first.
    @Test func schedulesNoneOneSeveral() throws {
        let none = try Fixture(live: Self.live(schedules: "[]"))
        #expect(Self.hit(try none.settle(), "live-toggle:schedules") == nil)

        let at = Date().addingTimeInterval(900)
        let one = try Fixture(live: Self.live(schedules: #"[{"id":"s1","kind":"wakeup","label":"Check the build","next_at":"\#(ISO8601DateFormatter().string(from: at))"}]"#))
        #expect(Self.hit(try one.settle(), "live-toggle:schedules") != nil)
        let h1 = one.controller.liveHead(.schedules)
        if Calendar.current.isDateInToday(at) { #expect(h1.title == "Next: " + ZeroKitBanner.clockTime(at)) }
        #expect(h1.detail == "Check the build" && h1.facts == "")

        let several = try Fixture(live: Self.live(schedules: Self.schedulesThree))
        #expect(several.controller.timeline.header.schedules.map(\.id) == ["s1", "s2", "s3"])
        #expect(several.controller.liveHead(.schedules).facts == "+2")
        let s3 = several.controller.timeline.header.schedules[2]
        #expect(s3.head(now: Date()) == "Scheduled" && s3.name == "*/30 * * * *" && s3.detail == "recurring")
        #expect(several.controller.timeline.header.schedules[1].detail == "0 2 * * * · recurring")
        several.click("live-toggle:schedules")
        _ = try several.settle()
        #expect(several.controller.liveOpenRow == .schedules)
        #expect(several.controller.liveCardLines(.schedules, width: 760, zoom: 1) == ["s1", "s2", "s3"])
    }

    // MARK: - Plan

    /// The plan's row says the step under way; done, it says so.
    @Test func planSaysTheStepUnderWay() throws {
        let f = try Fixture(live: Self.live(plan: Self.plan))
        #expect(Self.hit(try f.settle(), "live-toggle:plan") != nil)
        let h = f.controller.liveHead(.plan)
        #expect(h.title == "Step 2 of 3" && h.detail == "Fixing the links" && h.mark == .spinner)
        let done = try #require(ZeroKitPlan.parse(["entries": [["content": "A", "status": "completed"], ["content": "B", "status": "skipped"]]]))
        #expect(done.words.title == "Plan" && done.words.detail == "All done · 1 of 2, 1 skipped")
    }

    // MARK: - Tasks

    /// Running and finished tasks: the row counts them; the card lists each with ✕ on the finished ones; ✕ on a parent
    /// takes the finished rows beneath it; Dismiss Completed takes every finished one and leaves the running one.
    @Test func tasksDismissOneAndAllFinished() throws {
        let f = try Fixture(live: Self.live(tasks: Self.tasks))
        let closed = try f.settle()
        let head = f.controller.liveHead(.tasks)
        #expect(head.title == "3 tasks" && head.facts == "1 running" && head.detail == "Docs review")
        #expect(Self.hit(closed, "live-tasks-dismiss")?.label == "Dismiss Completed")
        f.click("live-toggle:tasks")
        let open = try f.settle()
        #expect(f.controller.liveTaskList.map { "\($0.task.id):\($0.depth)" } == ["t1:0", "t3:0", "t2:1"])
        #expect(Self.hit(open, "live-task-x:t1") == nil)
        #expect(Self.hit(open, "live-task-x:t3") != nil && Self.hit(open, "live-task-x:t2") != nil)
        #expect(Self.hit(open, "live-task:t1")?.label == "Open Docs review")
        #expect(f.controller.liveTaskSub(f.controller.liveTaskList[0].task) == "Sub-agent · now: Reading the guide")
        f.click("live-task-x:t3")
        #expect(Set(f.dismissed) == ["t3@2026-01-01T09:00:00Z", "t2@2026-01-01T10:00:00Z"])
        _ = try f.settle()
        #expect(f.controller.liveTaskList.map(\.task.id) == ["t1"])

        let g = try Fixture(live: Self.live(tasks: Self.tasks))
        g.click("live-tasks-dismiss")
        #expect(Set(g.dismissed) == ["t3@2026-01-01T09:00:00Z", "t2@2026-01-01T10:00:00Z"])
        // Every one finished: Dismiss All.
        let allDone = Self.tasks.replacingOccurrences(of: #""state":"running""#, with: #""state":"failed""#)
        let h = try Fixture(live: Self.live(tasks: allDone))
        #expect(Self.hit(try h.settle(), "live-tasks-dismiss")?.label == "Dismiss All")
        #expect(h.controller.liveHead(.tasks).facts == "")
    }

    /// ↑ on a task brings the call that launched it into view: its fold opens, the call's row is in the reading band,
    /// lit up; the card closes.
    @Test func taskJumpsToTheCallThatLaunchedIt() throws {
        let f = try Fixture(height: 420, live: Self.live(tasks: Self.tasks))
        f.controller.isAutoFollow = false
        f.controller.scroll.snapTo(f.controller.scroll.maxOffset)
        f.click("live-toggle:tasks")
        let open = try f.settle()
        #expect(!f.controller.timeline.expandedWorkIds.contains("w:r1"))
        let jump = try #require(Self.hit(open, "live-task-jump:t1"))
        #expect(jump.label == "Show Docs review in the conversation")
        #expect(Self.hit(open, "live-task-jump:t3") == nil, "no loaded call launched it")
        f.click("live-task-jump:t1")
        #expect(f.controller.liveJumpFlash?.rowId == "i3")
        _ = try f.settle(shot: "liverows-jump-light")
        #expect(f.controller.timeline.expandedWorkIds.contains("w:r1"))
        #expect(f.controller.liveOpenRow == nil)
        let line = try #require(f.controller.rowsOnScreenForTesting().first { $0.id == "i3" })
        #expect(line.screenTop >= 0 && line.screenTop < 120, "\(line.screenTop)")
    }

    /// On touch the box's own button lists the tasks: no tasks row; its sheet dismisses and jumps through the model.
    @Test func touchLeavesTasksToTheBoxAndItsSheetActs() throws {
        let f = try Fixture(live: Self.live(goal: Self.goal("active"), tasks: Self.tasks))
        f.controller.inputIdiom = .touch
        #expect(f.controller.liveRowKinds == [.goal])
        f.controller.hostComposer()
        f.controller.composer.update(header: f.controller.timeline.header, outbox: [], composer: f.controller.timeline.composer)
        let state = try #require(f.controller.composer.tasksState() as? [String: Any])
        let rows = try #require(state["rows"] as? [[String: Any]])
        #expect(rows.map { $0["dismissable"] as? Bool } == [false, true, true])
        #expect(rows.map { $0["jump"] as? Bool } == [true, false, false])
        f.controller.composer.dismissTask("t3")
        #expect(Set(f.dismissed) == ["t3@2026-01-01T09:00:00Z", "t2@2026-01-01T10:00:00Z"])
    }

    /// The tasks sheet's ✕, Dismiss Completed and ↑ go through the box's link to the composer model: the same
    /// dismissals and the same jump as the Mac's tasks card.
    @Test func theTasksSheetsActionsGoThroughTheLink() throws {
        let f = try Fixture(height: 420, live: Self.live(tasks: Self.tasks))
        f.controller.inputIdiom = .touch
        f.controller.hostComposer()
        f.controller.composer.update(header: f.controller.timeline.header, outbox: [], composer: f.controller.timeline.composer)
        let link = f.controller.composerLink
        link.dismissTask("t3")
        #expect(Set(f.dismissed) == ["t3@2026-01-01T09:00:00Z", "t2@2026-01-01T10:00:00Z"])
        link.jumpToTask("t1")
        #expect(f.controller.liveJumpFlash?.rowId == "i3")
        let g = try Fixture(live: Self.live(tasks: Self.tasks))
        g.controller.inputIdiom = .touch
        g.controller.hostComposer()
        g.controller.composer.update(header: g.controller.timeline.header, outbox: [], composer: g.controller.timeline.composer)
        g.controller.composerLink.dismissFinishedTasks()
        #expect(Set(g.dismissed) == ["t3@2026-01-01T09:00:00Z", "t2@2026-01-01T10:00:00Z"])
    }

    // MARK: - Opening and closing

    /// The share of the way a row's height has gone after `n` steps at 60 Hz by the rows' curve.
    static func grown(_ n: Int) -> Float { 1 - expf(-ZeroKitRowGrowth.rate * Float(n) / 60) }

    /// A row opens and closes by the curve a fold's rows grow by: the click's frame shows where it starts, the steps
    /// go the curve's share of the way, and it ends where its state asks, at rest.
    @Test func aRowOpensAndClosesByTheRowsCurve() throws {
        let f = try Fixture(live: Self.live(schedules: Self.schedulesThree))
        let closed = f.dockH
        #expect(abs(closed - 32) < 0.01)
        f.click("live-toggle:schedules")
        try f.frame()
        #expect(abs(f.dockH - closed) < 0.01, "the click's frame shows the row closed")
        let full = Float(try #require(f.controller.liveOpening.targets[.schedules]))
        #expect(full > 60)
        try f.steps(4)
        #expect(abs(f.dockH - (closed + full * Self.grown(4))) < 0.5, "\(f.dockH)")
        try f.steps(4)
        #expect(abs(f.dockH - (closed + full * Self.grown(8))) < 0.5, "\(f.dockH)")
        try f.steps(40)
        #expect(abs(f.dockH - (closed + full)) < 0.01 && !f.controller.liveOpening.isMoving)

        f.click("live-toggle:schedules")
        try f.frame()
        #expect(abs(f.dockH - (closed + full)) < 0.01, "the click's frame shows the card open")
        try f.steps(4)
        #expect(abs(f.dockH - (closed + full * (1 - Self.grown(4)))) < 0.5, "\(f.dockH)")
        try f.steps(40)
        #expect(f.dockH == closed && f.controller.liveOpenRow == nil && !f.controller.liveOpening.isMoving)
    }

    /// While a card opens, what it holds is clipped by its edge: every control in it is clipped inside the card, and
    /// the last task, not yet revealed, reaches past the clip.
    @Test func whatACardHoldsIsClippedByItsEdgeWhileItMoves() throws {
        let f = try Fixture(live: Self.live(tasks: Self.tasks))
        f.click("live-toggle:tasks")
        try f.frame()
        try f.steps(5)
        let hits = try f.frame()
        let bottom = Float(f.viewport.height) - 90 - 8
        let top = bottom - f.dockH
        let full = Float(try #require(f.controller.liveOpening.targets[.tasks])) + 32
        #expect(f.dockH > 40 && f.dockH < full - 10, "\(f.dockH) of \(full)")
        let inside = hits.filter { $0.id.hasPrefix("live-task") && $0.id != "live-tasks-dismiss" }
        #expect(!inside.isEmpty)
        for h in inside {
            let c = try #require(h.clipRectPt)
            #expect(Float(c.maxY) <= bottom && Float(c.minY) >= top + 31.5, "\(h.id) \(c)")
        }
        #expect(inside.contains { h in h.clipRectPt.map { Float(h.rectPt.maxY) > Float($0.maxY) + 1 } ?? false },
                "a task not yet revealed reaches past the edge")
    }

    /// A click during the motion turns it round from where it is; a second row opening while the first closes moves
    /// both in the same steps.
    @Test func aClickDuringTheMotionTurnsItRoundAndRowsMoveTogether() throws {
        let f = try Fixture(live: Self.live(schedules: Self.schedulesThree))
        let closed = f.dockH
        f.click("live-toggle:schedules")
        try f.frame()
        try f.steps(5)
        let midway = f.dockH
        f.click("live-toggle:schedules")
        try f.frame()
        #expect(abs(f.dockH - midway) < 0.01, "no jump at the turn")
        try f.steps(2)
        #expect(f.dockH < midway && f.dockH > closed)
        try f.steps(40)
        #expect(f.dockH == closed)

        let g = try Fixture(live: Self.live(goal: Self.goal("active"), schedules: Self.schedulesThree, plan: Self.plan, tasks: Self.tasks))
        g.click("live-toggle:schedules")
        try g.frame()
        try g.steps(40)
        let schedulesOpen = try #require(g.controller.liveOpening.shown[.schedules])
        g.click("live-toggle:tasks")
        try g.frame()
        try g.steps(4)
        let s = try #require(g.controller.liveOpening.shown[.schedules]), t = try #require(g.controller.liveOpening.shown[.tasks])
        let tasksOpen = try #require(g.controller.liveOpening.targets[.tasks])
        #expect(s > 1 && s < schedulesOpen - 1 && t > 1 && t < tasksOpen - 1, "\(s) \(t)")
    }

    /// At the end, the end stays over the dock in every step; reading higher up, the rows stay where they are.
    @Test func theEndFollowsTheDockInTheSameStepAndAReadingPlaceStays() throws {
        let f = try Fixture(live: Self.live(schedules: Self.schedulesThree))
        #expect(f.controller.isAutoFollow)
        // From the last row's bottom to the dock's top.
        func gap(_ f: Fixture) throws -> Float {
            let r = try #require(f.controller.rowsOnScreenForTesting().last)
            return Float(f.viewport.height) - 90 - 8 - f.dockH - (r.screenTop + r.height)
        }
        let before = try gap(f)
        f.click("live-toggle:schedules")
        try f.frame()
        for _ in 0..<12 {
            try f.steps(1)
            let now = try gap(f)
            #expect(abs(now - before) < 0.5, "\(now) \(before)")
            #expect(f.controller.scroll.offset == f.controller.scroll.maxOffset)
        }

        let g = try Fixture(live: Self.live(schedules: Self.schedulesThree))
        g.controller.isAutoFollow = false
        g.controller.scroll.snapTo(0)
        try g.frame()
        let top = try #require(g.controller.rowsOnScreenForTesting().first)
        g.click("live-toggle:schedules")
        try g.frame()
        for _ in 0..<6 {
            try g.steps(2)
            let now = try #require(g.controller.rowsOnScreenForTesting().first)
            #expect(now.id == top.id && now.screenTop == top.screenTop)
        }
    }

    /// A row that comes grows in by the rows' curve and one that goes shrinks out by it, its line clipped by its edge:
    /// the dock's space and the end of the conversation over it move a share of the way each frame, never the whole
    /// row at once. A row that went offers no control while it shrinks.
    @Test func aRowThatComesGrowsInAndOneThatGoesShrinksOut() throws {
        let f = try Fixture(height: 420, live: Self.live())
        #expect(f.controller.liveSpaceAtLayout == 0 && f.controller.isAutoFollow)
        func lastBottom() throws -> Float {
            let r = try #require(f.controller.rowsOnScreenForTesting().last)
            return r.screenTop + r.height
        }
        let full: Float = 32 + 8
        var bottom = try lastBottom()
        f.setLive(Self.live(tasks: Self.tasks))
        try f.frame()
        #expect(f.controller.liveSpaceAtLayout < 0.5, "the frame the row came in: \(f.controller.liveSpaceAtLayout)")
        var moves: [Float] = []
        for i in 0..<40 {
            try f.steps(1)
            if i == 2 { try f.frame(shot: "liverows-come-3") }
            let b = try lastBottom()
            moves.append(bottom - b)
            bottom = b
        }
        #expect(abs(f.controller.liveSpaceAtLayout - full) < 0.01 && !f.controller.liveOpening.isMoving)
        #expect((moves.max() ?? 0) < full * 0.4 && moves.filter { $0 > 0.5 }.count >= 6, "\(moves)")

        f.setLive(Self.live())
        try f.frame()
        #expect(abs(f.controller.liveSpaceAtLayout - full) < 0.01, "the frame the row went: \(f.controller.liveSpaceAtLayout)")
        try f.steps(3)
        let shrinking = try f.frame(shot: "liverows-go-3")
        let s = f.controller.liveSpaceAtLayout
        #expect(s > 1 && s < full - 1, "\(s)")
        #expect(Self.hit(shrinking, "live-toggle:tasks") == nil && Self.hit(shrinking, "live-tasks-dismiss") == nil)
        try f.steps(40)
        #expect(f.controller.liveSpaceAtLayout == 0 && !f.controller.liveOpening.isMoving && f.controller.liveOpening.leaving.isEmpty)
    }

    /// Once the card is there the canvas rests: no step is active and no frame is asked for.
    @Test func afterTheMotionTheCanvasRests() throws {
        let f = try Fixture(live: Self.live(schedules: Self.schedulesThree))
        let host = RecordingCanvasHost(f.canvas)
        f.controller.canvasHost = host
        f.click("live-toggle:schedules")
        host.renderRequests = 0
        try f.frame()
        #expect(try f.steps(30) >= 12, "the opening draws its frames")
        try f.steps(30)
        host.renderRequests = 0
        #expect(try f.steps(60) == 0 && host.renderRequests == 0)
    }

    /// With Reduce Motion the card is open in the click's frame, and nothing moves after it.
    @Test func reduceMotionOpensAtOnce() throws {
        let f = try Fixture(live: Self.live(schedules: Self.schedulesThree))
        f.controller.motionReducedForTesting = true
        let closed = f.dockH
        f.click("live-toggle:schedules")
        try f.frame()
        let full = Float(try #require(f.controller.liveOpening.targets[.schedules]))
        #expect(abs(f.dockH - (closed + full)) < 0.01 && !f.controller.liveOpening.isMoving)
        f.click("live-toggle:schedules")
        try f.frame()
        #expect(f.dockH == closed && !f.controller.liveOpening.isMoving)
    }

    /// Frames of the Tasks and the Schedules rows opening and closing (start, two between, end), light and dark.
    @Test func picturesOfOpeningAndClosing() throws {
        for (name, live) in [("tasks", Self.live(tasks: Self.tasks)), ("schedules", Self.live(schedules: Self.schedulesThree))] {
            for light in [true, false] {
                let f = try Fixture(light: light, live: live)
                let tag = "liverows-motion-\(name)-\(light ? "light" : "dark")"
                for way in ["open", "close"] {
                    f.click("live-toggle:\(name)")
                    try f.frame(shot: "\(tag)-\(way)-0")
                    try f.steps(3)
                    try f.frame(shot: "\(tag)-\(way)-1")
                    try f.steps(4)
                    try f.frame(shot: "\(tag)-\(way)-2")
                    try f.steps(40)
                    let hits = try f.frame(shot: "\(tag)-\(way)-3")
                    for h in hits where h.id.hasPrefix("live-") {
                        #expect(h.rectPt.maxY <= f.viewport.height - 90, "\(tag) \(h.id)")
                    }
                }
            }
        }
    }

    // MARK: - Pictures

    /// Each piece alone and all together, light and dark, wide and narrow (several at a narrow width: chips), closed
    /// and opened. Every control sits inside the pane and above the message box.
    @Test func picturesOfEachPieceAndAllTogether() throws {
        let pieces: [(String, String)] = [
            ("goal", Self.live(goal: Self.goal("budget_limited"))),
            ("schedules", Self.live(schedules: Self.schedulesThree)),
            ("plan", Self.live(plan: Self.plan)),
            ("tasks", Self.live(tasks: Self.tasks)),
            ("all", Self.live(goal: Self.goal("active"), schedules: Self.schedulesThree, plan: Self.plan, tasks: Self.tasks)),
        ]
        for (name, live) in pieces {
            for light in [true, false] {
                for narrow in [false, true] {
                    let f = try Fixture(light: light, width: narrow ? 390 : 760, live: live)
                    let tag = "\(name)-\(light ? "light" : "dark")\(narrow ? "-narrow" : "")"
                    let hits = try f.settle(shot: "liverows-\(tag)")
                    let kinds = f.controller.liveRowKinds
                    for h in hits where h.id.hasPrefix("live-") {
                        #expect(h.rectPt.minX >= 0 && h.rectPt.maxX <= f.viewport.width && h.rectPt.maxY <= f.viewport.height - 90, "\(tag) \(h.id) \(h.rectPt)")
                    }
                    let toggles = hits.filter { $0.id.hasPrefix("live-toggle:") }
                    #expect(toggles.count == kinds.count, "\(tag)")
                    for (i, a) in toggles.enumerated() { for b in toggles[(i + 1)...] { #expect(!a.rectPt.insetBy(dx: 1, dy: 1).intersects(b.rectPt), "\(tag) \(a.id) \(b.id)") } }
                    if name == "all" && narrow { #expect(Set(toggles.map(\.rectPt.minY)).count == 1, "chips on one line") }
                    f.click("live-toggle:\(kinds.last!.rawValue)")
                    _ = try f.settle(shot: "liverows-\(tag)-open")
                    #expect(f.controller.liveOpenRow == kinds.last)
                }
            }
        }
    }
}
#endif
