import UIKit
import XCTest

// Workspace management from the iPhone's Home on the debug build's made-up fleet (YAHUI_UITEST_DEMO,
// DemoClient): New Workspace… from the navigation bar's "+" (All only) lands in the
// new workspace; a row's long-press Rename asks in an alert filled in with the current name; a left
// swipe's Close asks first; a repository's New Worktree… and Open Worktree… open their sheets; a
// linked worktree swipes Remove and Close; Reorder puts the list in its edit state, a drag moves a workspace,
// and Done, another tab and the background end it. New Workspace › Folder and New Worktree › Options › Folder
// list the typed folder's folders (the demo's made-up home): a tap enters one, a crumb goes back up.

final class HomeManagementTests: XCTestCase {
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        continueAfterFailure = false
        app = XCUIApplication()
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    func label(_ prefix: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH %@", prefix)).firstMatch
    }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval, _ what: String) -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(what)")
        return e
    }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }

    /// A row's long-press menu, then its item starting `title`.
    func rowMenu(_ row: String, _ title: String) {
        wait(el("home.row.\(row)"), 10, "the row \(row)").press(forDuration: 1.2)
        wait(label(title), 5, "\(title) in \(row)'s menu").tap()
    }

    /// The confirmation answered with Cancel (a dialog drawn as a popover at the touch has none: a tap outside).
    func cancelConfirmation() {
        let cancel = el("confirm.cancel"), outside = app.otherElements["PopoverDismissRegion"]
        if cancel.exists && cancel.isHittable { cancel.tap() } else if outside.exists { outside.tap() } else {
            app.windows.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.2)).tap()
        }
        XCTAssertTrue(waitFor(5) { !self.el("confirm.primary").exists }, "the confirmation went")
    }

    /// "+" over All opens New Workspace…; the workspace it makes opens (its pane screen, its one
    /// tab) and its row is in the list Back leads to. No "+" over Recent or Needs you.
    func test1NewWorkspaceLandsInIt() {
        app.showHomeTab("All")
        wait(el("home.row.meadow"), 15, "the All list")
        let plus = wait(el("home.newWorkspace"), 5, "New Workspace… in the navigation bar")
        app.showHomeTab("Recent")
        XCTAssertTrue(app.navigationBars.staticTexts["Recent"].waitForExistence(timeout: 10), "the Recent list")
        XCTAssertFalse(el("home.newWorkspace").exists, "no New Workspace… over Recent")
        app.showHomeTab("Needs you")
        wait(el("home.row.Tab bar"), 10, "the Needs you list")
        XCTAssertFalse(el("home.newWorkspace").exists, "no New Workspace… over Needs you")
        app.showHomeTab("All")
        plus.tap()
        let form = wait(el("newWorkspace.form"), 5, "the New Workspace sheet")
        let folder = wait(el("newWorkspace.folder"), 5, "the folder field")
        folder.tap()
        folder.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 40) + "~/scratch")
        app.navigationBars.buttons["Create"].tap()
        XCTAssertTrue(waitFor(10) { !form.exists }, "the sheet closed")
        let capsule = wait(el("pane.tabCapsule"), 10, "the new workspace's pane screen")
        XCTAssertEqual(capsule.value as? String, "1", "its one tab")
        el("pane.back").tap()
        wait(el("home.row.scratch"), 10, "its row in the All list")
    }

    /// Rename… asks in an alert filled in with the name; the row takes the new name. The left swipe holds
    /// Close alone (no More); Close asks first: Cancel keeps the workspace, the confirmation closes it.
    func test2RenameAndClose() {
        app.showHomeTab("All")
        rowMenu("meadow", "Rename")
        let alert = app.alerts.firstMatch
        let field = wait(alert.textFields.firstMatch, 5, "the rename alert's field")
        XCTAssertEqual(field.value as? String, "meadow", "filled in with the current name")
        if !((field.value(forKey: "hasKeyboardFocus") as? Bool) ?? false) { field.tap() }
        field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 12) + "pasture")
        alert.buttons["Rename"].tap()
        let row = wait(el("home.row.pasture"), 10, "the row under its new name")
        XCTAssertFalse(el("home.row.meadow").exists, "the old name gone")

        row.swipeLeft()
        wait(el("home.swipe.close"), 5, "Close in the swipe actions").tap()
        wait(el("confirm.primary"), 5, "the close confirmation")
        cancelConfirmation()
        XCTAssertTrue(row.exists, "Cancel keeps the workspace")
        row.swipeLeft()
        let close = wait(el("home.swipe.close"), 5, "Close in the swipe actions again")
        XCTAssertFalse(el("home.swipe.more").exists, "no More on iPhone")
        XCTAssertFalse(el("home.swipe.remove").exists, "Remove only on a linked worktree")
        close.tap()
        wait(el("confirm.primary"), 5, "the close confirmation").tap()
        XCTAssertTrue(waitFor(10) { !self.el("home.row.pasture").exists }, "closed: the row goes")
    }

    /// A repository's long-press menu opens New Worktree… and Open Worktree…; a linked worktree's left
    /// swipe holds Remove, then Close at the edge, and Remove asks first.
    func test3WorktreeSheetsAndSwipe() {
        app.showHomeTab("All")
        rowMenu("yahui", "New Worktree")
        let form = wait(el("newWorktree.form"), 5, "the New Worktree sheet")
        el("newWorktree.cancel").tap()
        XCTAssertTrue(waitFor(5) { !form.exists }, "Cancel closes New Worktree")
        rowMenu("yahui", "Open Worktree")
        let list = wait(el("openWorktree.list"), 5, "the Open Worktree sheet")
        wait(el("openWorktree.row.tab-bar"), 5, "the repository's checkouts")
        el("openWorktree.cancel").tap()
        XCTAssertTrue(waitFor(5) { !list.exists }, "Cancel closes Open Worktree")

        let tabBar = el("home.row.tab-bar")
        if !tabBar.waitForExistence(timeout: 3) { el("home.row.yahui").tap() }
        wait(tabBar, 5, "the linked worktree's row").swipeLeft()
        let remove = wait(el("home.swipe.remove"), 5, "Remove in the swipe actions")
        let close = wait(el("home.swipe.close"), 5, "Close in the swipe actions")
        XCTAssertFalse(el("home.swipe.more").exists, "no More on iPhone")
        XCTAssertLessThan(remove.frame.midX, close.frame.midX, "Remove, then Close at the edge")
        remove.tap()
        wait(el("confirm.primary"), 5, "the remove confirmation")
        cancelConfirmation()
        XCTAssertTrue(tabBar.exists, "Cancel keeps the worktree")
    }

    /// The system's drag handle of a row in the list's edit state.
    func handle(_ row: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Reorder' AND label CONTAINS %@", row)).firstMatch
    }

    /// Reorder (in place of Move Up and Move Down) puts the list in its edit state: Done in place of "+", a drag
    /// handle on each workspace that moves; a drag carries meadow above yahui and the list at rest keeps that
    /// order. Done, another tab and the app going to the background each end the edit state. Recent has no Reorder; a
    /// Workspace Group's list neither (while Workspace Groups are offered).
    func test4ReorderEditState() {
        app.showHomeTab("All")
        let meadow = wait(el("home.row.meadow"), 15, "the All list"), yahui = wait(el("home.row.yahui"), 5, "yahui")
        XCTAssertLessThan(yahui.frame.minY, meadow.frame.minY, "yahui above meadow at first")
        meadow.press(forDuration: 1.2)
        let reorder = wait(label("Reorder"), 5, "Reorder in meadow's menu")
        XCTAssertFalse(label("Move Up").exists || label("Move Down").exists, "no Move Up / Move Down")
        reorder.tap()
        let done = wait(el("home.reorder.done"), 5, "Done in the navigation bar")
        XCTAssertFalse(el("home.newWorkspace").exists, "Done in place of New Workspace…")
        let grip = handle("meadow"), row = wait(el("home.row.meadow"), 5, "meadow in the edit state")
        let handles = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Reorder'"))
        let start: XCUICoordinate
        if grip.waitForExistence(timeout: 5) {
            XCTAssertFalse(handle("~").exists, "no handle on a workspace alone in Home")
            XCTAssertFalse(handle("sensors").exists, "no handle on an offline machine's workspace")
            start = grip.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        } else {
            // The handle not named by its row: where it is drawn, at the row's trailing end.
            print("REORDER handles: \(handles.allElementsBoundByIndex.map { $0.label })")
            XCTAssertGreaterThan(handles.count, 0, "drag handles in the edit state")
            start = app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: app.frame.maxX - 36, dy: row.frame.midY))
        }
        let target = wait(el("home.row.yahui"), 5, "yahui in the edit state")
        start.press(forDuration: 0.6, thenDragTo: target.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.1)),
                    withVelocity: .slow, thenHoldForDuration: 0.4)
        XCTAssertTrue(waitFor(5) { self.el("home.row.meadow").frame.minY < self.el("home.row.yahui").frame.minY }, "dragged above yahui")
        done.tap()
        XCTAssertTrue(waitFor(5) { !self.el("home.reorder.done").exists }, "Done ends the edit state")
        wait(el("home.newWorkspace"), 5, "New Workspace… back")
        XCTAssertTrue(waitFor(5) { self.el("home.row.meadow").frame.minY < self.el("home.row.yahui").frame.minY },
                      "the list at rest keeps the new order")

        // Another tab ends it.
        rowMenu("meadow", "Reorder")
        wait(el("home.reorder.done"), 5, "the edit state again")
        app.showHomeTab("Needs you")
        app.showHomeTab("All")
        wait(el("home.newWorkspace"), 5, "New Workspace… after another tab")
        XCTAssertFalse(el("home.reorder.done").exists, "another tab ends the edit state")

        // The app going to the background ends it.
        rowMenu("meadow", "Reorder")
        wait(el("home.reorder.done"), 5, "the edit state again")
        XCUIDevice.shared.press(.home)
        RunLoop.current.run(until: Date().addingTimeInterval(2))
        app.activate()
        wait(el("home.newWorkspace"), 10, "New Workspace… after the background")
        XCTAssertFalse(el("home.reorder.done").exists, "the background ends the edit state")

        // Recent (meadow shown once): no Reorder, no Move Up / Move Down.
        el("home.row.meadow").tap()
        wait(el("pane.back"), 10, "meadow's pane screen").tap()
        XCTAssertTrue(waitFor(10) { self.app.onHome }, "Home")
        app.showHomeTab("Recent")
        wait(el("home.row.meadow"), 5, "meadow under Recent").press(forDuration: 1.2)
        wait(label("Rename"), 5, "meadow's menu under Recent")
        XCTAssertFalse(label("Reorder").exists || label("Move Up").exists || label("Move Down").exists, "nothing to reorder there")
        app.windows.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.88)).tap()
        XCTAssertTrue(label("Rename").waitForNonExistence(timeout: 5), "the menu closed")

        // A Workspace Group's list: no Reorder, no Move Up / Move Down (only while Workspace Groups are offered).
        guard app.homeTabButton("Groups").exists else { return }
        app.showHomeTab("Groups")
        wait(el("groups.pick.Release"), 5, "the column of groups").tap()
        wait(el("home.row.meadow"), 5, "meadow in Release").press(forDuration: 1.2)
        wait(label("Rename"), 5, "meadow's menu in the Groups tab")
        XCTAssertFalse(label("Reorder").exists || label("Move Up").exists || label("Move Down").exists, "nothing to reorder there")
    }

    // MARK: The folder rows under a path field (the demo's made-up home, DemoFiles)

    func hasFocus(_ e: XCUIElement) -> Bool { (e.value(forKey: "hasKeyboardFocus") as? Bool) ?? false }

    /// The folder rows under a form's path field, top to bottom (their names).
    func folderRows(_ form: String) -> [String] {
        let prefix = "\(form).folderRow."
        var top: [String: CGFloat] = [:]
        for e in app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH %@", prefix)).allElementsBoundByIndex {
            let name = String(e.identifier.dropFirst(prefix.count))
            top[name] = min(top[name] ?? .greatestFiniteMagnitude, e.frame.minY)
        }
        return top.sorted { $0.value < $1.value }.map(\.key)
    }

    func expectRows(_ names: [String], _ what: String, form: String = "newWorkspace", _ t: TimeInterval = 5) {
        XCTAssertTrue(waitFor(t) { self.folderRows(form) == names }, "\(what): \(folderRows(form)), not \(names)")
    }

    func expectText(_ field: XCUIElement, _ text: String, _ what: String) {
        XCTAssertTrue(waitFor(5) { field.value as? String == text }, "\(what): the field holds \(field.value ?? "nothing"), not \(text)")
    }

    func flip(_ toggle: XCUIElement) {
        if toggle.switches.firstMatch.exists { toggle.switches.firstMatch.tap() } else { toggle.tap() }
    }

    /// The field emptied, then `text` typed (focused first, the caret at the text's end).
    func retype(_ field: XCUIElement, _ text: String) {
        if !hasFocus(field) { field.coordinate(withNormalizedOffset: CGVector(dx: 0.95, dy: 0.5)).tap() }
        field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 40) + text)
    }

    /// New Workspace from the navigation bar's "+": the form starts at the home.
    @discardableResult
    func openNewWorkspaceAtHome() -> (form: XCUIElement, folder: XCUIElement) {
        app.showHomeTab("All")
        wait(el("home.row.meadow"), 15, "the All list")
        wait(el("home.newWorkspace"), 5, "New Workspace… in the navigation bar").tap()
        let form = wait(el("newWorkspace.form"), 5, "the New Workspace sheet")
        let folder = wait(el("newWorkspace.folder"), 5, "the folder field")
        expectText(folder, "~/", "the form starts at the home")
        return (form, folder)
    }

    static let home = ["Documents", "notes", "Prototypes", "src"]

    /// New Workspace lists the next level of the typed folder at once: folders and a symlink to one, no file, no
    /// broken link, no dot folder until Show hidden folders is on (and off again). A tap enters a folder, the
    /// crumb ~ goes back up, typing narrows, a dot prefix lists the dot folder with the switch off, an empty
    /// field lists nothing; with the keyboard closed the rows stay and a tap still enters.
    func test5NewWorkspaceFolderRows() {
        let (_, folder) = openNewWorkspaceAtHome()
        expectRows(Self.home, "the home's folders")
        let hidden = wait(el("newWorkspace.showHidden"), 5, "Show hidden folders (the home has a dot folder)")
        el("newWorkspace.folderRow.Prototypes").tap()
        expectText(folder, "~/Prototypes/", "a tap enters Prototypes")
        expectRows(["meadow", "orchard"], "Prototypes' folders")
        XCTAssertFalse(el("newWorkspace.showHidden").exists, "no dot folder there: no switch")
        wait(el("newWorkspace.crumb.~"), 5, "the crumbs").tap()
        expectText(folder, "~/", "the crumb ~ goes back")
        expectRows(Self.home, "the home's folders again")
        flip(hidden)
        expectRows([".config"] + Self.home, "Show hidden folders adds the dot folder")
        flip(hidden)
        expectRows(Self.home, "and takes it away")
        retype(folder, "~/Pro")
        expectRows(["Prototypes"], "typing narrows to one row")
        retype(folder, "~/.c")
        expectRows([".config"], "a dot prefix lists the dot folder with the switch off")
        retype(folder, "")
        expectRows([], "an empty field lists nothing")
        XCTAssertFalse(el("newWorkspace.showHidden").exists, "nor the switch")
        folder.typeText("~/")
        expectRows(Self.home, "typed again")
        // The keyboard closed with its Return key (without a software keyboard: Return in the field).
        let enter = app.keyboards.buttons.matching(NSPredicate(format: "label ==[c] 'return'")).firstMatch
        if enter.exists { enter.tap() } else { folder.typeText("\n") }
        XCTAssertTrue(waitFor(5) { !self.hasFocus(folder) }, "the keyboard closed")
        XCTAssertTrue(el("newWorkspace.form").exists, "the form stays")
        expectRows(Self.home, "the rows with the keyboard closed")
        el("newWorkspace.folderRow.src").tap()
        expectText(folder, "~/src/", "a tap with the keyboard closed enters src")
        XCTAssertFalse(hasFocus(folder), "the keyboard stays closed")
    }

    /// The folder rows' other states and depth: a folder read slowly shows the loading row, then its folders; one
    /// that cannot be read shows the permission note and no rows; the deepest folder (a file alone) lists nothing,
    /// and a crumb in the middle goes back to that folder's rows. Create with a chosen folder (`~/Prototypes/orchard/`)
    /// makes the workspace there.
    func test6FolderRowStatesAndDepth() {
        let (form, folder) = openNewWorkspaceAtHome()
        wait(el("newWorkspace.folderRow.notes"), 5, "notes").tap()
        wait(el("newWorkspace.folderLoading"), 3, "the loading row while notes is read")
        expectRows(["drafts"], "notes' folder once read", 8)
        XCTAssertFalse(el("newWorkspace.folderLoading").exists, "the loading row gone")
        wait(el("newWorkspace.crumb.~"), 5, "the crumb ~").tap()
        wait(el("newWorkspace.folderRow.Documents"), 5, "Documents").tap()
        wait(el("newWorkspace.folderPermission"), 5, "Documents can't be read: the note")
        expectRows([], "no rows with the note")
        el("newWorkspace.crumb.~").tap()
        for name in ["src", "meadow", "Sources", "Meadow", "Index"] {
            wait(el("newWorkspace.folderRow.\(name)"), 5, "the row \(name)").tap()
        }
        expectText(folder, "~/src/meadow/Sources/Meadow/Index/", "five taps down")
        expectRows([], "a file alone there: no rows")
        wait(el("newWorkspace.crumb.meadow"), 5, "the crumb meadow").tap()
        expectText(folder, "~/src/meadow/", "the crumb goes back to meadow")
        expectRows(["docs", "Sources", "Tests"], "meadow's folders")
        el("newWorkspace.crumb.~").tap()
        wait(el("newWorkspace.folderRow.Prototypes"), 5, "Prototypes").tap()
        wait(el("newWorkspace.folderRow.orchard"), 5, "orchard").tap()
        expectText(folder, "~/Prototypes/orchard/", "orchard chosen")
        app.navigationBars.buttons["Create"].tap()
        XCTAssertTrue(waitFor(10) { !form.exists }, "the sheet closed")
        wait(el("pane.tabCapsule"), 10, "the new workspace's pane screen")
        el("pane.back").tap()
        wait(el("home.row.orchard"), 10, "its row, named by the chosen folder")
    }

    /// New Worktree › Options › Folder: nothing listed while it is empty (the default location); `~/` typed lists the
    /// home's folders with Show hidden folders, and a tap enters one.
    func test7NewWorktreeFolderRows() {
        app.showHomeTab("All")
        rowMenu("yahui", "New Worktree")
        wait(el("newWorktree.form"), 5, "the New Worktree sheet")
        wait(label("Options"), 5, "Options").tap()
        let folder = wait(el("newWorktree.folder"), 5, "Options › Folder")
        expectRows([], "the empty folder lists nothing", form: "newWorktree")
        folder.tap()
        folder.typeText("~/")
        expectRows(Self.home, "the home's folders under Folder", form: "newWorktree")
        wait(el("newWorktree.showHidden"), 5, "Show hidden folders")
        el("newWorktree.folderRow.Prototypes").tap()
        expectText(folder, "~/Prototypes/", "a tap enters Prototypes")
        expectRows(["meadow", "orchard"], "Prototypes' folders", form: "newWorktree")
    }
}
