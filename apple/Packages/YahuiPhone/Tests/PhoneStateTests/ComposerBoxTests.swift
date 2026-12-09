import Foundation
import Testing
@testable import PhoneState

/// The native message box's reading of the page's `composerState` (chat.js `nativeState`; the page side is
/// Tests/chat/nativecomposer.test.mjs). The JSON is shaped as the page posts it.
@Suite struct ComposerBoxTests {
    typealias T = ComposerTextSync.Take
    typealias E = ComposerTextSync.Edit

    static func state(_ patch: (inout [String: Any]) -> Void = { _ in }) -> ComposerBox {
        var o: [String: Any] = [
            "mode": "send", "reason": "", "agent": "Codex", "text": "", "textRev": 1, "focusRev": 0,
            "placeholder": "Message Codex", "editable": true, "locked": false, "asking": false, "moved": false,
            "send": ["kind": "send", "busy": false, "halting": false, "uploading": false, "progress": 0, "enabled": false, "label": "Send"],
            "status": NSNull(), "attach": ["can": true, "queued": false],
            "chips": [
                ["cat": "model", "label": "Big", "busy": false, "failed": false, "unconfirmed": false, "action": "menu", "current": "big", "command": NSNull(),
                 "options": [["value": "big", "label": "Big", "description": "For the hardest work"], ["value": "small", "label": "Small", "description": NSNull()]]],
                ["cat": "effort", "label": "Medium", "busy": false, "failed": false, "unconfirmed": false, "action": "menu", "current": "medium", "command": NSNull(),
                 "options": [["value": "low", "label": "Low", "description": NSNull()], ["value": "medium", "label": "Medium", "description": NSNull()]]],
            ],
            "context": ["percent": 25, "label": "Context 50k / 200k · 25%", "breakdown": true, "open": false],
            "links": [],
        ]
        patch(&o)
        let d = try! JSONSerialization.data(withJSONObject: o)
        return ComposerBox.decode(String(decoding: d, as: UTF8.self))!
    }

    static func send(_ s: [String: Any]) -> (inout [String: Any]) -> Void {
        { o in var x = o["send"] as! [String: Any]; for (k, v) in s { x[k] = v }; o["send"] = x }
    }

    @Test func theSendButtonFollowsTheSendFlow() {
        // Empty: Send, not pressable.
        #expect(Self.state().control == .init(look: .send, enabled: false, label: "Send"))
        // Text: Send.
        #expect(Self.state(Self.send(["enabled": true])).control == .init(look: .send, enabled: true, label: "Send"))
        // On its way: Sending, never pressable (the page's own `enabled` may lag).
        let sending = Self.state { o in o["locked"] = true; Self.send(["busy": true, "enabled": true, "label": "Sending"])(&o) }
        #expect(sending.control == .init(look: .sending, enabled: false, label: "Sending"))
        #expect(!sending.fieldEditable, "read-only while on its way")
        // The agent works and the box is empty: Stop; a stop on its way: stopping.
        #expect(Self.state(Self.send(["kind": "stop", "enabled": true, "label": "Stop response"])).control.look == .stop)
        #expect(Self.state(Self.send(["kind": "stop", "enabled": true, "halting": true])).control.look == .stopping)
        // An upload: its progress; a press queues the send.
        let up = Self.state(Self.send(["uploading": true, "progress": 40, "enabled": true])).control
        #expect(up == .init(look: .uploading(0.4), enabled: true, label: "Send"))
    }

    @Test func resultUnknownAndRefusedAreTheStatusLineWithItsActions() {
        let unknown = Self.state { o in
            o["locked"] = true; o["text"] = "hi"
            o["status"] = ["bad": false, "head": "Result unknown", "words": "may or may not have reached Codex",
                           "acts": [["act": "check", "label": "Check status"], ["act": "resolve", "label": "Unblock", "title": "Takes input again."]]]
        }
        #expect(unknown.status?.acts.map(\.act) == ["check", "resolve"])
        #expect(unknown.control.look == .send && !unknown.control.enabled)
        #expect(!unknown.fieldEditable)
        let refused = Self.state { o in
            o["text"] = "hi"; Self.send(["enabled": true])(&o)
            o["status"] = ["bad": true, "head": "Not sent", "words": "Codex is busy", "acts": [["act": "dismiss-receipt", "label": "Dismiss"]]]
        }
        #expect(refused.status?.bad == true)
        #expect(refused.fieldEditable, "refused: the text is the user's again")
    }

    @Test func whySendIsOffIsTheHintWithOpenTerminalWhereTheTerminalHelps() {
        // Sending is possible: no hint (the page posts null).
        #expect(Self.state().hint == nil)
        #expect(ComposerBox.initial.hint == nil)
        // A reason the terminal does not resolve: the sentence alone, a quiet line.
        let offline = Self.state { o in o["hint"] = ["text": "Offline", "terminal": false, "acts": []] }
        #expect(offline.hint == .init(text: "Offline", terminal: false, acts: []))
        #expect(!offline.control.enabled, "the arrow stays off; the hint says why")
        // One the terminal resolves: Open terminal goes to the page as the status line's acts do.
        let draft = Self.state { o in
            o["text"] = "hi"
            o["hint"] = ["text": "Codex's input box in the terminal has text you haven't sent", "terminal": true,
                         "acts": [["act": "open-terminal", "label": "Open terminal"]]]
        }
        #expect(draft.hint?.terminal == true)
        #expect(draft.hint?.acts.map(\.act) == ["open-terminal"])
        #expect(draft.fieldEditable, "the text stays the user's to edit")
        // A page that sends no hint key decodes as none.
        let none = Self.state { o in o.removeValue(forKey: "hint") }
        #expect(none.hint == nil)
    }

    @Test func aGreyedArrowSaysWhyAsTheHintLine() {
        // The page's hint is the line; the arrow's own reason is not added to it.
        let offline = Self.state { o in o["hint"] = ["text": "Offline", "terminal": false, "acts": []]; Self.send(["why": "Offline"])(&o) }
        #expect(offline.hintLine == .init(text: "Offline", terminal: false, acts: []))
        // No hint: the arrow's reason (an attachment that failed, a stop that can't be sent) is the line.
        let failed = Self.state(Self.send(["why": "Remove or retry the attachment that failed"]))
        #expect(failed.hint == nil)
        #expect(failed.hintLine == .init(text: "Remove or retry the attachment that failed", terminal: false, acts: []))
        let stop = Self.state(Self.send(["kind": "stop", "enabled": false, "label": "Stop response", "why": "Codex's status is unknown"]))
        #expect(stop.hintLine?.text == "Codex's status is unknown")
        // Not while the arrow is on, nor without a reason (an empty box), nor while the status line says what
        // became of a send, nor in another mode; a page that sends no `why` decodes as none.
        #expect(Self.state(Self.send(["enabled": true, "why": "x"])).hintLine == nil)
        #expect(Self.state().hintLine == nil)
        #expect(Self.state(Self.send(["why": NSNull()])).hintLine == nil)
        let refused = Self.state { o in
            Self.send(["why": "x"])(&o)
            o["status"] = ["bad": true, "head": "Not sent", "words": "Codex is busy", "acts": [["act": "dismiss-receipt", "label": "Dismiss"]]]
        }
        #expect(refused.hintLine == nil)
        #expect(Self.state { o in o["mode"] = "disabled"; Self.send(["why": "x"])(&o) }.hintLine == nil)
    }

    @Test func typedAndNotSubmittedIsTheStatusLineWithOpenTerminalAndUnblock() {
        let typed = Self.state { o in
            o["locked"] = true; o["text"] = "hi"
            o["status"] = ["bad": false, "head": "Typed, not submitted", "words": "still in Codex's input box in the terminal",
                           "acts": [["act": "open-terminal", "label": "Open terminal"], ["act": "resolve", "label": "Unblock", "title": "Takes input again."]]]
        }
        #expect(typed.status?.acts.map(\.act) == ["open-terminal", "resolve"])
        #expect(typed.status?.bad == false)
        #expect(!typed.fieldEditable && typed.text == "hi", "as for Result unknown: the text stays, read-only")
        #expect(typed.hintLine == nil)
    }

    /// Send anyway (03.03 §9): the refusal's status line and the hint carry the act, the refusal's Details the
    /// screen's shape and the agent's version, and the page's question is put only while it asks.
    @Test func sendAnywayIsAnActAQuestionAndTheRefusalsDetails() {
        let refused = Self.state { o in
            o["status"] = ["bad": true, "head": "Not sent", "words": "Yahui doesn't support Codex 0.174 yet",
                           "acts": [["act": "open-terminal", "label": "Open terminal"], ["act": "anyway", "label": "Send anyway"], ["act": "dismiss-receipt", "label": "Dismiss"]],
                           "details": ["screen_shape": "rule(─,full) / prompt(›,bold, faint text)", "agent_version": "0.174.0"]]
        }
        #expect(refused.status?.acts.map(\.act) == ["open-terminal", "anyway", "dismiss-receipt"])
        let d = try! #require(refused.status?.details)
        #expect(d == .init(screenShape: "rule(─,full) / prompt(›,bold, faint text)", agentVersion: "0.174.0"))
        #expect(refused.detailsText(d) == "rule(─,full) / prompt(›,bold, faint text)\nCodex 0.174.0")
        #expect(refused.detailsText(.init(screenShape: "rule(─,full)", agentVersion: nil)) == "rule(─,full)")
        #expect(refused.anywayQuestion == nil, "nothing asked yet")
        // A status without details (every other line) decodes as none.
        #expect(Self.state { o in o["status"] = ["bad": true, "head": "Not sent", "words": "Offline", "acts": []] }.status?.details == nil)

        let hint = Self.state { o in
            o["hint"] = ["text": "Codex's input box in the terminal has text you haven't sent", "terminal": true,
                         "acts": [["act": "open-terminal", "label": "Open terminal"], ["act": "anyway", "label": "Send anyway"]]]
        }
        #expect(hint.hintLine?.acts.map(\.act) == ["open-terminal", "anyway"])

        let sentence = "Yahui can't check Codex's screen, so the text is typed as is, added to what is already in the terminal's input box."
        let asking = Self.state { o in o["confirm"] = ["text": sentence] }
        #expect(asking.anywayQuestion == sentence)
        #expect(Self.state { o in o["confirm"] = NSNull() }.anywayQuestion == nil)
        // A device that only views is never asked.
        let ro = Self.state { o in o["mode"] = "readonly"; o["confirm"] = ["text": sentence] }
        #expect(ro.anywayQuestion == nil)
    }

    @Test func aDialogOpenOrAnotherModeTakesNoTyping() {
        let asking = Self.state { o in o["asking"] = true; o["editable"] = false; o["placeholder"] = "Answer the request above first" }
        #expect(!asking.fieldEditable)
        let ro = Self.state { o in o["mode"] = "readonly"; o["reason"] = "View only"; o["editable"] = false; o["chips"] = []; o["context"] = NSNull() }
        #expect(ro.readOnly && !ro.fieldEditable && ro.capsule == nil)
        let off = Self.state { o in o["mode"] = "disabled"; o["editable"] = false }
        #expect(!off.fieldEditable && !off.readOnly)
        #expect(!ComposerBox.initial.fieldEditable && !ComposerBox.initial.control.enabled)
    }

    @Test func theCapsuleIsTheModelThenTheEffort() {
        let s = Self.state()
        #expect(s.capsule == .init(model: "Big", effort: "Medium", busy: false, unconfirmed: false, failed: false, enabled: true))
        // Only one known: only it.
        let one = Self.state { o in o["chips"] = [(o["chips"] as! [Any])[1]] }
        #expect(one.capsule?.model == nil && one.capsule?.effort == "Medium")
        // Neither: no capsule.
        #expect(Self.state { o in o["chips"] = [] }.capsule == nil)
        // Nothing can be chosen (no setting.set, no picker): shown, not pressable.
        let fixed = Self.state { o in
            o["chips"] = (o["chips"] as! [[String: Any]]).map { var c = $0; c["action"] = "none"; return c }
        }
        #expect(fixed.capsule?.enabled == false)
        // A change waiting for the agent: not pressable until it settles.
        let busy = Self.state { o in
            var cs = o["chips"] as! [[String: Any]]; cs[1]["busy"] = true; cs[1]["label"] = "Low"; o["chips"] = cs
        }
        #expect(busy.capsule == .init(model: "Big", effort: "Low", busy: true, unconfirmed: false, failed: false, enabled: false))
    }

    @Test func theSheetListsTheSourcesOptionsWithOnlyItsDescriptions() {
        let s = Self.state()
        #expect(s.choice("model") == .options([
            .init(value: "big", label: "Big", detail: "For the hardest work", checked: true),
            .init(value: "small", label: "Small", detail: nil, checked: false),
        ]))
        #expect(s.effortValue == "Medium")
        guard case .options(let effort)? = s.choice("effort") else { Issue.record("effort options"); return }
        #expect(effort.filter(\.checked).map(\.value) == ["medium"])
        // The agent's own picker; nothing to choose.
        let t = Self.state { o in
            var cs = o["chips"] as! [[String: Any]]
            cs[0]["action"] = "terminal"; cs[0]["command"] = "/model"; cs[0]["options"] = []
            cs[1]["action"] = "none"; cs[1]["options"] = []
            o["chips"] = cs
        }
        #expect(t.choice("model") == .terminal(current: "Big"))
        #expect(t.choice("effort") == .fixed(current: "Medium"))
        #expect(t.choice("other") == nil)
    }

    @Test func aChipsNoteSaysAChoiceAlsoBecomesTheDefault() {
        #expect(Self.state().chip("model")?.note == nil)
        let d = Self.state { o in
            var cs = o["chips"] as! [[String: Any]]; cs[0]["note"] = "Also becomes the default for new sessions"; o["chips"] = cs
        }
        #expect(d.chip("model")?.note == "Also becomes the default for new sessions")
        #expect(d.chip("effort")?.note == nil)
    }

    @Test func thePagesTextReplacesTheFieldOnlyWhenThePageSetIt() {
        var sync = ComposerTextSync()
        let first = Self.state { o in o["text"] = "kept"; o["textRev"] = 3; o["focusRev"] = 2 }
        // A page loaded: its draft, no keyboard.
        #expect(sync.take(first, epoch: 1) == T(text: "kept", focus: false))
        // The user types; the page's state for an earlier keystroke arrives: the field keeps the user's text.
        #expect(sync.edit("kept a", state: first) == E(report: "kept a", field: "kept a"))
        #expect(sync.take(Self.state { o in o["text"] = "kept"; o["textRev"] = 3; o["focusRev"] = 2 }, epoch: 1) == T(text: nil, focus: false))
        // The same text again (the field set to what it is): nothing to tell.
        #expect(sync.edit("kept a", state: first) == E(report: nil, field: "kept a"))
        // Delivered: the page cleared it (a new revision).
        #expect(sync.take(Self.state { o in o["text"] = ""; o["textRev"] = 4; o["focusRev"] = 2 }, epoch: 1) == T(text: "", focus: false))
        // A `/` row tapped: its command and the keyboard.
        #expect(sync.take(Self.state { o in o["text"] = "/compact"; o["textRev"] = 5; o["focusRev"] = 3 }, epoch: 1) == T(text: "/compact", focus: true))
        // Typing back to a text the page had before is still told (it may have changed since).
        #expect(sync.edit("/comp", state: first) == E(report: "/comp", field: "/comp"))
        #expect(sync.edit("/compact", state: first) == E(report: "/compact", field: "/compact"))
        // The page loaded again: its revisions start over, its text is taken.
        #expect(sync.take(Self.state { o in o["text"] = "/compact"; o["textRev"] = 1; o["focusRev"] = 0 }, epoch: 2) == T(text: "/compact", focus: false))
    }

    @Test func anEditWhileLockedIsPutBack() {
        var sync = ComposerTextSync()
        let locked = Self.state { o in o["text"] = "on its way"; o["locked"] = true }
        _ = sync.take(locked, epoch: 1)
        #expect(sync.edit("on its way!", state: locked) == E(report: nil, field: "on its way"))
        let asking = Self.state { o in o["text"] = "draft"; o["asking"] = true; o["editable"] = false }
        #expect(sync.edit("draft!", state: asking) == E(report: nil, field: "draft"))
    }

    // The ring opens its popover whenever it is drawn, with or without the agent's breakdown.
    @Test func theRingCanBePressedWheneverThereIsAReading() {
        let overview = Self.state { o in
            o["context"] = ["percent": 25, "label": "Context 50k / 200k · 25%", "breakdown": false, "open": false,
                            "top": ["head": "25% used", "amount": "50k / 200k"], "detail": NSNull()]
        }
        #expect(overview.ringEnabled, "a reading without a breakdown still opens the popover")
        #expect(overview.context?.top == .init(head: "25% used", amount: "50k / 200k"))
        #expect(overview.context?.detail == nil)
        #expect(Self.state().ringEnabled, "with a breakdown")
        #expect(!Self.state { o in o["context"] = NSNull() }.ringEnabled, "no reading: no ring")
        #expect(!Self.state { o in o["mode"] = "readonly"; o["chips"] = []; o["context"] = NSNull() }.ringEnabled)
    }

    @Test func theOpenPopoverCarriesTheBreakdownInItsThreeBlocks() {
        let s = Self.state { o in
            o["context"] = [
                "percent": 49, "label": "Context 98k / 200k · 49%", "breakdown": true, "open": true,
                "top": ["head": "49% used", "amount": "98.4k / 200k"],
                "detail": [
                    "state": "ready", "stale": true, "foot": "Estimated as of 5 min ago", "update": "Run /context to update", "message": NSNull(),
                    "bar": ["segs": [["kind": "messages", "tokens": 73900], ["kind": "free", "tokens": 69200]], "rest": 0],
                    "rows": [
                        ["kind": "free", "label": "Free space", "tokens": "69.2k", "percent": "34.6%", "part": "room"],
                        ["kind": "system_tools", "label": "System tools (deferred)", "tokens": "4.4k", "percent": "—", "part": "deferred"],
                        ["kind": "messages", "label": "Messages", "tokens": "73.9k", "percent": "37%", "part": "counted"],
                    ],
                    "groups": [["key": "mcp_servers", "head": "Deferred MCP tools", "count": 34,
                                "rows": [["name": "demo-docs", "source": "30 tools", "tokens": "9.6k"]]]],
                ] as [String: Any],
            ]
        }
        let d = try! #require(s.context?.detail)
        #expect(d.state == "ready" && d.stale && d.update == "Run /context to update")
        #expect(d.sections.map { $0.map(\.label) } == [["Messages"], ["Free space"], ["System tools (deferred)"]])
        #expect(d.bar?.segs.map(\.kind) == ["messages", "free"])
        #expect(d.groups.first?.rows.first?.source == "30 tools")
        // Loading: no rows yet, and no empty blocks.
        let loading = Self.state { o in
            o["context"] = ["percent": 25, "label": "x", "breakdown": true, "open": true, "top": ["head": "25% used", "amount": NSNull()],
                            "detail": ["state": "loading", "stale": false, "foot": "As of just now", "update": NSNull(), "message": NSNull(),
                                       "bar": NSNull(), "rows": [], "groups": []] as [String: Any]]
        }
        #expect(loading.context?.detail?.sections.isEmpty == true)
        #expect(loading.context?.top?.amount == nil)
    }

    // The message's first line sits as far from the box's top as the buttons' bottom from its edge,
    // and its last line as far from the buttons, at one line and at several.
    @Test func theMessageKeepsTheButtonsEdgeAboveAndBelowIt() {
        let m = ComposerMetrics.self
        let visibleUnderButtons = m.controlsBottom + (m.buttonTarget - m.buttonDrawn) / 2
        #expect(m.fieldTop == visibleUnderButtons)
        #expect(m.fieldBottom + m.buttonSlack == visibleUnderButtons, "last line to the buttons' drawn top")
        #expect(m.edge == 12)
        // One line of body text (22 pt) is a full 44 pt target; more lines add only their height.
        #expect(m.fieldHeight(lines: 1, lineHeight: 22) == 44)
        #expect(m.fieldHeight(lines: 3, lineHeight: 22) - m.fieldHeight(lines: 1, lineHeight: 22) == 44)
        #expect(m.fieldHeight(lines: 0, lineHeight: 22) == 44, "an empty field is one line")
    }

    // The work strip's tasks are the box's button and sheet.
    static func task(_ id: String, kind: String, label: String, state: String, done: Bool, since: Any = NSNull(), duration: Any = NSNull(),
                     child: Any = NSNull()) -> [String: Any] {
        ["id": id, "name": "task " + id, "kind": kind, "kindLabel": label, "state": state, "done": done,
         "since": since, "duration": duration, "child": child]
    }

    static var someTasks: [[String: Any]] { [
        task("bg-1", kind: "background_shell", label: "Background shell", state: "running", done: false, since: "2026-01-01T10:00:00Z"),
        task("sa-1", kind: "subagent", label: "Sub-agent", state: "running", done: false, since: "2026-01-01T10:00:00.250Z", child: "conv-sa-1"),
        task("old-1", kind: "subagent", label: "Sub-agent", state: "completed", done: true, duration: "2m 05s", child: "conv-old-1"),
        task("old-2", kind: "background_shell", label: "Background shell", state: "failed", done: true, duration: "40s"),
        task("mon-1", kind: "monitor", label: "Monitor", state: "pending", done: false),
    ] }

    @Test func theTasksButtonCountsTheRunningOnesAndIsHiddenWithoutTasks() {
        // No `tasks` (an older page), null, or none at all: no button.
        #expect(Self.state().tasksButton == nil)
        #expect(Self.state { $0["tasks"] = NSNull() }.tasksButton == nil)
        #expect(Self.state { $0["tasks"] = ["running": 0, "rows": []] as [String: Any] }.tasksButton == nil)
        // The running ones only (pending counts as running; the finished ones do not).
        let s = Self.state { $0["tasks"] = ["running": 3, "rows": Self.someTasks] as [String: Any] }
        #expect(s.tasksButton == 3)
        // Only finished ones: the button stays, with 0.
        let fin = Self.state { $0["tasks"] = ["running": 0, "rows": Array(Self.someTasks[2...3])] as [String: Any] }
        #expect(fin.tasksButton == 0)
    }

    @Test func theSheetHasRunningAndFinishedSectionsAndOnlySubAgentRowsOpen() throws {
        let s = Self.state { $0["tasks"] = ["running": 3, "rows": Self.someTasks] as [String: Any] }
        let t = try #require(s.tasks)
        #expect(t.runningRows.map(\.id) == ["bg-1", "sa-1", "mon-1"], "the source's order")
        #expect(t.finishedRows.map(\.id) == ["old-2", "old-1"], "the latest first")
        // A sub-agent opens its conversation; a shell, a monitor only say what they are.
        #expect(t.rows.filter(\.opensConversation).map(\.id) == ["sa-1", "old-1"])
        #expect(t.rows.map(\.symbol) == ["apple.terminal", "diamond", "diamond", "apple.terminal", "waveform.path.ecg"])
        // Kind, state where it says more, time: counted from its start while it runs, its duration once done.
        let now = try #require(ComposerBox.Tasks.Row.date("2026-01-01T11:05:30Z"))
        let d = t.rows.map { $0.detail(now: now) }
        #expect(d == ["Background shell · 1h 05m", "Sub-agent · 1h 05m", "Sub-agent · Done · 2m 05s", "Background shell · Failed · 40s",
                      "Monitor · Starting"])
    }

    /// The protocol's contract (subagents_main_idle.json) as the page sends it: two sub-agents waiting on their
    /// own background work (running), one with no follow-up (its own section, not counted), one finished.
    @Test func noFollowUpHasItsOwnSectionAndIsNotCounted() throws {
        let rows = [
            Self.task("a1", kind: "background_agent", label: "Background agent", state: "waiting_background", done: false, since: "2026-12-10T09:30:00Z", child: "conv-sub-a1"),
            Self.task("a2", kind: "background_agent", label: "Background agent", state: "waiting_background", done: false, since: "2026-12-10T09:31:00Z", child: "conv-sub-a2"),
            Self.task("a3", kind: "background_agent", label: "Background agent", state: "no_follow_up", done: false, child: "conv-sub-a3"),
            Self.task("a4", kind: "subagent", label: "Sub-agent", state: "completed", done: true, duration: "8m 00s", child: "conv-sub-a4"),
        ]
        let s = Self.state { $0["tasks"] = ["running": 2, "rows": rows] as [String: Any] }
        #expect(s.tasksButton == 2)
        let t = try #require(s.tasks)
        #expect(t.runningRows.map(\.id) == ["a1", "a2"])
        #expect(t.quietRows.map(\.id) == ["a3"])
        #expect(t.finishedRows.map(\.id) == ["a4"])
        // The section says "may have ended"; the row says its kind only. A waiting one says it waits.
        let now = try #require(ComposerBox.Tasks.Row.date("2026-12-10T10:05:00Z"))
        #expect(t.rows.map { $0.detail(now: now) } == ["Background agent · Waiting on background work · 35m 00s",
                                                         "Background agent · Waiting on background work · 34m 00s",
                                                         "Background agent", "Sub-agent · Done · 8m 00s"])
        // None with no follow-up: no such section.
        let none = Self.state { $0["tasks"] = ["running": 3, "rows": Self.someTasks] as [String: Any] }
        #expect(none.tasks?.quietRows.isEmpty == true)
    }

    @Test func finishedTasksComeAPageAtATime() {
        let rows = (0..<45).map { Self.task("f\($0)", kind: "background_shell", label: "Background shell", state: "completed", done: true) }
        let s = Self.state { $0["tasks"] = ["running": 0, "rows": rows] as [String: Any] }
        let t = s.tasks!
        let first = t.finished(shown: ComposerBox.Tasks.pageSize)
        #expect(first.rows.count == 20 && first.more)
        #expect(first.rows.first?.id == "f44", "the latest first")
        let second = t.finished(shown: 40)
        #expect(second.rows.count == 40 && second.more)
        let all = t.finished(shown: 60)
        #expect(all.rows.count == 45 && !all.more)
    }

    @Test func durationsAreWordedAsThePageWordsThem() {
        typealias R = ComposerBox.Tasks.Row
        #expect(R.duration(ms: 400) == "<1s")
        #expect(R.duration(ms: 42_000) == "42s")
        #expect(R.duration(ms: 185_000) == "3m 05s")
        #expect(R.duration(ms: (23 * 3600 + 51 * 60) * 1000) == "23h 51m")
        // A day or more (a dev server left running): days and hours, not thousands of hours.
        #expect(R.duration(ms: (24 * 3600) * 1000) == "1d 0h")
        #expect(R.duration(ms: (29 * 3600 + 51 * 60) * 1000) == "1d 5h")
        #expect(R.duration(ms: (8197 * 3600 + 18 * 60) * 1000) == "341d 13h")
    }
}
