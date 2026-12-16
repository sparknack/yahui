import Foundation
import Testing
@testable import AppState

@Suite("Unbound session verification") @MainActor
struct DaemonChatTests {
    @Test func verificationFailuresExplainRecovery() {
        #expect(ChatUnavailableText.verificationFailure(#"{"reason":"session_unreadable"}"#).contains("Widen"))
        #expect(ChatUnavailableText.verificationFailure(#"{"reason":"panel_not_seen"}"#).contains("input box"))
        #expect(ChatUnavailableText.verificationFailure(#"{"reason":"no_match"}"#).contains("record"))
        #expect(ChatUnavailableText.verificationFailure(nil) == L10n.t("chat.check.failed"))
    }

    @Test func chatToggleUsesRemedyAndSubmitsToTheSelectedTerminal() async {
        let c = managedClient {
            $0.terminals[0].agentKind = "example-agent"
            $0.terminals[0].chatBinding = .unavailable(reason: "awaiting_first_prompt", remedies: [ChatRemedy(kind: "verify_session")])
        }
        c.submitResult = { _ in SubmitOutcome(commandId: "verify-1", status: .accepted, resultJSON: #"{"outcome":"verified"}"#) }
        let m = await zoomModel(c)
        #expect(m.canToggleChat("m1", "p1") == .enabled)
        #expect(m.paneMode("m1", "p1") == .terminal)
        await m.identifyChatSession("m1", "p1")
        #expect(c.submits.count == 1)
        #expect(c.submits.first?.kind == "agent.verify_session")
        #expect(c.submits.first?.input == #"{"terminal_id":"x1"}"#)
        #expect(c.submits.first?.runtime == "r1")
    }

    @Test func missingRemedyAndAnInFlightCheckDoNotEnableTheToggle() async {
        let c = managedClient {
            $0.terminals[0].agentKind = "codex"
            $0.terminals[0].chatBinding = .unavailable(reason: "awaiting_first_prompt")
        }
        let m = await zoomModel(c)
        #expect(!m.canToggleChat("m1", "p1").isEnabled)
        m.checkingChatSessions.insert("m1:p1")
        await m.identifyChatSession("m1", "p1")
        #expect(c.submits.isEmpty)
    }
}
