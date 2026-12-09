import AppState
import Testing
import YahuiKit
@testable import YahuiBridge

/// A content read refused with `content_stale` or `not_found` reaches the chat page as an image
/// whose bytes are gone; any other failure is one it could not read now.
@Suite("Content read errors")
struct ContentErrorTests {
    @Test func aStaleOrMissingReferenceIsGone() {
        for code in ["content_stale", "not_found"] {
            let e = LiveConversation.contentError(.Refused(code: code, message: "the body is gone", retry: "never"))
            #expect(e.code == code)
            #expect(e.contentGone, "\(code)")
        }
    }

    @Test func otherFailuresAreNotGone() {
        let refused = LiveConversation.contentError(.Refused(code: "forbidden", message: "no", retry: nil))
        #expect(refused.code == "forbidden")
        #expect(!refused.contentGone)
        let other = LiveConversation.contentError(.Internal(message: "bad base64"))
        #expect(other.code == "unavailable")
        #expect(!other.contentGone)
        #expect(!LiveConversation.contentError(.NoRoute(machineId: "machine-a")).contentGone)
    }
}
