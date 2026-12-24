import UIKit
import XCTest

/// Audio and video in the file sheet drawn by ZeroKit, and what the sheet's bar offers beside the menu: the system's
/// player over the viewer's stage; a file the device can't play shows why with Retry; a diff's previous and next change
/// in the bar; Copy File in a file's menu.
extension ZeroKitTouchChatTests {
    /// The player's frame on the screen as the viewer reports it (`player=x,y,w,h`), nil while none is shown.
    func playerRect(_ s: [String: String]) -> CGRect? {
        let v = (s["player"] ?? "-").split(separator: ",").compactMap { Double($0) }
        guard v.count == 4 else { return nil }
        return CGRect(x: v[0], y: v[1], width: v[2], height: v[3])
    }

    /// A second of silence: the system's player over the viewer, inset from its sides and its top and above the safe
    /// area's bottom; a file of no format as audio: why it can't play, with Retry, and no player over it.
    private func viewerMediaPass(_ theme: String) {
        openFiles(theme: theme)
        let viewer = openLink("docs/silence.wav")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "media" }, "a media tab: \(viewerState())")
        var player = CGRect.null
        XCTAssertTrue(waitFor(5) { player = self.playerRect(self.viewerState()) ?? .null; return !player.isNull },
                      "the player: \(viewerState())")
        let f = viewer.frame
        XCTAssertEqual(player.minX, f.minX + 12, accuracy: 0.5, "\(player) in \(f)")
        XCTAssertEqual(player.maxX, f.maxX - 12, accuracy: 0.5, "\(player) in \(f)")
        XCTAssertEqual(player.minY, f.minY + 12, accuracy: 0.5, "\(player) in \(f)")
        XCTAssertLessThan(player.maxY, f.maxY - 12 - 20, "above the safe area's bottom: \(player) in \(f)")
        XCTAssertTrue(el("viewer.player").exists, "the system's player")
        Thread.sleep(forTimeInterval: 1)
        shot("vmedia-01-audio-" + theme)
        closeSheet()

        openLink("docs/noise.wav")
        XCTAssertTrue(waitFor(10) { self.viewerState()["kind"] == "message:mediaFailed:retry" }, "it can't play: \(viewerState())")
        let s = viewerAtRest()
        XCTAssertEqual(s["player"], "-", "no player over the message: \(s)")
        XCTAssertTrue((s["regions"] ?? "").contains("viewer-msg-retry"), "Retry: \(s)")
        shot("vmedia-02-cannot-play-" + theme)
        closeSheet()
    }

    func testViewerPlaysMediaLight() { viewerMediaPass("light") }
    func testViewerPlaysMediaDark() { viewerMediaPass("dark") }

    /// A file's menu offers Copy File and its bar no change steps; a diff's bar steps to its previous and next change.
    func testViewerCopiesTheFileAndStepsThroughChanges() {
        openFiles()
        openLink("Sources/Meadow/Store.swift#L4")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "text" })
        XCTAssertFalse(el("fileViewer.nextChange").exists, "no change steps for a file")
        wait(el("fileSheet.menu"), 5, "the sheet's menu").tap()
        wait(app.buttons["Copy File"], 5, "Copy File in the menu").tap()
        XCTAssertTrue(app.buttons["Copy File"].waitForNonExistence(timeout: 3), "the menu closed")
        closeSheet()

        let probe = openCompactionDiff("light")
        wait(el("fileViewer.nextChange"), 5, "Next Change in the bar").tap()
        wait(el("fileViewer.previousChange"), 5, "Previous Change in the bar").tap()
        XCTAssertEqual(viewerAtRest()["kind"], "diff")
        shot("vdiff-steps")
        el("changesSheet.close").tap()
        XCTAssertTrue(probe.waitForNonExistence(timeout: 5), "the sheet closed")
    }
}
