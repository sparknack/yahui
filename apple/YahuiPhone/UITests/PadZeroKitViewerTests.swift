import UIKit
import XCTest

// The iPad's file viewer drawn by ZeroKit (Settings › Appearance › Renderer: ZeroKit) on the debug build's made-up
// fleet (YAHUI_UITEST_DEMO: meadow's files): a file picked in the inspector's Files opens in the viewer's plate, no
// viewer page. The viewer's bar holds the file's tab with its ✕, Maximize and ••• (Preview / Source, Find, Wrap Lines,
// Copy Patch, Copy Path); Find puts the find bar over the viewer's bottom, and what the bar and the keyboard under it
// cover is the viewer's room past the end; a long press selects a word with Copy in the edit menu; ✕ on the only tab
// closes the viewer. The viewer's reading: `fileViewer.zerokit.state` (ZeroKitTouchViewerAdapter.debugState).
// Screenshots (YAHUI_SHOTS): pad-viewer-*.

final class PadZeroKitViewerTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    var win: CGRect { app.windows.firstMatch.frame }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 10, _ what: String) -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), what)
        return e
    }

    /// The screen as the user sees it, upright, into `$YAHUI_SHOTS/<name>.png`.
    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        let image = XCUIScreen.main.screenshot().image
        let format = UIGraphicsImageRendererFormat()
        format.scale = image.scale
        let (w, h) = (image.size.width, image.size.height)
        let turn = (h > w) != (win.height > win.width)
        let out = UIGraphicsImageRenderer(size: turn ? CGSize(width: h, height: w) : image.size, format: format).image { c in
            let g = c.cgContext
            if turn, XCUIDevice.shared.orientation == .landscapeRight { g.translateBy(x: h, y: 0); g.rotate(by: .pi / 2) }
            else if turn { g.translateBy(x: 0, y: w); g.rotate(by: -.pi / 2) }
            image.draw(at: .zero)
        }
        try? out.pngData()?.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    /// The viewer's reading (`key=value`).
    func reading() -> [String: String] {
        let value = wait(el("fileViewer.zerokit.state"), 5, "the viewer's reading").value as? String ?? ""
        var d: [String: String] = [:]
        for part in value.split(separator: " ") {
            let kv = part.split(separator: "=", maxSplits: 1)
            if kv.count == 2 { d[String(kv[0])] = String(kv[1]) }
        }
        return d
    }

    func num(_ s: [String: String], _ key: String) -> Double { Double(s[key] ?? "") ?? .nan }

    var findCount: String { el("find.count").exists ? el("find.count").label : "-" }

    /// ZeroKit chosen in Settings › Appearance › Renderer, meadow shown, and `path` picked in the inspector's Files (its
    /// folders opened on the way): the viewer drawn by ZeroKit, no viewer page.
    @discardableResult
    func openFile(_ path: String, dark: Bool = false) -> XCUIElement {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", dark ? "dark" : "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        let settings = el("sidebar.settings")
        if !settings.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        wait(settings, 10, "the sidebar's Settings").tap()
        wait(el("settings.appearance"), 10, "Settings › Appearance").tap()
        wait(app.buttons["ZeroKit"], 5, "the Renderer setting on the iPad").tap()
        el("settings.done").tap()
        let allChip = el("sidebar.tab.all")
        if allChip.waitForExistence(timeout: 10) { allChip.tap() }
        wait(el("home.row.meadow"), 20, "meadow in the sidebar").tap()
        wait(app.buttons["Show Inspector"], 15, "Show Inspector in the tab row").tap()
        let tabs = wait(el("inspector.tabs"), 5, "the inspector's tabs")
        tabs.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Files'")).firstMatch.tap()
        let parts = path.split(separator: "/")
        for i in parts.indices.dropLast() {
            wait(el("files.row." + parts[...i].joined(separator: "/")), 10, "the folder \(parts[...i])").tap()
        }
        wait(el("files.row." + path), 10, "\(path) in Files").tap()
        let viewer = wait(el("fileViewer.zerokit"), 10, "the ZeroKit viewer in the viewer's plate")
        XCTAssertFalse(app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch.exists, "no viewer page")
        return viewer
    }

    /// A Markdown file: its source first, the preview from •••; the bar's tab with ✕ and the bar's controls finger
    /// sized; Maximize and Restore; ✕ on the only tab closes the viewer.
    private func panelPass(dark: Bool) {
        let t = dark ? "dark" : "light"
        let viewer = openFile("README.md", dark: dark)
        XCTAssertTrue(waitFor(8) { self.reading()["kind"] == "markdownSource" }, "README opens as its source: \(reading())")
        let tab = wait(el("fileViewer.tab.README.md"), 5, "the file's tab in the viewer's bar")
        XCTAssertLessThanOrEqual(tab.frame.maxY, viewer.frame.minY + 1, "the bar is above the viewer")
        for id in ["fileViewer.tab.close", "fileViewer.maximize", "fileViewer.menu"] {
            let f = wait(el(id), 5, id).frame
            XCTAssertTrue(f.width >= 44 && f.height >= 44, "\(id) is finger sized: \(f)")
        }
        XCTAssertEqual(reading()["stt"]?.contains("ZeroKitTouchViewerScrollView"), true, "the viewer scrolls to its top on a status bar tap")
        shot("pad-viewer-source-" + t)
        el("fileViewer.menu").tap()
        wait(app.buttons["Preview"], 5, "Preview in •••").tap()
        XCTAssertTrue(waitFor(5) { self.reading()["kind"] == "markdownPreview" }, "the preview: \(reading())")
        sleep(1)
        shot("pad-viewer-preview-" + t)
        let beside = viewer.frame
        el("fileViewer.maximize").tap()
        XCTAssertTrue(waitFor(5) { self.el("fileViewer.zerokit").frame.width > beside.width + 100 }, "Maximize: over the panes")
        sleep(1)
        shot("pad-viewer-maximized-" + t)
        el("fileViewer.maximize").tap()
        XCTAssertTrue(waitFor(5) { abs(self.el("fileViewer.zerokit").frame.width - beside.width) < 2 }, "Restore: beside them again")
        el("fileViewer.tab.close").tap()
        XCTAssertTrue(el("fileViewer.zerokit").waitForNonExistence(timeout: 5), "✕ on the only tab closes the viewer")
    }

    func testViewerPanelLight() { panelPass(dark: false) }
    func testViewerPanelDark() { panelPass(dark: true) }

    /// Find from •••: the find bar over the viewer's bottom, and its room past the end; next wraps; Done closes it. Then
    /// a long press on "threshold" selects it with Copy in the edit menu, which copies it.
    func testViewerFindsAndSelects() {
        let viewer = openFile("Sources/Meadow/Compaction.swift")
        XCTAssertTrue(waitFor(8) { self.reading()["kind"] == "text" }, "the file: \(reading())")
        el("fileViewer.menu").tap()
        wait(app.buttons["Find"], 5, "Find in •••").tap()
        let bar = wait(el("find.bar"), 5, "the find bar")
        let field = el("find.field")
        field.tap()
        field.typeText("threshold")
        XCTAssertTrue(waitFor(3) { self.findCount == "1 of 2" }, "two matches: \(findCount)")
        let f = viewer.frame
        XCTAssertTrue(bar.frame.minX >= f.minX - 1 && bar.frame.maxX <= f.maxX + 1 && bar.frame.maxY <= f.maxY + 1,
                      "the bar is over the viewer's bottom: \(bar.frame) in \(f)")
        // A docked keyboard (none shows while the Simulator takes a hardware keyboard): the bar above it, with the
        // shortcuts bar over the keys (UIKit's keyboard frame holds it, the runner's keyboard element does not).
        let keys = app.keyboards.firstMatch
        if keys.exists {
            XCTAssertTrue(waitFor(3) { bar.frame.maxY <= keys.frame.minY + 1 },
                          "the bar is above the keyboard: bar \(bar.frame), keyboard \(keys.frame), \(reading())")
        }
        var s: [String: String] = [:]
        XCTAssertTrue(waitFor(4) {
            s = self.reading()
            return abs(self.num(s, "insetBottom") - Double(viewer.frame.maxY - bar.frame.minY)) < 1.5
        }, "the bar and what is under it are room past the end: bar \(bar.frame), viewer \(viewer.frame), \(s)")
        shot("pad-viewer-find")
        el("find.next").tap()
        XCTAssertTrue(waitFor(2) { self.findCount == "2 of 2" }, "the second: \(findCount)")
        el("find.next").tap()
        XCTAssertTrue(waitFor(2) { self.findCount == "1 of 2" }, "next wraps: \(findCount)")
        el("find.done").tap()
        XCTAssertTrue(bar.waitForNonExistence(timeout: 3), "Done closes the bar")

        // "threshold" on the file's fourth line (rows 20 points high from 8 down, past the line numbers and the indent).
        viewer.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: 140, dy: 8 + 3.5 * 20)).press(forDuration: 1.0)
        XCTAssertNotEqual(reading()["sel"] ?? "none", "none", "the long press selected: \(reading())")
        let copy = app.descendants(matching: .any).matching(NSPredicate(
            format: "label == 'Copy' AND (elementType == %d OR elementType == %d)",
            XCUIElement.ElementType.menuItem.rawValue, XCUIElement.ElementType.button.rawValue)).firstMatch
        XCTAssertTrue(copy.waitForExistence(timeout: 4), "the edit menu offers Copy")
        shot("pad-viewer-selection")
        copy.tap()
        var copied = ""
        XCTAssertTrue(waitFor(3) {
            guard let v = self.reading()["copied"], v != "-", let d = Data(base64Encoded: v) else { return false }
            copied = String(decoding: d, as: UTF8.self)
            return true
        }, "Copy copied")
        XCTAssertEqual(copied, "threshold", "the word")
    }
}
