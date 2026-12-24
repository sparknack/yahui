import UIKit
import XCTest

/// The file sheet drawn by ZeroKit, on the files turn (`YAHUI_UITEST_DEMO_FILES`: links to code at a line, a long
/// table with wide rows, Markdown, a picture, a file too large to view, one that reads slowly, one whose first read
/// fails, one that does not exist): what each shows, scrolling by the system, opening at a line, Loading and Retry,
/// the sheet's swipe down, and the Changes sheet's diff.
extension ZeroKitTouchChatTests {
    /// The viewer's reading (`key=value`).
    func viewerState() -> [String: String] {
        let value = wait(el("fileViewer.zerokit.state"), 5, "the viewer's reading").value as? String ?? ""
        print("viewer state: \(value)")
        var d: [String: String] = [:]
        for part in value.split(separator: " ") {
            let kv = part.split(separator: "=", maxSplits: 1)
            if kv.count == 2 { d[String(kv[0])] = String(kv[1]) }
        }
        return d
    }

    /// The files turn open in the ZeroKit chat, its last link drawn.
    @discardableResult
    func openFiles(theme: String = "light", arguments: [String] = []) -> XCUIElement {
        let chat = openChat(["YAHUI_UITEST_DEMO_FILES": "1"], theme: theme, arguments: arguments)
        XCTAssertTrue(waitFor(10) { self.region("link:Sources/Meadow/Gone.swift", in: self.state()) != nil }, "the files turn's links")
        atRest(chat)
        return chat
    }

    /// The link `link` tapped: the file sheet with the viewer drawn by ZeroKit, no page.
    @discardableResult
    func openLink(_ link: String) -> XCUIElement {
        guard let r = region("link:" + link, in: state()) else {
            XCTFail("no link \(link)")
            return el("fileSheet")
        }
        point(CGPoint(x: r.minX + min(24, r.width / 2), y: r.midY)).tap()
        let viewer = wait(el("fileViewer.zerokit"), 8, "the ZeroKit viewer in the file sheet")
        XCTAssertFalse(app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch.exists, "no viewer page")
        return viewer
    }

    func closeSheet() {
        el("fileSheet.close").tap()
        XCTAssertTrue(el("fileViewer.zerokit").waitForNonExistence(timeout: 5), "Done closes the sheet")
    }

    /// The viewer once its reading stops changing (scroll offsets and frames).
    @discardableResult
    func viewerAtRest(_ timeout: TimeInterval = 6) -> [String: String] {
        var last = viewerState()
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            Thread.sleep(forTimeInterval: 0.3)
            let now = viewerState()
            if now["y"] == last["y"], now["x"] == last["x"], now["moving"] == "0", now["kind"] == last["kind"] { return now }
            last = now
        }
        XCTFail("the viewer did not come to rest within \(timeout) s")
        return last
    }

    /// Each kind of file and state in the sheet, for the pictures (`v-*`).
    private func lookPass(_ theme: String) {
        openFiles(theme: theme)
        let t = "-" + theme
        let shows: [(String, String, String)] = [
            ("Sources/Meadow/Store.swift#L4", "text", "v-code"), ("/Users/example/src/meadow/Sources/Meadow/Table.swift#L60", "text", "v-table"),
            ("README.md", "markdownSource", "v-markdown"), ("docs/layout.png", "image", "v-image"),
            ("docs/dump.log", "message:too_large:-", "v-too-large"), ("Sources/Meadow/Gone.swift", "message:not_found:-", "v-not-found"),
            ("Sources/Meadow/Flaky.swift", "message:unavailable:retry", "v-retry"),
        ]
        for (link, kind, name) in shows {
            openLink(link)
            XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == kind }, "\(link) shows \(kind): \(viewerState())")
            viewerAtRest()
            Thread.sleep(forTimeInterval: 0.5)
            shot(name + t)
            closeSheet()
        }
        openLink("Sources/Meadow/Slow.swift")
        XCTAssertEqual(viewerState()["kind"], "loading", "a slow read shows Loading")
        shot("v-loading" + t)
        closeSheet()
    }

    /// The sheet bar's menu: Markdown's Preview and Source, Wrap Lines (no sideways scrolling while on).
    private func menuPass(_ theme: String) {
        openFiles(theme: theme)
        func choose(_ item: String) {
            wait(el("fileSheet.menu"), 5, "the sheet's menu").tap()
            wait(app.buttons[item], 5, item).tap()
        }
        openLink("README.md")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "markdownSource" }, "Markdown opens as its source")
        choose("Preview")
        XCTAssertTrue(waitFor(5) { self.viewerState()["kind"] == "markdownPreview" }, "Preview: \(viewerState())")
        viewerAtRest()
        Thread.sleep(forTimeInterval: 0.5)
        shot("v-markdown-preview-" + theme)
        choose("Source")
        XCTAssertTrue(waitFor(5) { self.viewerState()["kind"] == "markdownSource" }, "back to the source")
        closeSheet()

        openLink("/Users/example/src/meadow/Sources/Meadow/Table.swift#L60")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "text" })
        XCTAssertGreaterThan(num(viewerAtRest(), "maxx"), 50, "rows wider than the sheet")
        choose("Wrap Lines")
        XCTAssertTrue(waitFor(5) { self.num(self.viewerState(), "maxx") == 0 }, "wrapped: nothing to scroll sideways")
        let wrapped = viewerAtRest()
        XCTAssertTrue((40...62).contains(int(wrapped["top"])), "the line shown first stays: \(wrapped)")
        Thread.sleep(forTimeInterval: 0.5)
        shot("v-wrapped-" + theme)
        choose("Wrap Lines")
        XCTAssertTrue(waitFor(5) { self.num(self.viewerState(), "maxx") > 50 }, "unwrapped again")
        closeSheet()
    }

    func testViewerMenuLight() { menuPass("light") }
    func testViewerMenuDark() { menuPass("dark") }

    func testViewerLooksLight() { lookPass("light") }
    func testViewerLooksDark() { lookPass("dark") }

    /// The system scrolls the file: a slow drag moves it with the finger; a fling decelerates and goes past the end
    /// and back; sideways only along a sideways drag (the direction locked per drag); the file opens at its link's
    /// line; at its top a drag down is the sheet's (a short one lets it go back, a long one takes it away), away from it
    /// the drag scrolls; while the sheet is up only the viewer scrolls to its top on a status bar tap.
    func testViewerScrollsAndOpensAtALine() {
        openFiles()
        let viewer = openLink("/Users/example/src/meadow/Sources/Meadow/Table.swift#L60")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "text" })
        let opened = viewerAtRest()
        let top = int(opened["top"])
        XCTAssertTrue((40...60).contains(top), "opened with line 60 on screen near the top: \(opened)")
        XCTAssertGreaterThan(num(opened, "y"), 100, "scrolled to it")
        XCTAssertEqual(num(opened, "h"), num(opened, "max") + num(opened, "vh"), accuracy: 1, "the content is the file's height")
        XCTAssertGreaterThan(num(opened, "maxx"), 50, "rows wider than the sheet")
        XCTAssertEqual(num(opened, "ch"), num(opened, "vh"), accuracy: 1, "the canvas fills the viewer")

        // A slow drag up: the content follows the finger.
        let f = viewer.frame
        let lower = point(CGPoint(x: f.midX, y: f.minY + f.height * 0.7)), upper = point(CGPoint(x: f.midX, y: f.minY + f.height * 0.3))
        lower.press(forDuration: 0.05, thenDragTo: upper, withVelocity: .slow, thenHoldForDuration: 0.3)
        let dragged = viewerAtRest()
        let travel = Double(f.height) * 0.4
        XCTAssertEqual(num(dragged, "y") - num(opened, "y"), travel, accuracy: travel * 0.2, "moved with the finger")
        XCTAssertEqual(num(dragged, "x"), 0, accuracy: 0.5, "not sideways")
        shot("v-s1-dragged")

        // Flings to the end: past it and back.
        for _ in 0..<4 { viewer.swipeUp(velocity: .fast) }
        let end = viewerAtRest(8)
        XCTAssertEqual(num(end, "y"), num(end, "max"), accuracy: 0.5, "at the end")
        XCTAssertGreaterThan(num(end, "pastEnd"), 1, "past the end while bouncing")
        shot("v-s2-end")

        // Sideways: a drag left moves the rows only sideways; a drag at a slant that starts upward stays vertical.
        let y = f.minY + f.height * 0.5
        point(CGPoint(x: f.width * 0.8, y: y)).press(forDuration: 0.05, thenDragTo: point(CGPoint(x: f.width * 0.3, y: y + 12)),
                                                     withVelocity: .slow, thenHoldForDuration: 0.3)
        let side = viewerAtRest()
        XCTAssertGreaterThan(num(side, "x"), 80, "moved sideways")
        XCTAssertEqual(num(side, "y"), num(end, "y"), accuracy: 0.5, "and not up or down")
        shot("v-s3-sideways")
        point(CGPoint(x: f.midX, y: y + 120)).press(forDuration: 0.05, thenDragTo: point(CGPoint(x: f.midX + 20, y: y - 80)),
                                                   withVelocity: .slow, thenHoldForDuration: 0.3)
        let slant = viewerAtRest()
        XCTAssertEqual(num(slant, "x"), num(side, "x"), accuracy: 0.5, "a mostly vertical drag does not move sideways")

        // Back to the start (flings only while away from it: at the top a fling down is the sheet's): past it and back.
        for _ in 0..<6 where num(viewerState(), "y") > 0.5 { viewer.swipeDown(velocity: .fast) }
        let start = viewerAtRest(8)
        XCTAssertEqual(num(start, "y"), 0, accuracy: 0.5, "at the start")
        XCTAssertGreaterThan(num(start, "pastStart"), 1, "past the start while bouncing")
        XCTAssertEqual(start["stt"], "ZeroKitTouchViewerScrollView", "a status bar tap scrolls only the viewer, not the chat under the sheet")

        // At the top a short drag down is the sheet's: the file does not move, and the sheet goes back when let go.
        upper.press(forDuration: 0.05, thenDragTo: point(CGPoint(x: f.midX, y: f.minY + f.height * 0.3 + 70)), withVelocity: .slow, thenHoldForDuration: 0.2)
        let short = viewerAtRest()
        XCTAssertTrue(el("fileViewer.zerokit").exists, "a short drag lets the sheet go back")
        XCTAssertEqual(short["drags"], start["drags"], "the file did not take the drag")
        XCTAssertEqual(num(short, "y"), 0, accuracy: 0.5, "still at the start")
        // A long one takes the sheet away.
        upper.press(forDuration: 0.05, thenDragTo: point(CGPoint(x: f.midX, y: f.maxY - 20)), withVelocity: .default, thenHoldForDuration: 0)
        XCTAssertTrue(el("fileViewer.zerokit").waitForNonExistence(timeout: 5), "a drag down at the top takes the sheet away")

        // Away from the top the same drag scrolls.
        openLink("/Users/example/src/meadow/Sources/Meadow/Table.swift#L60")
        let again = viewerAtRest()
        upper.press(forDuration: 0.05, thenDragTo: lower, withVelocity: .slow, thenHoldForDuration: 0.3)
        let down = viewerAtRest()
        XCTAssertTrue(el("fileViewer.zerokit").exists, "the sheet stays")
        XCTAssertLessThan(num(down, "y"), num(again, "y") - 60, "the drag scrolled the file")
        closeSheet()
    }

    /// Loading, then the file; a read that fails offers Retry, a finger-sized button, which reads again.
    func testViewerLoadingAndRetry() {
        openFiles()
        openLink("Sources/Meadow/Slow.swift")
        XCTAssertEqual(viewerState()["kind"], "loading", "Loading while the read runs")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "text" }, "then the file")
        closeSheet()

        openLink("Sources/Meadow/Flaky.swift")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "message:unavailable:retry" }, "the failed read offers Retry")
        let s = viewerState()
        let part = (s["regions"] ?? "").split(separator: ";").first { $0.hasPrefix("viewer-msg-retry@") }
        let n = part.map { $0.split(separator: "@")[1].split(separator: ",").compactMap { Double($0) } } ?? []
        XCTAssertEqual(n.count, 4, "the Retry button drawn: \(s["regions"] ?? "")")
        guard n.count == 4 else { return }
        XCTAssertGreaterThanOrEqual(n[3], 44, "Retry is finger sized")
        point(CGPoint(x: n[0] + n[2] / 2, y: n[1] + n[3] / 2)).tap()
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "text" }, "Retry read the file")
        XCTAssertEqual(viewerState()["lastTap"], "viewer-msg-retry")
        closeSheet()
    }

    /// The Changes sheet of meadow (its bench pane's menu): a file's unified diff drawn by ZeroKit in the sheet; only it
    /// scrolls to its top on a status bar tap; at its top a drag down takes the sheet away (light), Done closes it (dark).
    private func diffPass(_ theme: String) {
        let probe = openCompactionDiff(theme)
        Thread.sleep(forTimeInterval: 0.5)
        shot("v-diff-" + theme)
        wait(el("fileSheet.menu"), 5, "the sheet's menu").tap()
        XCTAssertTrue(wait(app.buttons["Copy Patch"], 5, "Copy Patch").exists)
        shot("v-diff-menu-" + theme)
        app.buttons["Copy Patch"].tap()
        XCTAssertEqual(viewerState()["stt"], "ZeroKitTouchViewerScrollView", "a status bar tap scrolls only the diff")
        if theme == "light" {
            let f = el("changesSheet.diff").frame
            point(CGPoint(x: f.midX, y: f.minY + f.height * 0.3)).press(forDuration: 0.05, thenDragTo: point(CGPoint(x: f.midX, y: f.maxY - 20)),
                                                                       withVelocity: .default, thenHoldForDuration: 0)
        } else {
            el("changesSheet.close").tap()
        }
        XCTAssertTrue(probe.waitForNonExistence(timeout: 5), "the sheet closed")
    }

    /// The Changes sheet of meadow open on Compaction.swift's unified diff, at rest; the viewer's reading.
    @discardableResult
    func openCompactionDiff(_ theme: String) -> XCUIElement {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", theme]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        app.showHomeTab("Settings")
        wait(el("settings.appearance"), 10, "Settings › Appearance").tap()
        wait(app.buttons["ZeroKit"], 5, "the ZeroKit segment").tap()
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.showHomeTab("Machines")
        wait(el("home.row.meadow"), 15, "meadow on studio").tap()
        wait(el("pane.map"), 10, "the pane button").tap()
        wait(el("pane.menu.changes"), 5, "the pane menu's Changes").tap()
        wait(el("changesSheet.row.Sources/Meadow/Compaction.swift"), 10, "Compaction.swift listed").tap()
        // The page names the viewer `changesSheet.diff`; its reading keeps the viewer's name.
        let probe = wait(el("fileViewer.zerokit.state"), 8, "the diff drawn by ZeroKit")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "diff" }, "a diff: \(viewerState())")
        XCTAssertFalse(app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch.exists, "no viewer page")
        viewerAtRest()
        return probe
    }

    func testViewerDiffLight() { diffPass("light") }
    func testViewerDiffDark() { diffPass("dark") }
}
