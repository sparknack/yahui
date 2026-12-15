import UIKit
import XCTest

// The iPad's inspector on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no hub;
// DemoFiles: the meadow workspace's files and changes).
// In landscape with the sidebar, landscape without it, and portrait: Show Inspector in the tab row
// opens it (a column or a slide-over panel, by the width rule); Info · Files · Changes and Hide
// Inspector are inside the window and can be tapped; the inspector's content starts below them;
// Hide Inspector closes it, and so does a swipe to the right on the slide-over panel.
// The slide-over also closes on a tap on the plates, Esc and ⌘.; a swipe from the window's right
// edge opens it; the tab row ends before it (New Tab can be tapped); a file opened from it closes it,
// so the file is in the viewer, while a folder opened, the pin and the menu's Keep Open leave it.
// Files and Changes rows follow Row density, one tap on the picked row's pin keeps its tab open, and
// the long-press menu shows the path with Keep Open and Copy Path. Info's rows are one height, with
// Copy or without it, Account Usage's too; Account Usage lists the focused pane's agent first, each account
// of an agent with its label, and leaves out an agent switched off in Settings › Account Usage; the focused chat
// pane's own reading comes first, as This Session. Settings › Machines: each machine's versions line under its name.
// Screenshots inspector-*; YAHUI_SHOTS also gets `edge-swipe.start` when the edge swipe begins
// (the runner takes frames of the screen from then on).

final class PadInspectorTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    override func tearDown() {
        XCUIDevice.shared.orientation = .landscapeLeft
        super.tearDown()
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    var win: CGRect { app.windows.firstMatch.frame }
    var showButton: XCUIElement { app.buttons["Show Inspector"] }
    /// The panel's own Hide Inspector.
    var hideButton: XCUIElement {
        app.buttons.matching(NSPredicate(format: "label == 'Hide Inspector' AND identifier == 'sidebar.right'")).firstMatch
    }
    var tabs: XCUIElement { el("inspector.tabs") }
    var infoTab: XCUIElement { tabs.buttons.matching(NSPredicate(format: "label == 'Info'")).firstMatch }
    var sidebarButton: XCUIElement {
        app.buttons.matching(NSPredicate(format: "label == 'Hide Sidebar' OR label == 'Show Sidebar'")).firstMatch
    }

    func waitFor(_ t: TimeInterval = 15, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }

    /// The screen as the user sees it, its pixels upright (no orientation tag): drawn in the image's
    /// own orientation, then turned to the window's if the screenshot came in the display's.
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

    /// `reset`: fresh preferences (false: a relaunch keeps them).
    func launch(theme: String = "light", workspace: String = "meadow", reset: Bool = true) {
        app.launchArguments = (reset ? ["-YahuiReset"] : []) + ["-appearanceTheme", theme]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        // The chat page's script bridge (PhoneDebugBridge): a reading put into the page.
        if let ctl = env["YAHUI_CTL"] { app.launchEnvironment["YAHUI_CTL"] = ctl }
        app.launch()
        // A workspace with a tab, so the inspector's Info lists the pane.
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        if machines.waitForExistence(timeout: 10) { machines.tap() }
        let row = el("home.row.\(workspace)")
        XCTAssertTrue(row.waitForExistence(timeout: 20), "the demo workspace in the sidebar")
        row.tap()
        XCTAssertTrue(showButton.waitForExistence(timeout: 15), "Show Inspector in the tab row")
        // The simulator drops the first key the runner types after a launch (with it, ⌘ of a ⌘.): a key
        // that does nothing.
        app.typeKey(XCUIKeyboardKey.F1, modifierFlags: [])
    }

    func sidebar(_ shown: Bool) {
        XCTAssertTrue(sidebarButton.waitForExistence(timeout: 5), "the sidebar button in the tab row")
        if (sidebarButton.label == "Hide Sidebar") != shown { sidebarButton.tap(); sleep(2) }
    }

    /// `e` lies inside the window and takes a tap at its middle.
    func assertInside(_ e: XCUIElement, _ what: String, _ tag: String) {
        XCTAssertTrue(e.exists, "\(tag): \(what) exists")
        let f = e.frame, w = win
        XCTAssertTrue(e.isHittable, "\(tag): \(what) can be tapped: \(f) in \(w)")
        XCTAssertGreaterThanOrEqual(f.minY, w.minY, "\(tag): \(what) starts below the window's top: \(f) in \(w)")
        XCTAssertGreaterThanOrEqual(f.minX, w.minX, "\(tag): \(what) inside the window's left edge: \(f)")
        XCTAssertLessThanOrEqual(f.maxX, w.maxX, "\(tag): \(what) inside the window's right edge: \(f) in \(w)")
        XCTAssertLessThanOrEqual(f.maxY, w.maxY, "\(tag): \(what) inside the window's bottom: \(f) in \(w)")
    }

    /// Opens the inspector from the tab row, checks its header and content, and closes it with `close`.
    func openAndClose(_ tag: String, close: (String) -> Void) {
        XCTAssertTrue(showButton.waitForExistence(timeout: 5), "\(tag): Show Inspector while it is hidden")
        assertInside(showButton, "Show Inspector", tag)
        let row = showButton.frame
        showButton.tap()
        XCTAssertTrue(tabs.waitForExistence(timeout: 5), "\(tag): the inspector's tabs")
        sleep(1)
        shot("inspector-\(tag)")
        let slideOver = el("inspector.slideOver").exists
        print("PADINSPECTOR \(tag) window=\(win) slideOver=\(slideOver) tabs=\(tabs.frame) hide=\(hideButton.frame)")
        assertInside(tabs, "Info · Files · Changes", tag)
        assertInside(infoTab, "Info", tag)
        XCTAssertTrue(hideButton.exists, "\(tag): Hide Inspector")
        assertInside(hideButton, "Hide Inspector", tag)
        // Its toggle is the panel's own while it shows, in either placement (not a second one under a slide-over).
        XCTAssertFalse(showButton.exists, "\(tag): no Show Inspector in the tab row while it shows")
        // On the tab row's line: Hide Inspector where the row's Show Inspector was, vertically.
        XCTAssertEqual(hideButton.frame.minY, row.minY, accuracy: 2, "\(tag): the header on the tab row's line: \(hideButton.frame) vs \(row)")
        // Below the status bar (the screen's top 20 pt): the header is not drawn under the clock. A window
        // that starts lower (a window narrower than the screen, as a portrait window can be) has none over it.
        XCTAssertGreaterThanOrEqual(tabs.frame.minY, max(win.minY, 20), "\(tag): the tabs below the status bar: \(tabs.frame) in \(win)")
        // The content starts under the header (the Info list's first section).
        let content = el("inspector.content")
        XCTAssertTrue(content.exists, "\(tag): the inspector's content")
        XCTAssertGreaterThanOrEqual(content.frame.minY, max(tabs.frame.maxY, hideButton.frame.maxY) - 1,
                                    "\(tag): the content starts below the header: content \(content.frame) tabs \(tabs.frame)")
        let section = app.staticTexts.matching(NSPredicate(format: "label ==[c] 'Pane'")).firstMatch
        if section.exists {
            XCTAssertGreaterThanOrEqual(section.frame.minY, tabs.frame.maxY, "\(tag): Info's first section below the tabs")
        }
        close(tag)
        XCTAssertTrue(waitFor(5) { !self.tabs.exists }, "\(tag): the inspector closes")
        XCTAssertTrue(showButton.waitForExistence(timeout: 5), "\(tag): Show Inspector again")
    }

    func hide(_ tag: String) { hideButton.tap() }

    func swipeAway(_ tag: String) {
        XCTAssertTrue(el("inspector.slideOver").exists, "\(tag): a slide-over panel to swipe")
        let f = el("inspector.slideOver").frame
        let start = app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: f.minX + 40, dy: f.midY))
        start.press(forDuration: 0.05, thenDragTo: start.withOffset(CGVector(dx: 260, dy: 0)))
    }

    func closeBySwipe(_ tag: String) {
        if el("inspector.slideOver").exists { swipeAway(tag) } else { hide(tag) }
    }

    // Landscape with the sidebar: a slide-over panel on a 13-inch iPad.
    func test1InspectorLandscapeSidebar() throws {
        launch()
        sidebar(true)
        openAndClose("landscape-sidebar", close: hide)
        openAndClose("landscape-sidebar-swipe", close: closeBySwipe)
    }

    // Landscape without the sidebar: a column on a 13-inch iPad.
    func test2InspectorLandscapeColumn() throws {
        launch()
        sidebar(false)
        openAndClose("landscape-column", close: hide)
    }

    // Portrait: the inspector slides over the plates; Hide Inspector and a swipe close it.
    func test3InspectorPortrait() throws {
        launch()
        XCUIDevice.shared.orientation = .portrait
        sleep(3)
        XCTAssertGreaterThan(win.height, win.width, "portrait")
        // The sidebar lies over the plates in portrait: put it away first.
        sidebar(false)
        openAndClose("portrait", close: hide)
        openAndClose("portrait-swipe", close: closeBySwipe)
    }

    // MARK: Slide-over exits, the edge swipe, the tab row, Files and Changes

    /// A point in the window, from screen coordinates (element frames).
    func at(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        let w = win
        return app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x - w.minX, dy: y - w.minY))
    }

    var slideOver: XCUIElement { el("inspector.slideOver") }
    var viewer: XCUIElement { app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch }
    func inspectorTab(_ title: String) -> XCUIElement {
        tabs.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", title)).firstMatch
    }
    func button(_ label: String) -> XCUIElement { app.buttons.matching(NSPredicate(format: "label == %@", label)).firstMatch }

    func open(_ tag: String) {
        XCTAssertTrue(showButton.waitForExistence(timeout: 5), "\(tag): Show Inspector")
        showButton.tap()
        XCTAssertTrue(tabs.waitForExistence(timeout: 5), "\(tag): the inspector's tabs")
        sleep(1)
    }

    func openSlideOver(_ tag: String) {
        open(tag)
        XCTAssertTrue(slideOver.exists, "\(tag): the inspector slides over the plates")
    }

    func assertClosed(_ tag: String) {
        XCTAssertTrue(waitFor(5) { !self.tabs.exists }, "\(tag): the inspector closes")
        XCTAssertTrue(showButton.waitForExistence(timeout: 5), "\(tag): Show Inspector again")
    }

    /// The layouts of the screenshots: landscape with the sidebar, landscape without it, portrait.
    func layout(_ name: String) {
        XCUIDevice.shared.orientation = name == "portrait" ? .portrait : .landscapeLeft
        sleep(3)
        sidebar(name == "landscape-sidebar")
    }

    // The slide-over's exits: a tap on the plates beside it, ⌘. and Esc (a hardware keyboard). The test
    // runner's Esc does not reach the app's key commands (as in PadDialogsTests): Esc is pressed and
    // printed, then ⌘. (the same key pair) if it did not close.
    func test4SlideOverExits() throws {
        launch()
        sidebar(true)
        openSlideOver("outside")
        let panel = slideOver.frame
        at(panel.minX - 120, panel.midY).tap()
        assertClosed("outside")
        openSlideOver("cmd-period")
        commandPeriod("cmd-period")
        assertClosed("cmd-period")
        openSlideOver("esc")
        app.typeKey(XCUIKeyboardKey.escape, modifierFlags: [])
        let byEsc = waitFor(3) { !self.tabs.exists }
        print("PADINSPECTOR esc=\(byEsc)")
        if !byEsc { commandPeriod("esc") }
        assertClosed("esc")
    }

    /// ⌘., typed again once if the panel stays: now and then the simulator loses a key the runner types
    /// (the panel holds the keyboard all the while).
    func commandPeriod(_ tag: String) {
        app.typeKey(".", modifierFlags: .command)
        if !waitFor(3, { !self.tabs.exists }) {
            print("PADINSPECTOR \(tag): ⌘. typed again")
            app.typeKey(".", modifierFlags: .command)
        }
    }

    // A slow swipe from the window's right edge brings the panel in with the finger; a short pull let
    // go goes back.
    func test5EdgeSwipeOpens() throws {
        launch()
        sidebar(true)
        XCTAssertFalse(tabs.exists, "hidden at first")
        let w = win
        if let dir = env["YAHUI_SHOTS"] {
            try? Data().write(to: URL(fileURLWithPath: dir).appendingPathComponent("edge-swipe.start"))
        }
        at(w.maxX - 5, w.midY).press(forDuration: 0.3, thenDragTo: at(w.maxX - 330, w.midY), withVelocity: XCUIGestureVelocity(60),
                                     thenHoldForDuration: 2.5)
        XCTAssertTrue(tabs.waitForExistence(timeout: 5), "the edge swipe opens the inspector")
        XCTAssertTrue(slideOver.exists, "over the plates")
        XCTAssertLessThanOrEqual(slideOver.frame.maxX, w.maxX, "in place, inside the window: \(slideOver.frame)")
        sleep(1)
        shot("inspector-edge-open")
        hideButton.tap()
        assertClosed("edge")
        at(w.maxX - 5, w.midY).press(forDuration: 0.3, thenDragTo: at(w.maxX - 60, w.midY), withVelocity: XCUIGestureVelocity(200),
                                     thenHoldForDuration: 0.5)
        XCTAssertTrue(waitFor(3) { !self.tabs.exists }, "a short pull let go settles hidden")
    }

    // While it slides over the plates, the tab row ends before the panel: New Tab can be tapped.
    func test6NewTabBesideTheSlideOver() throws {
        launch()
        sidebar(true)
        openSlideOver("tab-row")
        let panel = slideOver.frame
        let newTab = button("New Tab")
        XCTAssertTrue(newTab.exists, "New Tab in the tab row")
        XCTAssertTrue(newTab.isHittable, "New Tab can be tapped: \(newTab.frame), panel \(panel)")
        XCTAssertLessThanOrEqual(newTab.frame.maxX, panel.minX + 1, "the tab row ends before the panel: \(newTab.frame), panel \(panel)")
        newTab.tap()
        XCTAssertTrue(slideOver.exists, "the tap went to New Tab, not to the plates behind")
    }

    // Files: rows at the Standard density's height; one tap on the picked file's pin keeps its tab open;
    // the long-press menu shows the path, Keep Open and Copy Path.
    func test7FilesKeepOpen() throws {
        launch()
        sidebar(false)
        open("files")
        inspectorTab("Files").tap()
        let readme = el("files.row.README.md")
        XCTAssertTrue(readme.waitForExistence(timeout: 10), "the demo workspace's files")
        XCTAssertEqual(readme.frame.height, 38, accuracy: 1, "a row at the Standard density: \(readme.frame)")
        // A column here, or sliding over where two plates do not fit beside it even without the sidebar
        // (an 11-inch iPad).
        let over = slideOver.exists
        readme.tap()
        if over {
            // The slide-over closed as the file opened (test10); shown again, the row is still picked.
            assertClosed("files")
            open("files-again")
        }
        let keep = el("files.keepOpen")
        XCTAssertTrue(keep.waitForExistence(timeout: 5), "Keep Open on the picked file")
        XCTAssertTrue(waitFor(10) { keep.label == "Keep Open" }, "a preview tab first: \(keep.label)")
        XCTAssertGreaterThanOrEqual(keep.frame.width, 44, "a touch target: \(keep.frame)")
        keep.tap()
        let kept = waitFor(20) { keep.label == "Kept Open" }
        shot("inspector-files-kept")
        XCTAssertTrue(kept, "one tap keeps it open: \(keep.label)")
        XCTAssertTrue(tabs.exists, "the pin is a row action: the inspector stays")
        el("files.row.docs").tap()
        let design = el("files.row.docs/design.md")
        XCTAssertTrue(design.waitForExistence(timeout: 5), "the docs folder opens")
        XCTAssertTrue(tabs.exists, "a folder opened is a row action: the inspector stays")
        design.press(forDuration: 1.2)
        XCTAssertTrue(app.staticTexts["docs/design.md"].waitForExistence(timeout: 5), "the menu shows the file's path")
        XCTAssertTrue(button("Copy Path").exists, "Copy Path")
        let menuKeep = button("Keep Open")
        XCTAssertTrue(menuKeep.exists, "Keep Open in the menu")
        shot("inspector-files-menu")
        menuKeep.tap()
        XCTAssertTrue(waitFor(10) { self.el("files.keepOpen").label == "Kept Open" }, "the menu keeps it open")
        XCTAssertTrue(tabs.exists, "Keep Open is a row action: the inspector stays")
    }

    // Changes: the folder is on the row, one tap on the pin keeps the diff open, and the long-press menu
    // shows a rename's paths.
    func test8ChangesKeepOpen() throws {
        launch()
        sidebar(false)
        open("changes")
        inspectorTab("Changes").tap()
        let store = el("changes.row.unstaged.Sources/Meadow/Store.swift")
        XCTAssertTrue(store.waitForExistence(timeout: 10), "the demo workspace's changes")
        XCTAssertTrue(store.label.contains("Sources/Meadow"), "the folder is on the row: \(store.label)")
        XCTAssertGreaterThanOrEqual(store.frame.height, 37, "a row at the Standard density: \(store.frame)")
        let over = slideOver.exists
        store.tap()
        if over {
            // The slide-over closed as the diff opened (test10); back, the row is still picked.
            assertClosed("changes")
            open("changes-again")
        }
        let keep = el("changes.keepOpen")
        XCTAssertTrue(keep.waitForExistence(timeout: 5), "Keep Open on the picked file")
        XCTAssertTrue(waitFor(10) { keep.label == "Keep Open" }, "a preview tab first: \(keep.label)")
        keep.tap()
        let kept = waitFor(20) { keep.label == "Kept Open" }
        shot("inspector-changes-kept")
        XCTAssertTrue(kept, "one tap keeps it open: \(keep.label)")
        XCTAssertTrue(tabs.exists, "the pin is a row action: the inspector stays")
        el("changes.row.staged.docs/compaction.md").press(forDuration: 1.2)
        XCTAssertTrue(app.staticTexts["docs/merging.md → docs/compaction.md"].waitForExistence(timeout: 5),
                      "the menu shows the rename's paths")
        XCTAssertTrue(button("Keep Open").exists && button("Copy Path").exists, "Keep Open and Copy Path")
        shot("inspector-changes-menu")
    }

    // Info, Files and Changes in light and dark, in each layout (YAHUI_SHOTS only).
    func test9Screenshots() throws {
        try XCTSkipIf(env["YAHUI_SHOTS"] == nil, "screenshots only")
        for theme in ["light", "dark"] {
            launch(theme: theme)
            for name in ["landscape-sidebar", "landscape", "portrait"] {
                layout(name)
                if !tabs.exists { open(name) }
                for t in ["Info", "Files", "Changes"] {
                    inspectorTab(t).tap()
                    sleep(1)
                    let row = t == "Files" ? el("files.row.README.md") : el("changes.row.unstaged.Sources/Meadow/Store.swift")
                    if t != "Info", row.waitForExistence(timeout: 5) {
                        let over = slideOver.exists
                        row.tap(); sleep(2)
                        // A slide-over closes over the file it opened: the file, then the panel opened again.
                        if over { shot("inspector-\(theme)-\(name)-\(t.lowercased())-file"); open(name) }
                    }
                    shot("inspector-\(theme)-\(name)-\(t.lowercased())")
                }
                hideButton.tap()
                assertClosed(name)
            }
            app.terminate()
            XCUIDevice.shared.orientation = .landscapeLeft
        }
    }

    // A file opened from a slide-over closes it, so the file is in the viewer and not under the panel; a
    // folder opened leaves it; shown again, the file's row is still picked, its pin there. The same for a
    // diff opened from Changes.
    func test10FileFromSlideOverIsInView() throws {
        launch()
        sidebar(true)
        openSlideOver("file")
        inspectorTab("Files").tap()
        let docs = el("files.row.docs")
        XCTAssertTrue(docs.waitForExistence(timeout: 10), "the demo workspace's files")
        docs.tap()
        XCTAssertTrue(el("files.row.docs/design.md").waitForExistence(timeout: 5), "the docs folder opens")
        XCTAssertTrue(slideOver.exists, "a folder opened: the slide-over stays")
        el("files.row.README.md").tap()
        assertClosed("file")
        XCTAssertTrue(viewer.waitForExistence(timeout: 10), "the file in the viewer")
        XCTAssertTrue(waitFor(5) { self.viewer.isHittable }, "the viewer in view: \(viewer.frame)")
        shot("inspector-file-from-slide-over")
        openSlideOver("file-again")
        let keep = el("files.keepOpen")
        XCTAssertTrue(keep.waitForExistence(timeout: 5), "the pin on the opened file, still picked")
        XCTAssertTrue(el("files.row.README.md").exists, "the Files page shown again")
        XCTAssertLessThanOrEqual(abs(keep.frame.midY - el("files.row.README.md").frame.midY), 1,
                                 "the pin on README.md's row: \(keep.frame)")
        keep.tap()
        XCTAssertTrue(waitFor(20) { keep.label == "Kept Open" }, "one tap keeps it open: \(keep.label)")
        XCTAssertTrue(slideOver.exists, "the pin is a row action: the slide-over stays")
        hideButton.tap()
        assertClosed("file-again")
        openSlideOver("diff")
        inspectorTab("Changes").tap()
        let store = el("changes.row.unstaged.Sources/Meadow/Store.swift")
        XCTAssertTrue(store.waitForExistence(timeout: 10), "the demo workspace's changes")
        store.tap()
        assertClosed("diff")
        XCTAssertTrue(waitFor(5) { self.viewer.isHittable }, "the diff in view: \(viewer.frame)")
    }

    // Info: every row one height at the Standard density, the rows with Copy (Directory, Branch) like the
    // others.
    func test11InfoRowsOneHeight() throws {
        launch()
        open("info")
        infoTab.tap()
        sleep(1)
        let content = el("inspector.content")
        // A row has its title and its value (LabeledContent); a section's header is a cell with its title alone.
        func rows() -> [XCUIElement] { content.cells.allElementsBoundByIndex.filter { $0.frame.height > 0 && $0.staticTexts.count > 1 } }
        let first = rows()
        print("PADINSPECTOR info rows \(first.map { "\($0.label) \($0.frame)" })")
        XCTAssertGreaterThanOrEqual(first.count, 4, "Info's rows")
        // A row's controls are named by the row (LabeledContent): "Directory, Copy".
        let copies = content.buttons.matching(NSPredicate(format: "label ENDSWITH ', Copy'")).allElementsBoundByIndex.map { $0.label }
        XCTAssertTrue(["Directory", "Branch"].allSatisfy { row in copies.contains { $0.hasPrefix(row + ",") } },
                      "Copy on the Directory and Branch rows: \(copies)")
        // Account Usage's rows too (the demo's readings), scrolled into view.
        var usage = 0
        for pass in 0..<4 {
            for r in rows() {
                XCTAssertEqual(r.frame.height, 38, accuracy: 1, "a row at the Standard density: \(r.label) \(r.frame)")
                if r.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'inspector.usage.'")).count > 0 {
                    usage += 1
                }
            }
            if pass == 0 { shot("inspector-info-rows") }
            content.swipeUp(velocity: .slow)
        }
        XCTAssertGreaterThan(usage, 0, "Account Usage's rows among them")
    }

    // MARK: Account Usage

    /// A row of Info's Account Usage: `inspector.usage.<kind>` heads an agent's card, `.<kind>.<n>` is its account n.
    func usageRow(_ id: String) -> XCUIElement { el("inspector.usage.\(id)") }
    var usageHeader: XCUIElement { app.staticTexts.matching(NSPredicate(format: "label ==[c] 'Account Usage'")).firstMatch }

    /// Swipes Info up until `e` is inside it (the list makes its rows as they scroll in).
    func reveal(_ e: XCUIElement) {
        let content = el("inspector.content")
        func shown() -> Bool { e.exists && e.frame.minY >= content.frame.minY && e.frame.maxY <= content.frame.maxY }
        for _ in 0..<8 where !shown() { content.swipeUp(velocity: .slow) }
        XCTAssertTrue(shown(), "\(e.description) in view")
    }

    /// The Info tab of meadow's bench (its pane runs Claude Code; it has no chat, so no reading of its own).
    func openInfo(_ tag: String) {
        open(tag)
        infoTab.tap()
        sleep(1)
    }

    // Info ends with Account Usage on touch (the demo's readings: Claude Code and Codex on studio, Codex with two
    // accounts, Antigravity CLI on build-box with two quota groups): the focused pane's agent first, under the
    // heading; an agent with several accounts shows each with its label, none marked as the session's; a quota
    // group's name is a row above its windows.
    func test12InfoAccountUsage() throws {
        launch()
        openInfo("usage")
        let claude = usageRow("claude")
        reveal(claude)
        XCTAssertTrue(usageHeader.exists, "Account Usage's heading on screen with the pane's agent")
        XCTAssertGreaterThan(claude.frame.minY, usageHeader.frame.minY, "the pane's agent under the heading")
        // Everything between the heading and the pane's agent is on screen: any other agent shown is below it.
        for k in ["codex", "agy"] where usageRow(k).exists {
            XCTAssertGreaterThan(usageRow(k).frame.minY, claude.frame.maxY, "\(k) after the focused pane's agent")
        }
        XCTAssertTrue(claude.staticTexts["Claude Code"].exists, "the agent's name")
        XCTAssertTrue(claude.staticTexts["studio"].exists, "the machine that reads it")
        XCTAssertFalse(app.staticTexts["This Session"].exists, "the pane's session has no reading of its own")
        shot("inspector-info-usage")
        reveal(usageRow("claude.0"))
        XCTAssertTrue(usageRow("claude.0").staticTexts["first@example.com"].exists, "its account")
        for (i, label) in ["second@example.com", "third@example.com"].enumerated() {
            let row = usageRow("codex.\(i)")
            reveal(row)
            XCTAssertTrue(row.staticTexts[label].exists, "Codex's account \(i): its label")
            let mark = row.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS[c] 'current' OR label ==[c] 'This Session'"))
            XCTAssertEqual(mark.count, 0, "account \(i) not marked as the session's")
            XCTAssertEqual(row.images.count, 0, "account \(i) has no mark")
        }
        shot("inspector-info-usage-accounts")
        assertGroupRows(["gemini-models": "Gemini Models", "claude-and-gpt-models": "Claude and GPT models"])
        shot("inspector-info-usage-groups")
    }

    /// Antigravity CLI's quota groups in Info (the last card), each `name` a row (its id `agy.0.<group>`) right above its
    /// two windows, in the reading's order; the other group no row down to the list's end.
    func assertGroupRows(_ shown: [String: String]) {
        let groups = ["gemini-models", "claude-and-gpt-models"]
        func rows(_ g: String) -> (group: XCUIElement, five: XCUIElement, week: XCUIElement) {
            (usageRow("agy.0.\(g)"), usageRow("agy.0.\(g).five_hour"), usageRow("agy.0.\(g).seven_day"))
        }
        for g in groups {
            guard let name = shown[g] else { continue }
            let r = rows(g)
            reveal(r.week)
            XCTAssertTrue(r.group.exists && r.five.exists, "\(g): its name and its windows")
            XCTAssertTrue(r.group.staticTexts[name].exists, "\(g): its name")
            XCTAssertTrue(r.group.frame.maxY <= r.five.frame.minY + 1 && r.five.frame.maxY <= r.week.frame.minY + 1,
                          "\(g): the name above its windows")
        }
        let content = el("inspector.content")
        for g in groups where shown[g] == nil {
            let r = rows(g)
            for _ in 0..<4 {
                XCTAssertFalse(r.group.exists || r.five.exists || r.week.exists, "\(g) hidden: no rows")
                content.swipeUp(velocity: .slow)
            }
        }
    }

    /// Settings › Account Usage, from the sidebar's foot.
    func usageSettings() {
        sidebar(true)
        let settings = el("sidebar.settings")
        XCTAssertTrue(settings.waitForExistence(timeout: 5), "Settings at the sidebar's foot")
        settings.tap()
        let page = el("settings.accountUsage")
        XCTAssertTrue(page.waitForExistence(timeout: 5), "Account Usage among the iPad's Settings pages")
        page.tap()
    }

    func flip(_ s: XCUIElement) {
        if s.switches.firstMatch.exists { s.switches.firstMatch.tap() } else { s.coordinate(withNormalizedOffset: CGVector(dx: 0.95, dy: 0.5)).tap() }
    }

    // Settings › Account Usage: right under Antigravity CLI's switch, while it is on, a switch per quota group, on by
    // default. Gemini Models off: its rows are gone from Info, the other group's stay; both off: Antigravity CLI is not
    // in Info; a relaunch keeps both off; both on: both groups again.
    func test16UsageGroupSwitches() throws {
        launch()
        usageSettings()
        let agy = el("settings.accountUsage.agy")
        let gemini = el("settings.accountUsage.agy.gemini-models"), other = el("settings.accountUsage.agy.claude-and-gpt-models")
        XCTAssertTrue(other.waitForExistence(timeout: 5) && gemini.exists, "a switch per quota group")
        XCTAssertTrue(agy.frame.maxY <= gemini.frame.minY + 1 && gemini.frame.maxY <= other.frame.minY + 1,
                      "right under the agent, in the reading's order: \(agy.frame) \(gemini.frame) \(other.frame)")
        XCTAssertEqual(gemini.value as? String, "1", "shown by default")
        XCTAssertEqual(other.value as? String, "1", "shown by default")
        flip(agy)
        XCTAssertTrue(waitFor(5) { agy.value as? String == "0" && !gemini.exists && !other.exists }, "agy off: no group switches")
        flip(agy)
        XCTAssertTrue(waitFor(5) { agy.value as? String == "1" && gemini.exists && other.exists }, "agy on: its group switches again")
        flip(gemini)
        XCTAssertTrue(waitFor(3) { gemini.value as? String == "0" }, "Gemini Models off")
        shot("settings-account-usage-groups")
        el("settings.done").tap()
        XCTAssertTrue(waitFor(5) { !self.el("settings.machines").exists }, "Settings closed")
        openInfo("usage-group-off")
        assertGroupRows(["claude-and-gpt-models": "Claude and GPT models"])
        shot("inspector-info-usage-group-off")
        hide("usage-group-off")
        XCTAssertTrue(showButton.waitForExistence(timeout: 5), "the inspector hidden")

        usageSettings()
        XCTAssertTrue(other.waitForExistence(timeout: 5), "Claude and GPT models' switch")
        flip(other)
        XCTAssertTrue(waitFor(3) { other.value as? String == "0" }, "both off")
        el("settings.done").tap()
        XCTAssertTrue(waitFor(5) { !self.el("settings.machines").exists }, "Settings closed")
        func noAgy(_ tag: String) {
            openInfo(tag)
            let codex = usageRow("codex")
            reveal(codex)
            let content = el("inspector.content")
            for _ in 0..<4 {
                XCTAssertFalse(usageRow("agy").exists, "\(tag): no Antigravity CLI")
                content.swipeUp(velocity: .slow)
            }
        }
        noAgy("usage-groups-off")
        hide("usage-groups-off")
        XCTAssertTrue(showButton.waitForExistence(timeout: 5), "the inspector hidden")

        // Relaunched without a reset: kept on this device.
        app.terminate()
        launch(reset: false)
        noAgy("usage-groups-relaunch")
        hide("usage-groups-relaunch")
        XCTAssertTrue(showButton.waitForExistence(timeout: 5), "the inspector hidden")
        usageSettings()
        XCTAssertTrue(other.waitForExistence(timeout: 5), "the switches after the relaunch")
        XCTAssertEqual(gemini.value as? String, "0", "kept after a relaunch")
        XCTAssertEqual(other.value as? String, "0", "kept after a relaunch")
        flip(gemini)
        flip(other)
        XCTAssertTrue(waitFor(3) { gemini.value as? String == "1" && other.value as? String == "1" }, "both on")
        el("settings.done").tap()
        XCTAssertTrue(waitFor(5) { !self.el("settings.machines").exists }, "Settings closed")
        openInfo("usage-groups-on")
        assertGroupRows(["gemini-models": "Gemini Models", "claude-and-gpt-models": "Claude and GPT models"])
    }

    // The ring's popover in the window's chat plate of fix-sync's Antigravity CLI (studio; agy is read on build-box):
    // one heading, each quota group's name above its two windows (the bars draw the period mark: the screenshot);
    // Other Agents opens the rest.
    func test17PopoverQuotaGroups() throws {
        launch(workspace: "yahui")
        if !el("home.row.fix-sync").waitForExistence(timeout: 3) { el("home.row.yahui").tap() }
        let fix = el("home.row.fix-sync")
        XCTAssertTrue(fix.waitForExistence(timeout: 10), "fix-sync on studio")
        fix.tap()
        let ring = el("composer.ring")
        XCTAssertTrue(ring.waitForExistence(timeout: 20) && waitFor(10) { ring.isEnabled }, "the ring of the agent's box")
        ring.tap()
        let pop = el("composer.context")
        XCTAssertTrue(pop.waitForExistence(timeout: 5), "the popover")
        let block = pop.descendants(matching: .any).matching(identifier: "usage.block").firstMatch
        XCTAssertTrue(block.waitForExistence(timeout: 5), "the block")
        let heading = pop.descendants(matching: .any).matching(identifier: "usage.block.heading").firstMatch.label
        XCTAssertTrue(heading.contains("Antigravity CLI") && heading.contains("build-box"), heading)
        func inBlock(_ id: String) -> XCUIElement { block.descendants(matching: .any).matching(identifier: id).firstMatch }
        let gemini = inBlock("usage.group.gemini-models"), other = inBlock("usage.group.claude-and-gpt-models")
        XCTAssertEqual(gemini.label, "Gemini Models")
        XCTAssertEqual(other.label, "Claude and GPT models")
        let rows = ["gemini-models.five_hour", "gemini-models.seven_day", "claude-and-gpt-models.five_hour",
                    "claude-and-gpt-models.seven_day"].map { inBlock("usage.window.\($0)") }
        XCTAssertTrue(rows.allSatisfy { $0.exists }, "two windows per group")
        XCTAssertTrue(gemini.frame.maxY <= rows[0].frame.minY + 1 && rows[1].frame.maxY <= other.frame.minY + 1
                      && other.frame.maxY <= rows[2].frame.minY + 1, "each name above its windows, in the reading's order")
        shot("popover-usage-groups")
        let all = pop.descendants(matching: .any).matching(identifier: "usage.all").firstMatch
        XCTAssertEqual(all.label, "Other Agents", "the block shows agy whole")
        all.tap()
        XCTAssertTrue(pop.descendants(matching: .any).matching(identifier: "usage.agent.codex").firstMatch.waitForExistence(timeout: 5),
                      "the rest listed")
        XCTAssertFalse(pop.descendants(matching: .any).matching(identifier: "usage.agent.agy").firstMatch.exists, "agy not repeated")
    }

    /// A script in the focused plate's chat page (PhoneDebugBridge, with YAHUI_CTL); its result as text.
    func page(_ js: String, _ t: TimeInterval = 10) -> String? {
        guard let dir = env["YAHUI_CTL"] else { return nil }
        let out = dir + "/eval.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/eval.js", contents: Data(js.utf8))
        guard waitFor(t, { FileManager.default.fileExists(atPath: out) }) else { return nil }
        return try? String(contentsOfFile: out, encoding: .utf8)
    }

    // The focused chat pane's session carries its own reading (put into kingfish's page, PhoneDebugBridge): Info's
    // Account Usage starts with it, headed This Session, with the session's window, before the agents' cards.
    func test14InfoThisSession() throws {
        guard env["YAHUI_CTL"] != nil else { return XCTFail("no control directory (YAHUI_CTL): the reading is put into the page") }
        launch(workspace: "kingfish")
        XCTAssertTrue(app.webViews.firstMatch.waitForExistence(timeout: 20), "kingfish's chat page")
        let info = "{cwd:'/Users/example/src/kingfish',settings:[{category:'model',value:'opus'},{category:'effort',value:'medium'}],"
            + "context:{used_tokens:52000,window_tokens:200000},"
            + "rate_limits:[{window:'five_hour',used_percent:15,resets_at:at(7800),observed_at:at(-30)}]}"
        let js = "(()=>{const at=s=>new Date(Date.now()+s*1000).toISOString();yahuiChat.apply({header:{info:\(info)}});return 'ok'})()"
        XCTAssertTrue(waitFor(20) { self.page(js) == "ok" }, "the reading in the page")
        openInfo("session")
        let session = usageRow("session")
        reveal(session)
        XCTAssertTrue(session.staticTexts["This Session"].exists, "the session's card is headed This Session")
        XCTAssertGreaterThan(session.frame.minY, usageHeader.frame.minY, "under Account Usage's heading")
        let five = usageRow("session.five_hour")
        XCTAssertTrue(five.exists && five.staticTexts.matching(NSPredicate(format: "label CONTAINS '15%'")).count > 0,
                      "the session's own window: \(five.staticTexts.allElementsBoundByIndex.map { $0.label })")
        XCTAssertFalse(usageRow("session.seven_day").exists, "only the session's windows")
        shot("inspector-info-usage-session")
        let claude = usageRow("claude")
        reveal(claude)
        XCTAssertGreaterThan(claude.frame.minY, five.frame.minY, "the agents' cards after the session's")
    }

    // Settings › Account Usage: every agent the demo reads has a switch, on by default; Claude Code switched off is
    // gone from Info's Account Usage, though the focused pane runs it, and the others stay.
    func test13UsageSwitchHidesAnAgent() throws {
        launch()
        sidebar(true)
        let settings = el("sidebar.settings")
        XCTAssertTrue(settings.waitForExistence(timeout: 5), "Settings at the sidebar's foot")
        settings.tap()
        let page = el("settings.accountUsage")
        XCTAssertTrue(page.waitForExistence(timeout: 5), "Account Usage among the iPad's Settings pages")
        page.tap()
        let claude = el("settings.accountUsage.claude")
        XCTAssertTrue(claude.waitForExistence(timeout: 5), "a switch per agent")
        XCTAssertTrue(el("settings.accountUsage.codex").exists && el("settings.accountUsage.agy").exists, "the other agents' switches")
        XCTAssertEqual(claude.value as? String, "1", "shown by default")
        if claude.switches.firstMatch.exists { claude.switches.firstMatch.tap() }
        else { claude.coordinate(withNormalizedOffset: CGVector(dx: 0.95, dy: 0.5)).tap() }
        XCTAssertTrue(waitFor(3) { claude.value as? String == "0" }, "Claude Code switched off")
        shot("settings-account-usage")
        el("settings.done").tap()
        XCTAssertTrue(waitFor(5) { !self.el("settings.machines").exists }, "Settings closed")
        openInfo("usage-off")
        let codex = usageRow("codex")
        reveal(codex)
        XCTAssertTrue(usageHeader.exists, "Account Usage with the other agents")
        XCTAssertGreaterThan(codex.frame.minY, usageHeader.frame.minY, "Codex under the heading")
        shot("inspector-info-usage-off")
        let content = el("inspector.content")
        var agy = false
        for _ in 0..<4 {
            XCTAssertFalse(usageRow("claude").exists, "no Claude Code")
            agy = agy || usageRow("agy").exists
            content.swipeUp(velocity: .slow)
        }
        XCTAssertTrue(agy, "Antigravity CLI further down")
    }

    // Settings › Machines on the iPad (the iPhone's page beside the pages list): each machine's versions line
    // under its name, in the same row (its drag handle stays).
    func test15SettingsMachinesShowVersions() throws {
        launch()
        sidebar(true)
        let settings = el("sidebar.settings")
        XCTAssertTrue(settings.waitForExistence(timeout: 5), "Settings at the sidebar's foot")
        settings.tap()
        let page = el("settings.machines")
        XCTAssertTrue(page.waitForExistence(timeout: 5), "Machines among the iPad's Settings pages")
        page.tap()
        let studio = el("machine.studio")
        XCTAssertTrue(studio.waitForExistence(timeout: 5), "studio in the list")
        for id in ["machine.studio", "machine.build-box"] {
            XCTAssertTrue(el(id).label.contains("Yahui 0.0.8 (1a2b3c4d5e6f) · Herdr 0.9.5"), "\(id): the versions line: \(el(id).label)")
        }
        XCTAssertTrue(el("machine.pi-lab").label.contains("Yahui "), "pi-lab's versions line: \(el("machine.pi-lab").label)")
        let handle = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Reorder' AND label CONTAINS 'studio'")).firstMatch
        XCTAssertTrue(!handle.exists || (handle.frame.minY < studio.frame.maxY && handle.frame.maxY > studio.frame.minY),
                      "studio's drag handle in its row: \(handle.frame) \(studio.frame)")
        shot("settings-machines-versions")
        el("settings.done").tap()
        XCTAssertTrue(waitFor(5) { !self.el("settings.machines").exists }, "Settings closed")
    }
}
