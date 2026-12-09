import Foundation
import Testing
@testable import AppState

// Latency traces, the app's side (protocol/latency-traces.md "Actions"): the
// hidden switches, and for each action the trace begun at the tap, the trace
// id its requests carry, the events on the way and its end, over the fake
// client (FakeClient plays the library: `traceLog`, `carried`).

private let t0 = Date(timeIntervalSince1970: 1_000_000)

/// A model with Latency debug on, frames drawn at once, started on `c`.
@MainActor
private func tracedModel(_ c: FakeClient, on: Bool = true) async -> AppModel {
    let s = MemoryStorage()
    s.save(on, forKey: DebugSwitches.latencyKey)
    let m = AppModel(storage: s)
    m.commands.followUps = [.milliseconds(20), .milliseconds(20)]
    m.traces.afterFrame = { f in f() }
    m.attach(c)
    await settle { m.refreshCount > 0 }
    return m
}

private let tabCreated = SubmitOutcome(commandId: "c-tab", status: .accepted, resultJSON: #"{"tab_id":"t9","pane_id":"p9","terminal_id":"x9"}"#)

private func created(_ kind: String) -> SubmitOutcome {
    kind == "tab.create" ? tabCreated : SubmitOutcome(commandId: "c-\(kind)", status: .accepted)
}

/// The new tab t9 (p9, terminal x9) in w1, as the catalog lists it after tab.create.
private func addNewTab(_ cat: inout CatalogSnapshot, launch: TerminalLaunchInfo? = nil) {
    cat.workspaces[0].tabIds.append("t9")
    cat.tabs.append(TabInfo(id: "t9", workspaceId: "w1", runtimeId: "r1", label: "new", order: 2, paneIds: ["p9"], layout: .pane("p9")))
    cat.panes.append(PaneInfo(id: "p9", runtimeId: "r1", workspaceId: "w1", tabId: "t9", content: .terminal("x9")))
    var t = TerminalInfo(id: "x9", runtimeId: "r1", label: "shell", paneIds: ["p9"])
    t.launch = launch
    cat.terminals.append(t)
}

private func launch(_ state: TerminalLaunchInfo.State) -> TerminalLaunchInfo {
    TerminalLaunchInfo(id: "l1", agent: "claude", name: "Claude Code", state: state, json: #"{"id":"l1"}"#)
}

@Suite("The hidden debug switches")
struct DebugSwitchTests {
    @Test func fiveTapsInARowUnlock() {
        var taps = VersionTaps()
        #expect((0..<4).map { taps.tap(at: t0 + Double($0) * 0.5) } == [false, false, false, false])
        let fifth = taps.tap(at: t0 + 2)
        #expect(fifth, "the fifth tap within a second of the one before")
        let sixth = taps.tap(at: t0 + 2.5)
        #expect(!sixth, "the count starts again after it")
    }

    @Test func aPauseStartsTheCountAgain() {
        var taps = VersionTaps()
        for i in 0..<4 { _ = taps.tap(at: t0 + Double(i) * 0.5) }
        let late = taps.tap(at: t0 + 1.5 + 1.2)
        #expect(!late, "more than a second after the fourth: the first of a new count")
        #expect((1..<4).map { taps.tap(at: t0 + 2.7 + Double($0) * 0.9) } == [false, false, false])
        let again = taps.tap(at: t0 + 2.7 + 4 * 0.9)
        #expect(again, "five in a row again")
        var back = VersionTaps()
        for i in 0..<4 { _ = back.tap(at: t0 + Double(i)) }
        let earlier = back.tap(at: t0 + 2)
        #expect(!earlier, "a tap earlier than the one before is no tap in a row")
    }

    @Test @MainActor func hiddenAndOffByDefaultThenKeptPerDevice() {
        let s = MemoryStorage()
        let d = DebugSwitches(storage: s)
        #expect(!d.unlocked && !d.latencyTracing)
        for i in 0..<4 { d.versionTapped(at: t0 + Double(i) * 0.3) }
        #expect(!d.unlocked)
        d.versionTapped(at: t0 + 1.2)
        #expect(d.unlocked)
        d.latencyTracing = true
        let again = DebugSwitches(storage: s)
        #expect(again.unlocked && again.latencyTracing, "both kept with this device's preferences")
        #expect(!DebugSwitches(storage: MemoryStorage()).unlocked, "another device starts hidden")
    }

    @Test @MainActor func latencyDebugSwitchesTheClientsTracing() async {
        let c = Fixture.client()
        let m = await tracedModel(c, on: false)
        #expect(c.traceLog == ["tracing off"], "the client starts with the switch's value")
        m.debug.latencyTracing = true
        #expect(c.tracing)
        m.traces.device = ("iphone", TraceBook.buildWord(["CFBundleShortVersionString": "1.4.0", "CFBundleVersion": "212"]), "wifi")
        #expect(c.device?.0 == "iphone" && c.device?.1 == "1.4.0-212" && c.device?.2 == "wifi")
        m.debug.latencyTracing = false
        #expect(!c.tracing)
    }
}

@Suite("Latency traces of native actions") @MainActor
struct NativeTraceTests {
    @Test func offTracesNothingAndCarriesNothing() async {
        let c = managedClient()
        c.submitResult = created
        let m = await tracedModel(c, on: false)
        m.select(rowId: "n-w1")
        await m.newTab(in: w1)
        await change(c, m) { addNewTab(&$0) }
        m.traces.terminalPainted(machineId: "m1", terminalId: "x9")
        #expect(c.traces.isEmpty)
        #expect(c.carried == ["tab.create -"])
    }

    @Test func newTabUntilItsPaneIsListedAndDrawn() async {
        let c = managedClient()
        c.submitResult = created
        let m = await tracedModel(c)
        m.select(rowId: "n-w1")
        await settle { c.traces.contains("begin pane.open tr1") }
        m.traces.terminalPainted(machineId: "m1", terminalId: "x3")
        await m.newTab(in: w1)
        #expect(c.traces.suffix(1) == ["begin tab.create tr2"])
        #expect(c.carried.contains("tab.create tr2"), "the create's request carries the trace")
        // Drawn before the catalog listed it: ends once listed.
        m.traces.terminalPainted(machineId: "m1", terminalId: "x9")
        #expect(!c.traces.contains { $0.hasPrefix("end tr2") })
        await change(c, m) { addNewTab(&$0) }
        #expect(c.traces.suffix(3) == ["event tr2 shown", "event tr2 painted", "end tr2 done painted"])
        #expect(!c.traces.contains { $0.contains("begin pane.open tr3") }, "the new pane is the create's, not a pane.open")
    }

    @Test func refusedCreateFails() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c-tab", status: .rejected, errorCode: "busy", errorMessage: "busy") }
        let m = await tracedModel(c)
        m.select(rowId: "n-w1")
        await m.newTab(in: w1)
        #expect(c.traces.contains { $0.hasPrefix("begin tab.create") })
        let id = c.traces.first { $0.hasPrefix("begin tab.create") }!.split(separator: " ").last!
        #expect(c.traces.contains { $0.hasPrefix("end \(id) failed") })
    }

    @Test func closedTabEndsWhenTheCatalogDropsIt() async {
        let c = managedClient()
        let m = await tracedModel(c)
        await m.requestCloseTab("m1", "t2")
        #expect(c.traces == ["begin tab.close tr1"])
        #expect(c.carried == ["tab.close tr1"])
        await change(c, m) { cat in
            cat.tabs.removeAll { $0.id == "t2" }
            cat.panes.removeAll { $0.id == "p3" }
            cat.workspaces[0].tabIds = ["t1"]
        }
        #expect(c.traces == ["begin tab.close tr1", "end tr1 done removed"])
    }

    @Test func refusedPaneCloseFails() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c-close", status: .rejected, errorCode: "terminal_busy", errorMessage: "busy") }
        let m = await tracedModel(c)
        await m.requestClosePane("m1", "p1")
        #expect(c.traces.first == "begin pane.close tr1")
        #expect(c.carried == ["pane.close tr1"])
        #expect(c.traces.last?.hasPrefix("end tr1 failed") == true)
    }

    @Test func newTabWithAnAgentTracesTheLaunchToItsFirstStop() async {
        let c = managedClient(extra: ["agent.launch", "launch.answer", "launch.send"]) {
            $0.runtimes[0].launchers = [LauncherInfo(agent: "claude", name: "Claude Code")]
        }
        c.submitResult = created
        let m = await tracedModel(c)
        m.offersAgentPick = true
        m.select(rowId: "n-w1")
        await settle { c.traces.contains("begin pane.open tr1") }
        m.traces.terminalPainted(machineId: "m1", terminalId: "x3")
        await m.newTab(in: w1)
        m.selectAgentPick("claude")
        await m.submitAgentPick()
        #expect(c.traces.suffix(2) == ["begin tab.create tr2", "begin agent.start tr3"])
        #expect(c.carried.suffix(2) == ["tab.create tr2", "agent.launch tr3"], "each request carries its own action's trace")
        await change(c, m) { addNewTab(&$0, launch: launch(.starting)) }
        #expect(c.traces.contains("event tr3 launch.starting") && !c.traces.contains { $0.hasPrefix("end tr3") })
        // The pane's chat page drew the launch: the create ends; the launch goes on to its first stop.
        m.traces.panePainted(machineId: "m1", paneId: "p9")
        #expect(c.traces.contains("end tr2 done painted") && c.traces.contains("event tr3 painted"))
        await change(c, m) { cat in cat.terminals[cat.terminals.count - 1].launch = launch(.asking) }
        #expect(c.traces.suffix(2) == ["event tr3 launch.asking", "end tr3 done launch.asking"])

        // The ask answered from the page: until the launch left `asking`.
        let answer = m.traces.pageBegin("launch.answer", page: "pg", machineId: "m1", paneId: "p9")
        _ = await TraceScope.$id.withValue(answer) {
            await m.submitLaunchCommand("launch.answer", machineId: "m1", paneId: "p9", input: [:], done: { _ in })
        }
        m.traces.pageAnswered(answer, refused: nil)
        #expect(c.carried.last == "launch.answer tr4")
        await change(c, m) { cat in cat.terminals[cat.terminals.count - 1].launch = launch(.ready) }
        #expect(c.traces.last == "end tr4 done launch.ready")
    }

    @Test func paneOpenEndsAtItsFirstScreenOrAtOnceWhenItWasDrawn() async {
        let c = managedClient()
        let m = await tracedModel(c)
        m.select(rowId: "n-w1")
        await settle { c.traces.contains("begin pane.open tr1") }
        #expect(m.traces.viewTrace(machineId: "m1", tabId: "t2") == "tr1", "the tab's view opens for it")
        m.traces.terminalPainted(machineId: "m1", terminalId: "x3")
        #expect(c.traces == ["begin pane.open tr1", "end tr1 done painted"])
        // Switched to t1 (p1) before anything was drawn, then to p2: the first is left.
        m.window.selectTab("t1", in: "w1")
        await settle { c.traces.contains { $0.hasPrefix("begin pane.open tr2") } }
        m.traces.isDrawn = { _, p in p == "p2" }
        m.window.focusPane("p2", in: "t1")
        await settle { c.traces.contains("end tr3 done cached") }
        #expect(c.traces.suffix(4) == ["end tr2 cancelled", "begin pane.open tr3", "event tr3 cache_shown", "end tr3 done cached"])
    }

    @Test func foregroundUntilConnectedCatalogAndDrawn() async {
        let c = managedClient()
        let m = await tracedModel(c)
        m.traces.foregrounded()
        #expect(c.traces == ["begin app.foreground tr1", "connect tr1"], "the reconnect's requests carry it")
        m.resumed()
        await settle { c.traces.contains("end tr1 done fresh") }
        #expect(c.traces == ["begin app.foreground tr1", "connect tr1", "event tr1 connected", "event tr1 catalog",
                             "event tr1 painted", "end tr1 done fresh"])
    }

    @Test func backgroundLeavesWhatIsUnderWay() async {
        let c = managedClient()
        let m = await tracedModel(c)
        m.select(rowId: "n-w1")
        await settle { c.traces.contains("begin pane.open tr1") }
        m.traces.backgrounded()
        #expect(c.traces == ["begin pane.open tr1", "end tr1 cancelled"])
    }

    @Test func coldStartUntilTheFirstListIsDrawn() async {
        let c = managedClient()
        c.coldStart = "tr0"
        let m = await tracedModel(c)
        await settle { c.traces.contains("end tr0 done painted") }
        #expect(c.traces.prefix(2) == ["event tr0 connected", "end tr0 done painted"])
        _ = m
    }
}

@Suite("Latency traces of the chat page's taps") @MainActor
struct PageTraceTests {
    /// A model with p2's conversation `conv` watched through `conv` (gate held by `gate`).
    private func chat(gate: String? = nil) async -> (FakeClient, AppModel, FakeConversation, ChatSession) {
        let c = managedClient()
        let conv = FakeConversation()
        let caps = gate.map { #"{"gate_command":"\#($0)"}"# } ?? "{}"
        conv.head = ConversationHeaderValue(conversationId: "conv", agentKind: "claude", generation: "g1", revision: "1", hasMore: false,
                                            indexState: "ready", itemCount: 0, conversationJSON: "{}", turnsJSON: "[]", capabilitiesJSON: caps)
        c.conversation = conv
        let m = await tracedModel(c)
        let s = m.chats.session(machineId: "m1", conversationId: "conv")!
        s.refresh()
        return (c, m, conv, s)
    }

    @Test func sendUntilTheRecordIsDrawnInItsPlace() async {
        let (c, m, conv, s) = await chat()
        let id = m.traces.pageBegin("message.send", page: "pg", machineId: "m1", paneId: "p2")
        let r = await TraceScope.$id.withValue(id) { await s.send("hello") }
        m.traces.pageAnswered(id, refused: nil, subject: r.commandId)
        #expect(conv.carried == ["send tr1"])
        m.traces.pagePainted(page: "pg", what: "message.send", subject: "other")
        #expect(c.traces == ["begin message.send tr1"], "another send's paint is not this one's")
        m.traces.pagePainted(page: "pg", what: "message.send", subject: "c1")
        #expect(c.traces == ["begin message.send tr1", "event tr1 painted", "end tr1 done shown"])
    }

    @Test func refusedSendFailsWithItsReason() async {
        let (c, m, _, s) = await chat()
        let id = m.traces.pageBegin("message.send", page: "pg", machineId: "m1", paneId: "p2")
        let r = await TraceScope.$id.withValue(id) { await s.send("/quit") }
        m.traces.pageAnswered(id, refused: r.receipt == "refused" ? r.reason : nil, subject: r.commandId)
        #expect(c.traces == ["begin message.send tr1", "end tr1 failed exits_agent"])
    }

    @Test func answerStopAndOlderEndOnTheirPaints() async {
        let (c, m, conv, s) = await chat()
        let answer = m.traces.pageBegin("request.answer", page: "pg", machineId: "m1", paneId: "p2", subject: "req-1")
        let stop = m.traces.pageBegin("agent.stop", page: "pg", machineId: "m1", paneId: "p2")
        let older = m.traces.pageBegin("history.older", page: "pg", machineId: "m1", paneId: "p2")
        TraceScope.$id.withValue(older) { s.loadEarlier() }
        m.traces.pagePainted(page: "other", what: "agent.stop")
        #expect(c.traces.count == 3, "another page's paint is not this page's")
        m.traces.pagePainted(page: "pg", what: "request.answer", subject: "req-1")
        m.traces.pagePainted(page: "pg", what: "agent.stop")
        m.traces.pagePainted(page: "pg", what: "history.older", items: 0)
        #expect(c.traces.suffix(3) == ["end \(answer!) done gone", "end \(stop!) done stopped", "end \(older!) done none"])
        _ = conv
    }

    @Test func olderMessagesRequestCarriesTheTrace() async {
        let (_, m, conv, s) = await chat()
        conv.head?.hasMore = true
        s.refresh()
        let older = m.traces.pageBegin("history.older", page: "pg", machineId: "m1", paneId: "p2")
        TraceScope.$id.withValue(older) { s.loadEarlier() }
        await settle { !conv.carried.isEmpty }
        #expect(conv.carried == ["older tr1"], "the task the load runs in keeps the trace")
    }

    @Test func unblockEndsWhenTheGateIsFree() async {
        let (c, m, conv, s) = await chat(gate: "cmd-9")
        let id = m.traces.pageBegin("command.unblock", page: "pg", machineId: "m1", paneId: "p2", subject: "cmd-9", conversationId: "conv")
        let error = await TraceScope.$id.withValue(id) { await s.resolve("cmd-9") }
        #expect(conv.carried == ["resolve tr1"])
        m.traces.unblockAnswered(id, error: error, capabilitiesJSON: s.header?.capabilitiesJSON)
        #expect(c.traces == ["begin command.unblock tr1"], "the gate still names the command")
        conv.head?.capabilitiesJSON = "{}"
        s.refresh()
        #expect(c.traces == ["begin command.unblock tr1", "end tr1 done freed"])
    }

    @Test func refusedUnblockFails() async {
        let (c, m, conv, s) = await chat(gate: "cmd-9")
        conv.resolveError = "not_found"
        let id = m.traces.pageBegin("command.unblock", page: "pg", machineId: "m1", paneId: "p2", subject: "cmd-9", conversationId: "conv")
        let error = await TraceScope.$id.withValue(id) { await s.resolve("cmd-9") }
        m.traces.unblockAnswered(id, error: error, capabilitiesJSON: s.header?.capabilitiesJSON)
        #expect(c.traces == ["begin command.unblock tr1", "end tr1 failed not_found"])
    }

    @Test func launchUnblockIsFreedOnceResolved() async {
        let (c, m, _, _) = await chat()
        let id = m.traces.pageBegin("command.unblock", page: "pg", machineId: "m1", paneId: "p9", subject: "cmd-3")
        let error = await TraceScope.$id.withValue(id) { await m.resolveLaunchCommand(machineId: "m1", commandId: "cmd-3") }
        m.traces.unblockAnswered(id, error: error, capabilitiesJSON: nil)
        #expect(c.carried.last == "command.resolve tr1")
        #expect(c.traces == ["begin command.unblock tr1", "end tr1 done freed"])
    }

    @Test func aClosedPageLeavesItsTraces() async {
        let (c, m, _, _) = await chat()
        _ = m.traces.pageBegin("agent.stop", page: "pg", machineId: "m1", paneId: "p2")
        m.traces.pageClosed(page: "pg")
        #expect(c.traces == ["begin agent.stop tr1", "end tr1 cancelled"])
    }

    @Test func wordsOnly() {
        #expect(TraceBook.word("Not Found/x") == "not_found_x")
        #expect(TraceBook.word("_x") == "xx")
        #expect(TraceBook.word("") == "error")
        #expect(TraceBook.word(String(repeating: "a", count: 80)).count == 64)
    }
}
