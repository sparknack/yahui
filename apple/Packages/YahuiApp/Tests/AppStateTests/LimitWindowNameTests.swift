import Foundation
import Testing
@testable import AppState

/// The chat page's usage-limit banner names the limit's window as the sidebar's usage meter does: the header the
/// view gets carries `window_names`, the window of `live.limit` named by `UsageMeters.name` (one rule for both).
@Suite struct LimitWindowNameTests {
    static func names(_ live: String?) -> [String: String]? {
        let h = ConversationHeaderValue(conversationId: "c1", agentKind: "claude", generation: "g1", revision: "1", liveJSON: live)
        let obj = (try? JSONSerialization.jsonObject(with: Data(ChatSession.headerJSON(h).utf8))) as? [String: Any]
        return obj?["window_names"] as? [String: String]
    }

    @Test func theLimitsWindowIsNamedAsTheUsageMeterNamesIt() {
        #expect(Self.names(#"{"activity":{"state":"idle"},"limit":{"window":"five_hour","resets_at":"2030-01-01T16:00:00Z"}}"#) == ["five_hour": "5-hour"])
        #expect(Self.names(#"{"limit":{"window":"seven_day"}}"#) == ["seven_day": "Weekly"])
        #expect(Self.names(#"{"limit":{"window":"300m"}}"#) == ["300m": "5-hour"])
        #expect(Self.names(#"{"limit":{"window":"primary"}}"#) == ["primary": "primary"], "a word that says no length stays as it is")
        #expect(Self.names(#"{"limit":{"window":"five_hour"}}"#)?["five_hour"] == UsageMeters.name("five_hour"), "the meter's own rule")
        #expect(Self.names(#"{"limit":{"message":"x"}}"#) == [:], "a limit without a window")
        #expect(Self.names(#"{"activity":{"state":"idle"}}"#) == [:], "no limit")
        #expect(Self.names(nil) == [:], "no live state")
        // A live state given apart from the header's own: named from it.
        let h = ConversationHeaderValue(conversationId: "c1", agentKind: "codex", generation: "g1", revision: "1", liveJSON: nil)
        let obj = (try? JSONSerialization.jsonObject(with: Data(ChatSession.headerJSON(h, live: #"{"limit":{"window":"10080m"}}"#).utf8))) as? [String: Any]
        #expect(obj?["window_names"] as? [String: String] == ["10080m": "Weekly"])
    }
}
