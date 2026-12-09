import AppState
import Foundation
import Testing
@testable import ChatHost

/// The iPhone's sub-agent sheet when its conversation cannot be watched: the sheet's page is told
/// why (it said "Loading…" forever before), and a reopen tries again.
@Suite("Sub-agent sheet") @MainActor
struct SubagentSheetTests {
    @Test func aWatchThatCannotStartIsAFailureNotAnEndlessLoad() {
        let sheets = SubagentSheets()
        let e = SubagentSheets.Entry(machineId: "m1", parentPaneId: "p1", conversationId: "child-1", title: "Review", state: "running")
        // No connection to the machine: no session, and the reason the page shows.
        let m = AppModel(storage: MemoryStorage())
        #expect(sheets.session(e, model: m) == nil)
        #expect(sheets.failure(e)?.isEmpty == false)
        // Closed: the failure is forgotten (a reopen tries again).
        sheets.closeAll()
        #expect(sheets.failure(e) == nil)
    }

    /// The failure came before the page was ready (the sheet's watch failed at once, its page still
    /// loading): what was sent then was dropped, so every `ready` tells it again after the page's reset.
    @Test func aFailureBeforeTheReadyPageIsToldAfterTheReset() {
        let c = ChatWebController(machineId: "m1", paneId: "sub:child-1", model: AppModel(storage: MemoryStorage()))
        var sent: [String] = []
        c.evaluated = { sent.append($0) }
        c.showFailure("No such conversation")
        #expect(sent.isEmpty, "the page is not ready: nothing sent")
        c.showFailure("No such conversation")
        let closed = "yahuiChat.closed(\(ChatWebController.js("No such conversation")))"
        for _ in 0..<2 {  // the page ready, then loaded again (its web content reloaded)
            sent = []
            c.receive(["type": "ready"])
            let reset = sent.lastIndex { $0.hasPrefix("yahuiChat.reset(") }
            let told = sent.lastIndex(of: closed)
            #expect(reset != nil && told != nil && told! > reset!, "the failure after the reset: \(sent)")
        }
    }

    @Test func theReasonOfAWatchError() {
        #expect(SubagentSheets.reason(ChatSendError(code: "not_found", message: "No such conversation")) == "No such conversation")
    }
}
