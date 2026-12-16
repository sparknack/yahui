import UIKit
import XCTest

// Audio and video on the iPad, against the test stack as PadFlowTests, after its pairing (test1): the workspace
// chat-agents, whose folder holds media/ (ios_stack.py setup; a video without a sound track, so nothing is heard).
// The video opened from the inspector's Files plays in the viewer plate, the player over the page's media area
// (1); two fingers spreading on the picture take the viewer plate to the whole pane area (the plate pinch, not
// AVKit's) and pinching in brings it back (2); the player's full-screen button shows the system's full-screen
// player, and back from it the plate shows the player again with the plate pinch working (3).
// The players are read through the control directory (YAHUI_CTL, the debug build's bridge): a new word in
// `media.req`, answered in `media.out`.

final class PadMediaTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        try XCTSkipIf(env["YAHUI_CTL"] == nil, "no control directory (YAHUI_CTL)")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
        app.launchEnvironment["YAHUI_CTL"] = env["YAHUI_CTL"]
        // The rich tab as the stack set it up (PadFlowTests.setUp): its answer is a new `pad-reset.done`.
        if let dir = env["YAHUI_CTL"] {
            let before = stamp(dir + "/pad-reset.done")
            ctl("pad-reset", "")
            _ = waitFor(20) { self.stamp(dir + "/pad-reset.done") != before }
        }
        app.launch()
    }

    /// A file's identity and time (a file written again or replaced has another; none: "-").
    func stamp(_ path: String) -> String {
        guard let a = try? FileManager.default.attributesOfItem(atPath: path) else { return "-" }
        return "\(a[.systemFileNumber] ?? "") \((a[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0)"
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    func waitFor(_ t: TimeInterval = 15, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }

    var win: CGRect { app.windows.firstMatch.frame }
    func at(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x - win.minX, dy: y - win.minY))
    }

    func ctl(_ name: String, _ content: String) {
        guard let dir = env["YAHUI_CTL"] else { return }
        FileManager.default.createFile(atPath: dir + "/" + name, contents: Data(content.utf8))
    }

    /// The players as the app has them (`media.out` for a new word in `media.req`).
    func media() -> [String: Any] {
        guard let dir = env["YAHUI_CTL"] else { return [:] }
        let word = UUID().uuidString
        ctl("media.req", word)
        var out: [String: Any] = [:]
        _ = waitFor(5) {
            guard let d = FileManager.default.contents(atPath: dir + "/media.out"),
                  let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any], o["asked"] as? String == word else { return false }
            out = o
            return true
        }
        return out
    }

    /// The viewer that shows a player: what the app has of it, and its player's frame on the screen.
    func player() -> (info: [String: Any], host: [String: Any], frame: CGRect)? {
        guard let v = (media()["viewers"] as? [[String: Any]])?.first(where: { $0["shown"] is String }) else { return nil }
        let host = (v["host"] as? [String: Any]) ?? [:]
        let o = (host["overlay"] as? [Double]) ?? []
        let w = win
        return (v, host, o.count == 4 ? CGRect(x: w.minX + o[0], y: w.minY + o[1], width: o[2], height: o[3]) : .null)
    }

    func playing() -> Bool {
        guard let p = player()?.info else { return false }
        return (p["rate"] as? Double ?? 0) > 0 && (p["time"] as? Double ?? 0) > 0.3
    }

    var viewer: XCUIElement { app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch }

    /// chat-agents' rich tab, its open files closed, then the video opened from the inspector's Files; the
    /// inspector hidden again so the viewer plate is beside the panes.
    func openVideo() {
        let open = app.buttons["Open Invite…"]
        XCTAssertFalse(open.waitForExistence(timeout: 3), "the app paired with the stack first (PadFlowTests/test1)")
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        XCTAssertTrue(machines.waitForExistence(timeout: 10), "Home's tab bar at the sidebar's foot")
        machines.tap()
        let row = el("home.row.chat-agents")
        XCTAssertTrue(row.waitForExistence(timeout: 40), "the workspace in the sidebar")
        row.tap()
        let rich = app.descendants(matching: .any).matching(NSPredicate(format: "label == 'rich'")).firstMatch
        XCTAssertTrue(rich.waitForExistence(timeout: 15), "the tab strip with the workspace's tabs")
        rich.tap()
        // Files left open by an earlier test: each tab's close button at its trailing end (PadFlowTests.openRich).
        let fileTab = viewer.buttons.matching(NSPredicate(format: "label CONTAINS ' Close '")).firstMatch
        if viewer.waitForExistence(timeout: 3) {
            for _ in 0..<6 where fileTab.exists {
                let f = fileTab.frame
                at(f.maxX - 15, f.midY).tap()
                sleep(1)
            }
            XCTAssertTrue(waitFor(5) { !self.viewer.exists }, "the file viewer closed")
        }
        let show = app.buttons["Show Inspector"]
        if show.waitForExistence(timeout: 10) { show.tap() }
        let files = app.buttons.matching(NSPredicate(format: "label == 'Files'")).firstMatch
        XCTAssertTrue(files.waitForExistence(timeout: 10), "the inspector's Files tab")
        files.tap()
        let folder = el("files.row.media")
        XCTAssertTrue(folder.waitForExistence(timeout: 15), "the media folder in the tree")
        folder.tap()
        let clip = el("files.row.media/clip.mp4")
        XCTAssertTrue(clip.waitForExistence(timeout: 10), "the video in the tree")
        clip.tap()
        XCTAssertTrue(viewer.waitForExistence(timeout: 15), "the viewer plate")
        let hide = app.buttons["Hide Inspector"]
        if hide.waitForExistence(timeout: 2) { hide.tap(); sleep(1) }
        XCTAssertTrue(waitFor(30) { self.playing() }, "the player playing: \(media())")
    }

    // media-pad-1: the video plays in the viewer plate, the player over the viewer.
    func test1PlatePlays() throws {
        openVideo()
        let p = try XCTUnwrap(player(), "a player")
        XCTAssertFalse(p.frame.isNull || p.frame.isEmpty, "the player has a frame: \(p.info)")
        XCTAssertTrue(viewer.frame.insetBy(dx: -1, dy: -1).contains(p.frame), "over the viewer: \(p.frame) \(viewer.frame)")
        XCTAssertNotEqual(p.host["full_screen_up"] as? Bool, true, "inline, not full screen")
        shot("media-pad-1-playing")
    }

    // media-pad-2: two fingers spreading on the picture take the viewer plate to the whole pane area (the plate
    // pinch wins over AVKit's own pinch); pinching in brings it back. The system's full-screen player stays down.
    func test2PlatePinchOnThePicture() throws {
        openVideo()
        let picture = el("viewer.player")
        XCTAssertTrue(picture.waitForExistence(timeout: 5), "the player's view")
        let before = viewer.frame
        let tied = (player()?.host["tied_pinches"] as? Int) ?? 0
        picture.pinch(withScale: 3, velocity: 2)
        XCTAssertTrue(waitFor(5) { self.viewer.frame.width * self.viewer.frame.height > before.width * before.height * 1.3 },
                      "the viewer plate over the pane area: \(before) → \(viewer.frame) (AVKit pinches tied: \(tied))")
        XCTAssertNotEqual(media()["full_screen_up"] as? Bool, true, "not AVKit's full screen")
        XCTAssertNotNil(player(), "the player still over the viewer")
        shot("media-pad-2-pinched-out")
        picture.pinch(withScale: 0.35, velocity: -2)
        XCTAssertTrue(waitFor(5) { abs(self.viewer.frame.minX - before.minX) < 2 && abs(self.viewer.frame.width - before.width) < 2 },
                      "back where it was: now \(viewer.frame), before \(before) (the player's host: \(player()?.host ?? [:]))")
        let p = try XCTUnwrap(player(), "the player after the pinches")
        XCTAssertTrue(viewer.frame.insetBy(dx: -1, dy: -1).contains(p.frame), "over the viewer: \(p.frame) \(viewer.frame)")
    }

    /// AVKit's button whose label has one of `words`, over `area` (a tap on the picture shows the controls).
    func playerButton(_ words: [String], over area: CGRect) -> XCUIElement? {
        for _ in 0..<4 {
            for w in words {
                let found = app.buttons.matching(NSPredicate(format: "label CONTAINS[c] %@", w)).allElementsBoundByIndex
                    .first(where: { $0.isHittable && area.insetBy(dx: -2, dy: -2).contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY)) })
                if let found { return found }
            }
            at(area.midX, area.minY + area.height * 0.3).tap()
            sleep(1)
        }
        return nil
    }

    // media-pad-3: the full-screen button and back: the plate shows the player again, the window's plate pinch
    // working again (none left disabled).
    func test3FullScreenAndBack() throws {
        openVideo()
        let inline = try XCTUnwrap(player()?.frame, "the inline player")
        try XCTUnwrap(playerButton(["full screen"], over: inline), "AVKit's full-screen button").tap()
        XCTAssertTrue(waitFor(10) { self.media()["full_screen_up"] as? Bool == true }, "the full-screen player is up")
        shot("media-pad-3-full-screen")
        if let exit = playerButton(["exit full screen", "done", "close"], over: win) { exit.tap() } else { app.swipeDown(velocity: .fast) }
        XCTAssertTrue(waitFor(10) { self.media()["full_screen_up"] as? Bool == false }, "the full-screen player is gone")
        XCTAssertTrue(viewer.waitForExistence(timeout: 5), "the viewer plate again")
        XCTAssertTrue(waitFor(5) {
            guard let p = self.player() else { return false }
            return !p.frame.isNull && self.viewer.frame.insetBy(dx: -1, dy: -1).contains(p.frame) && (p.host["resting_pinches"] as? Int) == 0
        }, "the player over the viewer, the plate pinch on again: \(media())")
        shot("media-pad-3-back")
        let before = viewer.frame
        el("viewer.player").pinch(withScale: 3, velocity: 2)
        XCTAssertTrue(waitFor(5) { self.viewer.frame.width * self.viewer.frame.height > before.width * before.height * 1.3 },
                      "the plate pinch after full screen: \(before) → \(viewer.frame)")
        el("viewer.player").pinch(withScale: 0.35, velocity: -2)
        _ = waitFor(5) { abs(self.viewer.frame.width - before.width) < 2 }
    }
}
