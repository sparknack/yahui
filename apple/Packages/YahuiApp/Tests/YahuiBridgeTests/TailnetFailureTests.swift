import AppState
import Testing
import YahuiKit
@testable import YahuiBridge

/// A failed node call shows the node's own message (`Internal`); any other error its description.
@Suite("Tailnet failures")
struct TailnetFailureTests {
    @Test func theNodesOwnWords() {
        #expect(LiveTailnet.failure(.Internal(message: "control server unreachable")).message == "control server unreachable")
        let other = FfiError.Timeout(message: "timed out")
        #expect(LiveTailnet.failure(other).message == "\(other)")
    }
}
