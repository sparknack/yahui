import UIKit
import XCTest

// The iPad's dialogs on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no hub; its
// commands fail). New Workspace is the touch form in a form sheet (narrower than the window, in its
// middle); its Cancel, ⌘. and a swipe down close it, and a swipe down after typing asks first. A
// close confirmation is a confirmation dialog at the swipe action that asked (in the middle when a
// shortcut asked), not an alert or a sheet; tapping outside and ⌘. cancel it, and it is asked again
// at once. Open Worktree: rows open on a tap and offer Remove… on a swipe (the question takes the
// list's place, as on the Mac), no keyboard hints. Esc is pressed too, but the test
// runner's Esc reaches neither the app's shortcuts nor the system's own dialogs, so only ⌘. is
// asserted. test5 takes the screenshots (dialogs-*) of every dialog, light and dark. test6: New
// Workspace's folder rows in the form sheet, More Folders past the first 8.

final class PadDialogsTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    func label(_ prefix: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH %@", prefix)).firstMatch
    }
    var win: CGRect { app.windows.firstMatch.frame }
    func at(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }

    /// The screen as the user sees it, its pixels upright (as PadInspectorTests).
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

    /// `agents`: the demo's machines can start agents (New Tab asks which; the create forms show the tiles).
    func launch(_ theme: String = "light", agents: Bool = false) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", theme]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        if agents { app.launchEnvironment["YAHUI_UITEST_DEMO_AGENTS"] = "1" }
        app.launch()
        let allChip = el("sidebar.tab.all")
        if !allChip.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        if allChip.waitForExistence(timeout: 10) { allChip.tap() }
        XCTAssertTrue(el("home.row.meadow").waitForExistence(timeout: 20), "the demo workspaces in the sidebar")
        // The simulator drops the first key the runner types after a launch: a key that does nothing.
        app.typeKey(XCUIKeyboardKey.F1, modifierFlags: [])
    }

    func commandPeriod() { app.typeKey(".", modifierFlags: .command) }

    /// Esc, then ⌘. if Esc did not close `e` (see the note at the top); prints which one did.
    func escape(_ e: XCUIElement, _ tag: String) {
        app.typeKey(XCUIKeyboardKey.escape, modifierFlags: [])
        let byEsc = waitFor(3) { !e.exists }
        print("PADDIALOGS \(tag) esc=\(byEsc)")
        if !byEsc { commandPeriod() }
    }

    /// A row's long-press menu, then its item `title`: the element with that label that came with the menu (the window
    /// may show a button of the same name, as the sidebar foot's New Workspace…).
    func rowMenu(_ row: String, _ title: String) {
        let r = el("home.row.\(row)")
        XCTAssertTrue(r.waitForExistence(timeout: 10), "the row \(row)")
        let named = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH %@", title))
        let before = named.allElementsBoundByIndex.filter { $0.exists }.map { $0.frame }
        r.press(forDuration: 1.2)
        var item: XCUIElement?
        _ = waitFor(5) {
            item = named.allElementsBoundByIndex.first { $0.exists && !$0.frame.isEmpty && !before.contains($0.frame) }
            return item != nil
        }
        guard let item else { return XCTFail("\(title) in \(row)'s menu") }
        item.tap()
    }

    var newWorkspace: XCUIElement { el("newWorkspace.form") }

    func openNewWorkspace(_ tag: String) {
        rowMenu("meadow", "New Workspace")
        XCTAssertTrue(newWorkspace.waitForExistence(timeout: 5), "\(tag): New Workspace opens as the touch form")
        sleep(1)
    }

    func closed(_ e: XCUIElement, _ what: String) {
        XCTAssertTrue(waitFor(5) { !e.exists }, what)
    }

    /// A swipe down from the sheet's navigation bar.
    func swipeDown(_ sheet: XCUIElement) {
        let f = sheet.frame
        let start = at(f.midX, f.minY + 22)
        start.press(forDuration: 0.05, thenDragTo: at(f.midX, min(win.maxY - 10, f.minY + 700)), withVelocity: .fast, thenHoldForDuration: 0)
    }

    /// The shortest distance from `p` to `r` (0 inside it).
    func distance(_ p: CGPoint, _ r: CGRect) -> CGFloat {
        let dx = max(r.minX - p.x, 0, p.x - r.maxX), dy = max(r.minY - p.y, 0, p.y - r.maxY)
        return (dx * dx + dy * dy).squareRoot()
    }

    /// A button whose label starts with `prefix`.
    func button(_ prefix: String) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", prefix)).firstMatch
    }

    /// The confirmation dialog showing (the system's action sheet), with a button starting `primary`.
    func confirmation(_ primary: String, _ tag: String) -> XCUIElement {
        let sheet = app.sheets.firstMatch
        let shown = sheet.waitForExistence(timeout: 5)
        if !shown { print("PADDIALOGS \(tag) tree:\n\(app.debugDescription)") }
        XCTAssertTrue(shown, "\(tag): a confirmation dialog")
        XCTAssertTrue(sheet.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", primary)).firstMatch.exists,
                      "\(tag): \(primary) in the dialog")
        XCTAssertEqual(app.alerts.count, 0, "\(tag): not an alert")
        return sheet
    }

    // 1. New Workspace: the form sheet, and every way out.
    func test1NewWorkspaceFormSheet() throws {
        launch()
        openNewWorkspace("open")
        let f = newWorkspace.frame
        print("PADDIALOGS newWorkspace form=\(f) window=\(win)")
        XCTAssertLessThan(f.width, win.width * 0.75, "a form sheet, narrower than the window: \(f) in \(win)")
        XCTAssertEqual(f.midX, win.midX, accuracy: 4, "in the window's middle: \(f) in \(win)")
        XCTAssertTrue(el("newWorkspace.cancel").isHittable, "its Cancel can be tapped")
        XCTAssertFalse(label("⎋").exists || label("↩").exists, "no keyboard hints")
        shot("dialogs-test1-newWorkspace")

        el("newWorkspace.cancel").tap()
        closed(newWorkspace, "its Cancel closes it")

        openNewWorkspace("command-period")
        commandPeriod()
        closed(newWorkspace, "⌘. closes it")

        openNewWorkspace("escape")
        escape(newWorkspace, "newWorkspace")
        closed(newWorkspace, "Esc (or ⌘.) closes it")

        openNewWorkspace("swipe")
        swipeDown(newWorkspace)
        closed(newWorkspace, "a swipe down closes it while nothing was typed")

        openNewWorkspace("typed")
        el("newWorkspace.folder").tap()
        el("newWorkspace.folder").typeText("-notes")
        swipeDown(newWorkspace)
        let discard = app.buttons["Discard Changes"].firstMatch
        XCTAssertTrue(discard.waitForExistence(timeout: 5), "a swipe down after typing asks first")
        XCTAssertTrue(newWorkspace.exists, "the form stays while it asks")
        shot("dialogs-test1-discard")
        discard.tap()
        closed(newWorkspace, "Discard Changes closes it")
    }

    // 2. A close confirmation: a confirmation dialog at the swipe action that asked.
    func test2CloseConfirmationAtTheSwipe() throws {
        launch()
        let row = el("home.row.meadow")
        row.swipeLeft()
        let close = el("home.swipe.close")
        XCTAssertTrue(close.waitForExistence(timeout: 5), "Close in the row's swipe actions")
        let p = CGPoint(x: close.frame.midX, y: close.frame.midY)
        close.tap()
        let sheet = confirmation("Close Workspace", "swipe")
        let d = distance(p, sheet.frame)
        print("PADDIALOGS close touch=\(p) dialog=\(sheet.frame) distance=\(d) window=\(win)")
        XCTAssertLessThan(d, 200, "the dialog comes from the swipe action: \(sheet.frame) vs \(p)")
        XCTAssertLessThan(sheet.frame.midX, win.midX, "at the sidebar, not in the window's middle: \(sheet.frame)")
        shot("dialogs-test2-closeWorkspace")

        at(win.maxX - 40, win.maxY - 40).tap()
        closed(app.buttons["Close Workspace"], "tapping outside cancels")
        XCTAssertTrue(row.exists, "the workspace stays")

        row.swipeLeft()
        XCTAssertTrue(close.waitForExistence(timeout: 5), "Close again")
        close.tap()
        let again = confirmation("Close Workspace", "again")
        XCTAssertLessThan(distance(p, again.frame), 200, "again at the swipe action: \(again.frame) vs \(p)")
        escape(again, "closeWorkspace")
        closed(app.buttons["Close Workspace"], "Esc or ⌘. cancels")
        XCTAssertTrue(row.exists, "the workspace stays")
    }

    // 3. Asked by a shortcut (no recent touch): the dialog stands in the middle.
    func test3ShortcutAsksInTheMiddle() throws {
        launch()
        el("home.row.meadow").tap()
        // The question comes seconds after the last touch.
        sleep(4)
        app.typeKey("w", modifierFlags: .command)
        let sheet = confirmation("Close Tab", "shortcut")
        print("PADDIALOGS shortcut dialog=\(sheet.frame) window=\(win)")
        XCTAssertLessThan(distance(CGPoint(x: win.midX, y: win.midY), sheet.frame), 200, "in the middle: \(sheet.frame) in \(win)")
        shot("dialogs-test3-closeTab")
        escape(sheet, "closeTab")
        closed(sheet, "Esc or ⌘. cancels")
    }

    // 4. Open Worktree: a tap opens, a swipe offers Remove…, no keyboard hints.
    func test4OpenWorktree() throws {
        launch()
        rowMenu("yahui", "Open Worktree")
        let list = el("openWorktree.list")
        XCTAssertTrue(list.waitForExistence(timeout: 10), "the checkouts")
        let old = el("openWorktree.row.old-ui")
        XCTAssertTrue(old.waitForExistence(timeout: 5), "a checkout no workspace shows")
        XCTAssertFalse(label("↑↓").exists, "no keyboard hints")
        shot("dialogs-test4-openWorktree")
        old.swipeLeft()
        let remove = el("openWorktree.remove")
        XCTAssertTrue(remove.waitForExistence(timeout: 5), "Remove… in the row's swipe actions")
        let p = CGPoint(x: remove.frame.midX, y: remove.frame.midY)
        remove.tap()
        let sheet = confirmation("Remove", "remove")
        print("PADDIALOGS remove touch=\(p) dialog=\(sheet.frame)")
        XCTAssertLessThan(distance(p, sheet.frame), 200, "the question comes from Remove…: \(sheet.frame) vs \(p)")
        shot("dialogs-test4-removeWorktree")
        XCTAssertFalse(list.exists, "the question takes the list's place")
        escape(sheet, "removeWorktree")
        closed(sheet, "Esc or ⌘. cancels the removal")

        rowMenu("yahui", "Open Worktree")
        XCTAssertTrue(list.waitForExistence(timeout: 10), "the checkouts again")
        let open = el("openWorktree.row.tab-bar")
        XCTAssertTrue(open.waitForExistence(timeout: 5), "a checkout open as a workspace")
        open.tap()
        closed(list, "a tap opens it (selects its workspace) and closes the list")

        // From a row's More: the action sheet goes, then the question comes.
        let tabBar = el("home.row.tab-bar")
        if !tabBar.waitForExistence(timeout: 3) { el("home.row.yahui").tap() }
        XCTAssertTrue(tabBar.waitForExistence(timeout: 5), "the linked worktree's row")
        tabBar.swipeLeft()
        XCTAssertTrue(el("home.swipe.more").waitForExistence(timeout: 5), "More in its swipe actions")
        el("home.swipe.more").tap()
        let item = button("Remove Worktree")
        XCTAssertTrue(item.waitForExistence(timeout: 5), "More: Remove Worktree…")
        item.tap()
        closed(item, "More's action sheet goes")
        let again = confirmation("Remove", "from More")
        shot("dialogs-test4-removeFromMore")
        commandPeriod()
        closed(again, "⌘. cancels")
    }

    // 5. Screenshots of every dialog the iPad shows, light and dark (only with YAHUI_SHOTS).
    func test5Screenshots() throws {
        try XCTSkipIf(env["YAHUI_SHOTS"] == nil, "screenshots only")
        continueAfterFailure = true
        for theme in ["light", "dark"] {
            launch(theme, agents: true)
            func take(_ name: String, _ shown: XCUIElement, close: () -> Void) {
                if shown.waitForExistence(timeout: 6) { sleep(1); shot("dialogs-\(name)-\(theme)") } else { print("PADDIALOGS missing \(name) \(theme)") }
                close()
                sleep(1)
            }
            func outside() { at(win.maxX - 40, win.maxY - 40).tap() }
            func cancelAlert() {
                let c = app.alerts.buttons["Cancel"].firstMatch
                if c.exists { c.tap() } else { commandPeriod() }
            }

            rowMenu("yahui", "New Worktree")
            take("newWorktree", el("newWorktree.form")) { commandPeriod() }

            rowMenu("yahui", "Open Worktree")
            take("openWorktree", el("openWorktree.row.old-ui")) {
                el("openWorktree.row.old-ui").swipeLeft()
                if el("openWorktree.remove").waitForExistence(timeout: 4) { el("openWorktree.remove").tap() }
                take("removeWorktree", app.sheets.firstMatch) { commandPeriod() }
                commandPeriod()
            }

            el("home.row.meadow").swipeLeft()
            if el("home.swipe.close").waitForExistence(timeout: 4) { el("home.swipe.close").tap() }
            take("closeWorkspace", app.buttons["Close Workspace"].firstMatch) { outside() }

            el("home.row.meadow").swipeLeft()
            if el("home.swipe.more").waitForExistence(timeout: 4) { el("home.swipe.more").tap() }
            take("more", app.sheets.firstMatch) { outside() }

            rowMenu("meadow", "Rename")
            take("renameWorkspace", app.alerts.firstMatch) { cancelAlert() }

            // New Workspace Group…: only while Workspace Groups are offered (else the menu has no group item: closed).
            el("home.row.meadow").press(forDuration: 1.2)
            if label("Add to Workspace Group").waitForExistence(timeout: 4) {
                label("Add to Workspace Group").tap()
                if label("New Workspace Group").waitForExistence(timeout: 4) { label("New Workspace Group").tap() }
                take("newGroup", app.alerts.firstMatch) { cancelAlert() }
            } else {
                outside()
                sleep(1)
            }

            el("home.row.meadow").tap()
            sleep(1)
            app.typeKey("t", modifierFlags: .command)
            take("agentPick", el("agentPick.close")) { commandPeriod() }

            el("sidebar.settings").tap()
            take("settings", el("settings.done")) { commandPeriod() }

            // Last: once this question was answered, a later sheet closed by ⌘. while its text field
            // has focus leaves XCUITest's wait for the app to idle timing out on every step after it
            // (the app shows nothing moving and uses no CPU), and each step takes two minutes.
            openNewWorkspace(theme)
            take("newWorkspace", newWorkspace) {
                el("newWorkspace.folder").tap()
                el("newWorkspace.folder").typeText("-notes")
                swipeDown(newWorkspace)
                take("discard", app.buttons["Discard Changes"].firstMatch) { app.buttons["Discard Changes"].firstMatch.tap() }
            }
        }
    }

    /// Scrolls the New Workspace form down (`up`: back up) until `e` shows (at most four swipes).
    func reveal(_ e: XCUIElement, up: Bool = false) {
        var n = 0
        while !(e.exists && e.isHittable) && n < 4 { if up { newWorkspace.swipeDown() } else { newWorkspace.swipeUp() }; n += 1 }
    }

    // 6. New Workspace's folder rows in the form sheet (the demo's made-up home): the typed name's rows, the crumb
    // ~ up to the home's folders (no dot folder, broken link or file), and in a folder with more than 8, the first 8
    // and More Folders, which shows the rest in place.
    func test6FolderRows() throws {
        launch()
        openNewWorkspace("rows")
        let folder = el("newWorkspace.folder")
        // The field's text (a row scrolled far down leaves the field out of the tree).
        func text() -> String { folder.exists ? folder.value as? String ?? "" : "(no field)" }
        func holds(_ want: String) -> Bool { waitFor(5) { text() == want } }
        XCTAssertTrue(holds("~/src/meadow"), "the form starts at meadow's folder: \(text())")
        XCTAssertTrue(waitFor(5) { self.el("newWorkspace.folderRow.meadow").exists && self.el("newWorkspace.folderRow.meadow-old-ui").exists },
                      "the folders whose name starts with the typed one")
        XCTAssertFalse(el("newWorkspace.folderRow.yahui").exists, "no other folder")
        el("newWorkspace.crumb.~").tap()
        XCTAssertTrue(holds("~/"), "the crumb ~ goes up to the home: \(text())")
        for name in ["Documents", "notes", "Prototypes", "src"] {
            XCTAssertTrue(el("newWorkspace.folderRow.\(name)").waitForExistence(timeout: 5), "\(name) in the home")
        }
        for name in [".config", "broken", "todo.txt"] { XCTAssertFalse(el("newWorkspace.folderRow.\(name)").exists, "no row \(name)") }
        shot("dialogs-test6-folderRows")
        let hidden = el("newWorkspace.showHidden")
        func flip() { if hidden.switches.firstMatch.exists { hidden.switches.firstMatch.tap() } else { hidden.tap() } }
        flip()
        XCTAssertTrue(el("newWorkspace.folderRow..config").waitForExistence(timeout: 5), "Show hidden folders adds the dot folder")
        shot("dialogs-test6-hiddenFolders")
        flip()
        XCTAssertTrue(waitFor(5) { !self.el("newWorkspace.folderRow..config").exists }, "and takes it away")
        el("newWorkspace.folderRow.src").tap()
        XCTAssertTrue(holds("~/src/"), "a tap enters src: \(text())")
        XCTAssertTrue(el("newWorkspace.folderRow.carousel").waitForExistence(timeout: 5), "src's first folder")
        let more = el("newWorkspace.moreFolders")
        reveal(more)
        XCTAssertTrue(more.exists, "More Folders after 8 rows")
        XCTAssertTrue(el("newWorkspace.folderRow.tab-bar").exists, "the eighth row")
        XCTAssertFalse(el("newWorkspace.folderRow.yahui").exists, "the ninth waits for More Folders")
        shot("dialogs-test6-moreFolders")
        more.tap()
        let last = el("newWorkspace.folderRow.yahui-old-ui")
        reveal(last)
        XCTAssertTrue(last.exists && el("newWorkspace.folderRow.yahui").exists, "More Folders shows the rest in place")
        XCTAssertFalse(more.exists, "and goes")
        last.tap()
        reveal(folder, up: true)
        XCTAssertTrue(holds("~/src/yahui-old-ui/"), "the last row entered: \(text())")
    }
}
