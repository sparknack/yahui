import AppState
import Foundation
import SwiftUI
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

    /// The title bar's state chip has words for every task state of the protocol; a word this app does not
    /// know is shown as given; no state, no chip.
    @Test func theStateChipSaysEveryTaskState() {
        let words: [String?] = ["pending", "running", "waiting", "waiting_background", "unknown", "completed", "failed", "stopped", "interrupted",
                                "ended"]
            .map { SubagentSheets.stateText($0) }
        #expect(words == ["Starting", "Running", "Waiting for you", "Waiting on background work", "State unknown", "Done", "Failed",
                          "Stopped", "Interrupted", "Result unknown"])
        #expect(SubagentSheets.stateText("paused") == "paused")
        #expect(SubagentSheets.stateText(nil) == nil)
    }

    /// The chip's colour: an end whose outcome was not recorded (`ended`) is secondary, not the accent colour that
    /// reads as live; failed is red, completed green.
    @Test func theStateChipOfAnEndedTaskIsSecondary() {
        #expect(SubagentSheets.chipColor("ended") == .secondary)
        #expect(SubagentSheets.chipColor("failed") == .red)
        #expect(SubagentSheets.chipColor("completed") == .green)
        for s in ["running", "interrupted", nil] as [String?] { #expect(SubagentSheets.chipColor(s) == .accentColor, "\(s ?? "nil")") }
    }
}
