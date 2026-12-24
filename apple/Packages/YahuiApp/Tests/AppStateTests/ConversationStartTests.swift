import Foundation
import Testing
@testable import AppState

/// A start shows what was there last time (01.01 §6.5): a conversation's reading place is the client's (kept on this
/// device with the rows around it, so it holds after a restart), and a session's first state may be the one the client
/// kept, drawn as last seen until this run's first snapshot replaces it in place.
@Suite("A conversation at a start") @MainActor
struct ConversationStartTests {
    static let kept = #"{"following":false,"anchor":{"key":"i7","off":12}}"#

    @Test func theReadingPlaceIsTheClientsWithTheRowItIsIn() async {
        let c = PaneMoveWorkspaceTests.client()
        // Told in an earlier run: the client gives it back.
        c.places["m1/conv"] = (Self.kept, "i7")
        let m = await startedModel(c)
        #expect(m.chats.position(machineId: "m1", conversationId: "conv") == Self.kept)
        #expect(m.chats.position(machineId: "m1", conversationId: "other") == nil)
        m.chats.setPosition(#"{"following":false,"anchor":{"key":"i9","off":0}}"#, machineId: "m1", conversationId: "conv")
        #expect(c.places["m1/conv"]?.anchor == "i9", "the rows kept are cut around the row it is in")
        m.chats.setPosition(#"{"following":true}"#, machineId: "m1", conversationId: "conv")
        #expect(c.places["m1/conv"]?.place == #"{"following":true}"# && c.places["m1/conv"]?.anchor == nil, "at the bottom")
    }

    static func header(kept: Bool, revision: String) -> ConversationHeaderValue {
        ConversationHeaderValue(conversationId: "conv", agentKind: "claude", generation: "g1", revision: revision,
                                capabilitiesJSON: kept ? #"{"available":[],"unavailable":{"prompt.submit":"unreachable"}}"#
                                    : #"{"available":["prompt.submit"],"unavailable":{}}"#,
                                kept: kept)
    }

    @Test func theFirstStateIsTheKeptOneAndTheLiveOneReplacesItInPlace() {
        let h = FakeConversation()
        h.head = Self.header(kept: true, revision: "3")
        h.stamps = ["i1": "1", "i2": "1"]
        let s = ChatSession(machineId: "m1", conversationId: "conv", handle: h)
        #expect(s.holdsConversation, "held before any refresh")
        var reads: [String] = []
        s.onHeader = { reads.append($0) }
        var pushes: [ChatPush] = []
        s.sink = { pushes.append($0) }
        let upserts = pushes.flatMap { p -> [String] in if case .apply(_, let u, _) = p { return u } else { return [] } }
        #expect(Set(upserts) == [#"{"id":"i1","rev":"1"}"#, #"{"id":"i2","rev":"1"}"#], "the kept rows at once")
        #expect(pushes.contains(.composer(ComposerState(mode: "send", canSend: false, sendReason: "unreachable"))),
                "the message box as for a machine not connected")
        #expect(reads.isEmpty, "the kept state is no read of this run")

        // This run's first snapshot: the same generation, one answer more.
        pushes = []
        h.head = Self.header(kept: false, revision: "4")
        h.stamps["i3"] = "1"
        s.refresh()
        #expect(!pushes.contains(.reset), "replaced in place")
        #expect(pushes.contains { if case .apply(_, let u, let r) = $0 { return u == [#"{"id":"i3","rev":"1"}"#] && r.isEmpty } else { return false } },
                "only what changed")
        #expect(pushes.contains(.composer(ComposerState(mode: "send", canSend: true))))
        #expect(reads.count == 1)
    }

    /// Kept rows that are not current any more go by the usual rules: a row the live state no longer has is removed,
    /// and a conversation of another generation (it was reset) starts over.
    @Test func keptRowsThatAreNotCurrentGoByTheUsualRules() {
        let h = FakeConversation()
        h.head = Self.header(kept: true, revision: "3")
        h.stamps = ["i1": "1", "i2": "1"]
        let s = ChatSession(machineId: "m1", conversationId: "conv", handle: h)
        var pushes: [ChatPush] = []
        s.sink = { pushes.append($0) }
        pushes = []
        h.head = Self.header(kept: false, revision: "4")
        h.stamps = ["i1": "1"]
        s.refresh()
        #expect(!pushes.contains(.reset))
        #expect(pushes.contains { if case .apply(_, _, let r) = $0 { return r == ["i2"] } else { return false } }, "i2 is gone")
        let r = FakeConversation()
        r.head = Self.header(kept: true, revision: "3")
        r.stamps = ["i1": "1"]
        let t = ChatSession(machineId: "m1", conversationId: "conv", handle: r)
        var later: [ChatPush] = []
        t.sink = { later.append($0) }
        later = []
        var live = Self.header(kept: false, revision: "1")
        live.generation = "g2"
        r.head = live
        r.stamps = ["n1": "1"]
        t.refresh()
        #expect(later.first == .reset, "another generation: the view starts over")
    }

    /// A start: discovery has not settled and the machine is listed without a route. A pane bound to a conversation
    /// draws its chat (not the unreachable placeholder), and the session it opens holds what the client kept before
    /// any machine answered; once the machine is judged not reachable, what the session holds stays on screen.
    @Test func aStartDrawsThePanesChatWithTheKeptRowsBeforeTheMachineIsJudged() async {
        let c = managedClient {
            $0.terminals[2].chatBinding = .bound(conversationId: "conv", token: "t", agentKind: "claude", agentName: "Claude Code")
        }
        c.settled = false
        c.machineList = [MachineInfo(id: "m1", label: "mac", reachable: false)]
        let kept = FakeConversation()
        kept.head = Self.header(kept: true, revision: "3")
        kept.stamps = ["i1": "1"]
        c.conversation = kept
        let m = await startedModel(c)
        await settle { m.chatBinding("m1", "p3") != nil }
        #expect(m.paneMode("m1", "p3") == .chat)
        #expect(m.drawsChat("m1", "p3") && !m.chatUnreachable("m1", "p3"), "not judged yet: the chat, not the placeholder")
        #expect(m.chatSession("m1", "p3")?.holdsConversation == true, "the kept rows at once")
        c.settled = true
        c.send(.discoverySettled)
        await settle { m.connection.discoverySettled }
        #expect(m.connection.discoverySettled)
        #expect(m.drawsChat("m1", "p3"), "judged not reachable: what the session holds stays")
        kept.close()
    }
}
