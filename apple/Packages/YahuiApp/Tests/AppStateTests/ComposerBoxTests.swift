import Foundation
import Testing
@testable import AppState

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
            "status": NSNull(), "attach": ["can": true, "queued": false, "waits": false],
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

    @Test func anUnavailableSessionCheckIsOfferedOffWithItsReason() {
        let words = "A menu is open in Codex's terminal"
        let off = Self.state { o in
            o["hint"] = ["text": "Codex has another session open", "terminal": true, "note": words,
                         "acts": [["act": "verify-session", "label": "Check session", "enabled": false], ["act": "open-terminal", "label": "Open terminal"]]]
        }
        #expect(off.hintLine?.note == words)
        #expect(off.hintLine?.acts.map { [$0.act: $0.on] } == [["verify-session": false], ["open-terminal": true]])
        // Available: on, no line; the page's `note: null` decodes as none.
        let on = Self.state { o in
            o["hint"] = ["text": "Codex has another session open", "terminal": true, "note": NSNull(),
                         "acts": [["act": "verify-session", "label": "Check session", "enabled": true]]]
        }
        #expect(on.hintLine?.note == nil)
        #expect(on.hintLine?.acts.first?.on == true)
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

    typealias V = ComposerBox.Capsule.Value

    static func chips(_ patch: @escaping (inout [[String: Any]]) -> Void) -> (inout [String: Any]) -> Void {
        { o in var cs = o["chips"] as! [[String: Any]]; patch(&cs); o["chips"] = cs }
    }

    @Test func theCapsuleIsTheModelThenTheEffort() {
        let s = Self.state()
        #expect(s.capsule == .init(model: V(label: "Big", unconfirmed: false, cut: .start), effort: V(label: "Medium", unconfirmed: false, cut: .end),
                                   busy: false, failed: false, enabled: true))
        #expect(s.capsule?.spoken == "Big, Medium")
        // Only one known: only it.
        let one = Self.state { o in o["chips"] = [(o["chips"] as! [Any])[1]] }
        #expect(one.capsule?.model == nil && one.capsule?.effort?.label == "Medium")
        #expect(one.capsule?.spoken == "Medium")
        // Neither: no capsule.
        #expect(Self.state { o in o["chips"] = [] }.capsule == nil)
        // Nothing can be chosen (no setting.set, no picker): shown, not pressable.
        let fixed = Self.state { o in
            o["chips"] = (o["chips"] as! [[String: Any]]).map { var c = $0; c["action"] = "none"; return c }
        }
        #expect(fixed.capsule?.enabled == false)
        // A change waiting for the agent: not pressable until it settles.
        let busy = Self.state(Self.chips { cs in cs[1]["busy"] = true; cs[1]["label"] = "Low" })
        #expect(busy.capsule == .init(model: V(label: "Big", unconfirmed: false, cut: .start), effort: V(label: "Low", unconfirmed: false, cut: .end),
                                      busy: true, failed: false, enabled: false))
    }

    /// A value the capsule has no room for gives way at one end, by its setting's category, as the page's chips
    /// (chat.css): a model's at its start, so two models of one provider stay apart; an effort's at its end. The
    /// value stays whole in the state: the box cuts it where it draws it, VoiceOver says it whole.
    @Test func aLongModelGivesWayAtItsStartAnEffortAtItsEnd() {
        for v in ["provider/codex/gpt-6-luna-preview-2026", "provider/codex/gpt-6-terra-preview-2026"] {
            let s = Self.state(Self.chips { cs in cs[0]["label"] = v; cs[1]["label"] = "Extra high" })
            #expect(s.capsule?.model == V(label: v, unconfirmed: false, cut: .start))
            #expect(s.capsule?.effort == V(label: "Extra high", unconfirmed: false, cut: .end))
            #expect(s.capsule?.spoken == "\(v), Extra high")
        }
        #expect(ComposerBox.Capsule.Cut(category: "model") == .start)
        #expect(ComposerBox.Capsule.Cut(category: "effort") == .end)
        #expect(ComposerBox.Capsule.Cut(category: "speed") == .end, "any other setting: its end")
    }

    /// "~" stands before the value that is not confirmed yet, as on the page's chip (`.chip.unk`), and not before
    /// the other one; it is not part of the value, so a cut never takes it.
    @Test func theTildeIsOnTheValueNotYetConfirmed() {
        let effort = Self.state(Self.chips { cs in cs[1]["unconfirmed"] = true; cs[1]["label"] = "Low" })
        #expect(effort.capsule?.model == V(label: "Big", unconfirmed: false, cut: .start))
        #expect(effort.capsule?.effort == V(label: "Low", unconfirmed: true, cut: .end))
        let model = Self.state(Self.chips { cs in cs[0]["unconfirmed"] = true; cs[0]["label"] = "Small" })
        #expect(model.capsule?.model == V(label: "Small", unconfirmed: true, cut: .start))
        #expect(model.capsule?.effort?.unconfirmed == false)
        #expect(model.capsule?.spoken == "Small, Medium", "the value without its mark")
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
        #expect(overview.ringOffered(accountUsage: false), "a reading without a breakdown still opens the popover")
        #expect(overview.context?.top == .init(head: "25% used", amount: "50k / 200k"))
        #expect(overview.context?.detail == nil)
        #expect(Self.state().ringOffered(accountUsage: false), "with a breakdown")
        #expect(!Self.state { o in o["context"] = NSNull() }.ringOffered(accountUsage: false), "no reading, no account usage: no ring")
        #expect(!Self.state { o in o["mode"] = "readonly"; o["chips"] = []; o["context"] = NSNull() }.ringOffered(accountUsage: false))
    }

    // The ring is also offered for the pane's account usage alone (protocol/account-usage.md › What the client
    // shows): drawn empty, its popover saying there is no reading yet. A device that only views keeps the rule of
    // the context reading alone.
    @Test func theRingIsOfferedForAccountUsageWithoutAReading() {
        let none = Self.state { o in o["context"] = NSNull() }
        #expect(none.ringOffered(accountUsage: true), "account usage to show, no context reading: the ring, empty")
        #expect(!none.ringOffered(accountUsage: false), "neither: no ring")
        #expect(Self.state().ringOffered(accountUsage: true), "both")
        let viewOnly = Self.state { o in o["mode"] = "readonly"; o["chips"] = []; o["context"] = NSNull() }
        #expect(!viewOnly.ringOffered(accountUsage: true), "read-only: account usage alone does not offer it")
    }

    // The page passes the session's own rate limits (`info.rate_limits`) as the protocol has them; the box reads
    // them as windows with dates, for the popover's This Session (AccountUsageRules.pane).
    @Test func theSessionsOwnRateLimitsAreReadAsWindows() {
        let s = Self.state { o in
            o["rateLimits"] = [
                ["window": "five_hour", "used_percent": 15, "resets_at": "2030-01-01T16:00:00Z", "observed_at": "2030-01-01T10:00:00Z"] as [String: Any],
                ["window": "10080m", "used_percent": NSNull(), "resets_at": NSNull(), "observed_at": NSNull()] as [String: Any],
            ]
        }
        #expect(s.sessionWindows == [
            RateLimitWindowInfo(window: "five_hour", usedPercent: 15, resetsAt: Date(timeIntervalSince1970: 1_893_513_600),
                                observedAt: Date(timeIntervalSince1970: 1_893_492_000)),
            RateLimitWindowInfo(window: "10080m", usedPercent: nil),
        ])
        #expect(Self.state { o in o["rateLimits"] = [] }.sessionWindows.isEmpty, "the session carries none")
        #expect(Self.state().sessionWindows.isEmpty, "a state without them")
        #expect(Self.state { o in o["rateLimits"] = NSNull() }.sessionWindows.isEmpty)
    }

    // The page passes each window's quota group and period (null when the session gives none).
    @Test func theSessionsWindowsCarryTheirGroupAndPeriod() {
        let s = Self.state { o in
            o["rateLimits"] = [
                ["window": "300m", "group": "group-a", "group_name": "Group A", "period_s": 18000, "used_percent": 12,
                 "resets_at": "2030-01-01T16:00:00Z", "observed_at": NSNull()] as [String: Any],
                ["window": "10080m", "group": NSNull(), "group_name": NSNull(), "period_s": NSNull(), "used_percent": 31,
                 "resets_at": NSNull(), "observed_at": NSNull()] as [String: Any],
            ]
        }
        #expect(s.sessionWindows == [
            RateLimitWindowInfo(window: "300m", usedPercent: 12, resetsAt: Date(timeIntervalSince1970: 1_893_513_600),
                                group: "group-a", groupName: "Group A", period: 18_000),
            RateLimitWindowInfo(window: "10080m", usedPercent: 31),
        ])
    }

    // What the popover and the Info tab draw for a pane: the pane's agent kind from the catalog, the labels of the
    // machines, the kinds this device hides, the session's own windows.
    @MainActor @Test func aPanesAccountUsageGathersItsInputs() async {
        let c = Fixture.client()
        c.machineList = [Fixture.machine, MachineInfo(id: "m2", label: "build-box", reachable: true, link: "online")]
        c.accountUsageInfo = AccountUsageTests.info()
        let m = await startedModel(c)
        await settle { m.accountUsage.info == AccountUsageTests.info() && m.catalog.catalog("m1") != nil && m.connection.machines.count == 2 }
        let now = AccountUsageTests.now
        // p2 runs Claude Code on m1; Claude Code is read on m2 (one account).
        let q = m.paneAccountUsage(machineId: "m1", paneId: "p2", session: [], now: now)
        #expect(q.block?.heading == PaneAccountUsage.Heading(kind: "claude", title: "Claude Code", account: "user@example.com",
                                                              plan: "Max 5x", machine: "build-box"))
        #expect(q.agents.first?.heading.kind == "claude", "the pane's agent first")
        // Its session's own reading: This Session.
        let own = [RateLimitWindowInfo(window: "five_hour", usedPercent: 15, resetsAt: now.addingTimeInterval(3600), observedAt: now)]
        #expect(m.paneAccountUsage(machineId: "m1", paneId: "p2", session: own, now: now).session?.rows.map(\.percentText) == ["15%"])
        // A shell: no block, the list still.
        let shell = m.paneAccountUsage(machineId: "m1", paneId: "p1", session: [], now: now)
        #expect(shell.block == nil && !shell.agents.isEmpty && shell.hasContent)
        // Hidden on this device: no block and not in the list.
        m.preferences.setUsageShown("claude", false)
        let hidden = m.paneAccountUsage(machineId: "m1", paneId: "p2", session: own, now: now)
        #expect(hidden.block == nil)
        #expect(!hidden.agents.contains { $0.heading.kind == "claude" })
        m.stop()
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

    // The work strip's tasks are the box's button and sheet. A row as the page sends it: its group is the one the
    // page puts its state in, unless one is given.
    static func task(_ id: String, kind: String, label: String, state: String, group: String? = nil, since: Any = NSNull(),
                     duration: Any = NSNull(), child: Any = NSNull(), parent: Any = NSNull()) -> [String: Any] {
        ["id": id, "name": "task " + id, "kind": kind, "kindLabel": label, "state": state, "group": group ?? pageGroup(state),
         "since": since, "duration": duration, "child": child, "parent": parent]
    }

    /// The page's group of a state (projection.js `taskGroup`), for the rows these tests send.
    static func pageGroup(_ state: String) -> String {
        switch state {
        case "completed", "failed", "stopped", "interrupted", "ended": "done"
        case "waiting_background": "waiting"
        default: "running"
        }
    }

    static func tasks(_ rows: [[String: Any]]) -> (inout [String: Any]) -> Void {
        { $0["tasks"] = ["rows": rows] as [String: Any] }
    }

    /// Rows as the sheet draws them: each id indented two spaces per level beneath its parent.
    static func drawn(_ rows: [ComposerBox.Tasks.Placed]) -> [String] {
        rows.map { String(repeating: "  ", count: $0.depth) + $0.row.id }
    }

    static func drawn(_ entries: [[ComposerBox.Tasks.Placed]]) -> [[String]] { entries.map { drawn($0) } }

    static var someTasks: [[String: Any]] { [
        task("bg-1", kind: "background_shell", label: "Background shell", state: "running", since: "2026-01-01T10:00:00Z"),
        task("sa-1", kind: "subagent", label: "Sub-agent", state: "running", since: "2026-01-01T10:00:00.250Z", child: "conv-sa-1"),
        task("old-1", kind: "subagent", label: "Sub-agent", state: "completed", duration: "2m 05s", child: "conv-old-1"),
        task("old-2", kind: "background_shell", label: "Background shell", state: "failed", duration: "40s"),
        task("mon-1", kind: "monitor", label: "Monitor", state: "pending"),
    ] }

    @Test func theTasksButtonCountsTheRunningOnesAndIsHiddenWhileNoneRuns() {
        // No `tasks` (an older page), null, or none at all: no button.
        #expect(Self.state().tasksButton == nil)
        #expect(Self.state { $0["tasks"] = NSNull() }.tasksButton == nil)
        #expect(Self.state(Self.tasks([])).tasksButton == nil)
        // The running ones only (pending counts as running; the finished ones do not).
        #expect(Self.state(Self.tasks(Self.someTasks)).tasksButton == 3)
        // Only finished ones: none runs, no button.
        #expect(Self.state(Self.tasks(Array(Self.someTasks[2...3]))).tasksButton == nil)
    }

    /// A row offers ✕ and ↑ only where it says so; a backend that sends neither (the chat page) gets neither, and no
    /// Dismiss Completed. Dismiss All once every row can be dismissed.
    @Test func theSheetsDismissAndJumpAreOfferedByTheRowsFields() throws {
        var rows = Self.someTasks
        let plain = try #require(Self.state(Self.tasks(rows)).tasks)
        #expect(plain.rows.allSatisfy { !$0.dismissable && !$0.jumps } && plain.dismissFinished == nil)
        for i in rows.indices {
            rows[i]["dismissable"] = rows[i]["group"] as? String == "done"
            rows[i]["jump"] = rows[i]["id"] as? String == "sa-1"
        }
        let t = try #require(Self.state(Self.tasks(rows)).tasks)
        #expect(t.rows.filter(\.dismissable).map(\.id) == ["old-1", "old-2"])
        #expect(t.rows.filter(\.jumps).map(\.id) == ["sa-1"])
        #expect(t.dismissFinished == .completed)
        let done = try #require(Self.state(Self.tasks(Array(rows[2...3]))).tasks)
        #expect(done.dismissFinished == .all)
    }

    @Test func theSheetHasRunningAndFinishedSectionsAndOnlySubAgentRowsOpen() throws {
        let t = try #require(Self.state(Self.tasks(Self.someTasks)).tasks)
        let s = t.sections
        #expect(Self.drawn(s.running) == ["bg-1", "sa-1", "mon-1"], "the order the page sent")
        #expect(s.waiting.isEmpty, "none waits on background work: no such section")
        #expect(Self.drawn(s.finished) == [["old-2"], ["old-1"]], "the latest first")
        // A sub-agent opens its conversation; a shell, a monitor only say what they are.
        #expect(t.rows.filter(\.opensConversation).map(\.id) == ["sa-1", "old-1"])
        #expect(t.rows.map(\.symbol) == ["apple.terminal", "diamond", "diamond", "apple.terminal", "waveform.path.ecg"])
        // Kind, state where it says more, time: counted from its start while it runs, its duration once done.
        let now = try #require(ComposerBox.Tasks.Row.date("2026-01-01T11:05:30Z"))
        let d = t.rows.map { $0.detail(now: now) }
        #expect(d == ["Background shell · 1h 05m", "Sub-agent · 1h 05m", "Sub-agent · Done · 2m 05s", "Background shell · Failed · 40s",
                      "Monitor · Starting"])
    }

    /// A main session idle while its work goes on: a sub-agent waiting on background work it started (its own
    /// section, not counted), two shells (running; neither names a parent, so each is at the top level), a
    /// sub-agent whose state is `unknown` and a workflow in a word this app does not know (both running), one
    /// interrupted with no end recorded, one completed.
    static var idleWithWork: [[String: Any]] { [
        task("a1", kind: "background_agent", label: "Background agent", state: "waiting_background", since: "2026-12-10T09:30:00Z", child: "conv-sub-a1"),
        task("sh-a1", kind: "background_shell", label: "Background shell", state: "running", since: "2026-12-10T09:32:00Z"),
        task("sh-main", kind: "background_shell", label: "Background shell", state: "running", since: "2026-12-10T09:40:00Z"),
        task("a2", kind: "subagent", label: "Sub-agent", state: "unknown", since: "2026-12-10T09:50:00Z", child: "conv-sub-a2"),
        task("wf-1", kind: "workflow", label: "Workflow", state: "paused", since: "2026-12-10T10:00:00Z"),
        // Interrupted with the agent's process: no end time, no duration (a start, even if one came along).
        task("a3", kind: "subagent", label: "Sub-agent", state: "interrupted", since: "2026-12-10T09:00:00Z", child: "conv-sub-a3"),
        task("a4", kind: "subagent", label: "Sub-agent", state: "completed", duration: "8m 00s", child: "conv-sub-a4"),
    ] }

    /// The page puts each state in its group (projection.js `taskGroup`) and sends it with the row: the box takes
    /// the group as sent and keeps no list of state words, so a state word this app does not know is placed where
    /// the page places it. `done` is finished, `waiting` waits on background work; any other group, null or none
    /// at all runs, whatever the state word.
    @Test func eachGroupThePageSendsFallsInItsSection() throws {
        typealias G = ComposerBox.Tasks.Row.Group
        func row(_ id: String, _ state: String, _ group: Any?) -> [String: Any] {
            var r = Self.task(id, kind: "subagent", label: "Sub-agent", state: state, since: "2026-01-05T10:00:00Z")
            if let group { r["group"] = group } else { r.removeValue(forKey: "group") }
            return r
        }
        let box = Self.state(Self.tasks([
            row("done", "a_final_word", "done"),
            row("waiting", "a_waiting_word", "waiting"),
            row("running", "completed", "running"),
            row("other", "completed", "a_group_not_known"),
            row("null", "completed", NSNull()),
            row("absent", "completed", nil),
        ]))
        let t = try #require(box.tasks)
        #expect(t.rows.map(\.group) == [G.finished, G.waitingBackground, G.running, G.running, G.running, G.running])
        #expect(Self.drawn(t.sections.running) == ["running", "other", "null", "absent"])
        #expect(Self.drawn(t.sections.waiting) == ["waiting"])
        #expect(Self.drawn(t.sections.finished) == [["done"]])
        #expect(box.tasksButton == 4)
        #expect(t.rows.map { $0.runningSince != nil } == [false, false, true, true, true, true], "time counted in the running group only")
    }

    /// A task that is over with no outcome recorded (`ended`, which the page groups as done): finished, "Result
    /// unknown" with its duration, not counted.
    @Test func anEndedTaskIsFinishedAndSaysResultUnknown() throws {
        let box = Self.state(Self.tasks([
            Self.task("sh", kind: "background_shell", label: "Background shell", state: "running", since: "2026-01-05T10:00:00Z"),
            Self.task("e", kind: "subagent", label: "Sub-agent", state: "ended", group: "done", duration: "1m 21s", child: "conv-sub-1"),
        ]))
        let t = try #require(box.tasks)
        let e = try #require(t.rows.last)
        #expect(e.group == .finished)
        #expect(e.stateText == "Result unknown")
        let now = try #require(ComposerBox.Tasks.Row.date("2026-01-05T10:05:00Z"))
        #expect(e.detail(now: now) == "Sub-agent · Result unknown · 1m 21s")
        #expect(e.opensConversation)
        #expect(Self.drawn(t.sections.running) == ["sh"])
        #expect(Self.drawn(t.sections.finished) == [["e"]])
        #expect(t.runningCount == 1 && box.tasksButton == 1)
    }

    @Test func waitingOnBackgroundWorkHasItsOwnSectionAndIsNotCounted() throws {
        let s = Self.state(Self.tasks(Self.idleWithWork))
        // The running group only: the waiting sub-agent and the finished ones are not counted.
        #expect(s.tasksButton == 4)
        let t = try #require(s.tasks)
        #expect(Self.drawn(t.sections.running) == ["sh-a1", "sh-main", "a2", "wf-1"], "the order the page sent")
        #expect(Self.drawn(t.sections.waiting) == ["a1"])
        #expect(Self.drawn(t.sections.finished) == [["a4"], ["a3"]], "the latest first")
        // Only a running one's time is counted; a waiting one says its kind only (its section says the rest);
        // a word this app does not know is shown as given; a finished one without a duration says none.
        let now = try #require(ComposerBox.Tasks.Row.date("2026-12-10T10:05:00Z"))
        #expect(t.rows.map { $0.detail(now: now) } == [
            "Background agent",
            "Background shell · 33m 00s",
            "Background shell · 25m 00s",
            "Sub-agent · State unknown · 15m 00s",
            "Workflow · paused · 5m 00s",
            "Sub-agent · Interrupted",
            "Sub-agent · Done · 8m 00s",
        ])
        #expect(t.rows.map { $0.runningSince != nil } == [false, true, true, true, true, false, false], "no timer outside the running group")
        // A shell, the main session's or a sub-agent's, says what it is and opens nothing.
        let shells = t.rows.filter { $0.kind == "background_shell" }
        #expect(shells.map(\.id) == ["sh-a1", "sh-main"])
        #expect(shells.allSatisfy { $0.symbol == "apple.terminal" && $0.kindLabel == "Background shell" && !$0.opensConversation })
    }

    @Test func finishedTasksComeAPageAtATime() {
        let rows = (0..<45).map { Self.task("f\($0)", kind: "background_shell", label: "Background shell", state: "completed") }
        let s = Self.state(Self.tasks(rows))
        let t = s.tasks!.sections
        let first = t.finished(shown: ComposerBox.Tasks.pageSize)
        #expect(first.rows.count == 20 && first.more)
        #expect(first.rows.first?.id == "f44", "the latest first")
        let second = t.finished(shown: 40)
        #expect(second.rows.count == 40 && second.more)
        let all = t.finished(shown: 60)
        #expect(all.rows.count == 45 && !all.more)
        #expect(t.finishedCount == 45)
    }

    // Nesting (03.03 §7.1): the page nests the rows by the strip's rule and names, per row, the row it is drawn
    // beneath (`parent`), rows in the strip's order; the phone follows it.

    static func shell(_ id: String, _ state: String, parent: Any = NSNull()) -> [String: Any] {
        task(id, kind: "background_shell", label: "Background shell", state: state, parent: parent)
    }

    static func agent(_ id: String, _ state: String, parent: Any = NSNull()) -> [String: Any] {
        task(id, kind: "subagent", label: "Sub-agent", state: state, parent: parent)
    }

    /// A sub-agent waiting on its shells: they are drawn beneath it in its section, the running one and the
    /// finished one alike. A finished sub-agent's running shell comes from the page without `parent`: at the
    /// top level, with the running ones. The button counts each row by its own state, wherever it is drawn.
    @Test func aRowIsDrawnBeneathTheRowItsParentNamesInThatRowsSection() throws {
        let box = Self.state(Self.tasks([
            Self.agent("u", "unknown"),
            Self.shell("sh3", "running"),
            Self.agent("a1", "waiting_background"),
            Self.shell("sh", "running", parent: "a1"),
            Self.shell("sh2", "completed", parent: "a1"),
            Self.agent("d", "completed"),
        ]))
        let s = try #require(box.tasks).sections
        #expect(Self.drawn(s.running) == ["u", "sh3"])
        #expect(Self.drawn(s.waiting) == ["a1", "  sh", "  sh2"])
        #expect(Self.drawn(s.finished) == [["d"]])
        #expect(s.finishedCount == 1)
        #expect(box.tasksButton == 3, "u, sh3 and sh run, wherever they are drawn")
    }

    /// A `parent` that names no row of the list (the page sends none) leaves the row at the top level by its own
    /// state, next to a row nested beneath the row its `parent` names.
    @Test func aRowWhoseParentIsNotListedIsAtTheTopLevelByItsOwnState() throws {
        let s = try #require(Self.state(Self.tasks([
            Self.agent("a", "running"),
            Self.shell("c", "completed", parent: "a"),
            Self.shell("orphan", "running", parent: "gone"),
            Self.shell("old", "completed", parent: "gone"),
        ])).tasks).sections
        #expect(Self.drawn(s.running) == ["a", "  c", "orphan"])
        #expect(Self.drawn(s.finished) == [["old"]])
    }

    /// The rows beneath a row follow it in the order sent, each with the rows beneath it one level deeper.
    @Test func childrenKeepTheirOrderAndAChildOfAChildIsOneLevelDeeper() throws {
        let box = Self.state(Self.tasks([
            Self.agent("a", "running"),
            Self.agent("b", "running", parent: "a"),
            Self.shell("c", "running", parent: "b"),
            Self.shell("e", "completed", parent: "a"),
            Self.shell("f", "running"),
        ]))
        let s = try #require(box.tasks).sections
        #expect(Self.drawn(s.running) == ["a", "  b", "    c", "  e", "f"])
        #expect(s.finished.isEmpty)
        #expect(box.tasksButton == 4)
    }

    /// The phone draws the nesting the page sent and applies no rule of its own. A finished sub-agent's running
    /// shell comes without `parent` (by the strip's rule nothing that runs is beneath a finished row): at the top
    /// level with the running ones, while its finished shell stays beneath it. A `parent` naming a row sent
    /// earlier is followed as given, whatever the states. Any other `parent` (a row sent later, the row itself,
    /// rows naming each other; the page sends none of them) leaves the row at the top level by its own state:
    /// every row sent is drawn exactly once, and counted by its own state.
    @Test func thePhoneFollowsThePagesNestingAndRepairsNothing() throws {
        let sent = Self.state(Self.tasks([
            Self.shell("k2", "running"),
            Self.agent("p", "completed"),
            Self.shell("k1", "completed", parent: "p"),
        ]))
        let s = try #require(sent.tasks).sections
        #expect(Self.drawn(s.running) == ["k2"])
        #expect(Self.drawn(s.finished) == [["p", "  k1"]])
        #expect(sent.tasksButton == 1)

        let given = try #require(Self.state(Self.tasks([Self.agent("p", "completed"), Self.shell("k", "running", parent: "p")])).tasks).sections
        #expect(given.running.isEmpty, "not taken from beneath its finished parent: the page decides that")
        #expect(Self.drawn(given.finished) == [["p", "  k"]])

        let odd = Self.state(Self.tasks([
            Self.shell("b", "running", parent: "a"),
            Self.agent("a", "running"),
            Self.shell("x", "running", parent: "y"),
            Self.shell("y", "running", parent: "x"),
            Self.shell("self", "completed", parent: "self"),
        ]))
        let t = try #require(odd.tasks)
        let o = t.sections
        #expect(Self.drawn(o.running) == ["b", "a", "x", "  y"],
                "a parent sent later: at the top level; parents naming each other: the later beneath the earlier")
        #expect(Self.drawn(o.finished) == [["self"]], "a row naming itself: at the top level")
        let drawn = (o.running + o.waiting + o.finished.flatMap { $0 }).map(\.id)
        #expect(drawn.sorted() == t.rows.map(\.id).sorted(), "every row sent, drawn exactly once")
        #expect(odd.tasksButton == 4)
    }

    /// The button counts by each row's own state: a waiting sub-agent's two running shells count while no
    /// row is drawn in a Running section at all.
    @Test func theButtonCountsByOwnStateWhileTheRunningSectionIsEmpty() throws {
        let box = Self.state(Self.tasks([
            Self.agent("a1", "waiting_background"),
            Self.shell("sh1", "running", parent: "a1"),
            Self.shell("sh2", "pending", parent: "a1"),
        ]))
        let s = try #require(box.tasks).sections
        #expect(s.running.isEmpty, "no Running section")
        #expect(Self.drawn(s.waiting) == ["a1", "  sh1", "  sh2"])
        #expect(box.tasksButton == 2)
    }

    /// A page of Finished counts a row with the rows beneath it as one: the latest first among the top-level
    /// rows, each followed by its children in their order.
    @Test func aPageOfFinishedKeepsARowWithTheRowsBeneathIt() throws {
        let rows = (0..<25).flatMap { i in
            [Self.agent("p\(i)", "completed"), Self.shell("k\(i)a", "completed", parent: "p\(i)"), Self.shell("k\(i)b", "failed", parent: "p\(i)")]
        }
        let s = try #require(Self.state(Self.tasks(rows)).tasks).sections
        let first = s.finished(shown: ComposerBox.Tasks.pageSize)
        #expect(first.more)
        #expect(first.rows.count == 60, "20 rows at the top level, each with its two")
        #expect(Self.drawn(Array(first.rows.prefix(6))) == ["p24", "  k24a", "  k24b", "p23", "  k23a", "  k23b"])
        let all = s.finished(shown: 40)
        #expect(all.rows.count == 75 && !all.more)
        #expect(s.finishedCount == 75)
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
