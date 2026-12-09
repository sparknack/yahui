import Foundation
import Testing
@testable import AppState

/// A watched conversation that still works (a background command after a final-looking message,
/// `working` with `background_work`) is shown as working in the Agents rows and on the phone, even
/// while the backend's status says idle; an unwatched one keeps the backend's status.
@MainActor @Suite struct LiveWorkingTests {
    @Test func aWatchedConversationThatWorksIsNotShownIdle() async {
        let c = zoomClient()
        let m = await startedModel(c)
        let cat = m.catalog.catalog("m1")!
        let t = cat.terminals[1]
        #expect(t.chatBinding?.conversationId == "conv-2")
        let row = SidebarRow(id: "a2", kind: .agent, title: "claude", machineId: "m1", runtimeId: "r1", terminalId: t.id,
                             status: SidebarRowStatus(state: "idle", attention: false, terminalId: t.id))
        var idle = t
        idle.status = "idle"
        // Not watched (or not working): the backend's idle.
        #expect(m.withLiveStatus(row).status?.state == "idle")
        #expect(m.withRequests(idle, machineId: "m1").status == "idle")
        // The live state says working.
        #expect(ChatSession.liveWorking(liveJSON: #"{"activity":{"state":"working","reason":"background_work"}}"#))
        #expect(!ChatSession.liveWorking(liveJSON: #"{"activity":{"state":"idle"}}"#))
        m.chats.setWorking(true, key: ChatStore.key("m1", "conv-2"))
        #expect(m.withLiveStatus(row).status?.state == "working")
        #expect(SidebarCaption.of(m.withLiveStatus(row), showAgentStatus: true)?.hasSuffix("working") == true)
        #expect(m.withRequests(idle, machineId: "m1").status == "working")
        m.chats.setWorking(false, key: ChatStore.key("m1", "conv-2"))
        #expect(m.withLiveStatus(row).status?.state == "idle")
    }

    /// A shape seen with agy: two commands of a turn three turns back still run (background
    /// tasks) under two later finished turns. The source's live state (yahui-agents
    /// `running_work`, tests/running_work.rs) says working with `background_work`; the Agents row
    /// reads working from it, idle once both tasks ended.
    @Test func workThreeTurnsBackKeepsTheRowWorking() async {
        let live = #"{"activity":{"state":"working","label":"background_work","observed_at":"2026-01-01T10:00:00Z"},"requests":[],"queue":[],"#
            + #""tasks":[{"id":"c/task-2","kind":"background_shell","state":"running","launched_by":"t:1.0"},"#
            + #"{"id":"c/task-3","kind":"background_shell","state":"running","launched_by":"t:1.1"}]}"#
        #expect(ChatSession.liveWorking(liveJSON: live))
        let ended = #"{"activity":{"state":"idle","observed_at":"2026-01-01T10:05:00Z"},"requests":[],"queue":[],"#
            + #""tasks":[{"id":"c/task-2","kind":"background_shell","state":"completed","launched_by":"t:1.0"},"#
            + #"{"id":"c/task-3","kind":"background_shell","state":"failed","launched_by":"t:1.1"}]}"#
        #expect(!ChatSession.liveWorking(liveJSON: ended))
        let c = zoomClient()
        let m = await startedModel(c)
        let t = m.catalog.catalog("m1")!.terminals[1]
        let row = SidebarRow(id: "a2", kind: .agent, title: "agy", machineId: "m1", runtimeId: "r1", terminalId: t.id,
                             status: SidebarRowStatus(state: "idle", attention: false, terminalId: t.id))
        m.chats.setWorking(ChatSession.liveWorking(liveJSON: live), key: ChatStore.key("m1", "conv-2"))
        #expect(m.withLiveStatus(row).status?.state == "working")
        #expect(m.withLiveStatus(row).status?.reason == "background_work")
        m.chats.setWorking(ChatSession.liveWorking(liveJSON: ended), key: ChatStore.key("m1", "conv-2"))
        #expect(m.withLiveStatus(row).status?.state == "idle")
    }
}
