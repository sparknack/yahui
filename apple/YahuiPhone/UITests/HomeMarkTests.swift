import UIKit
import XCTest

// The marks that lead the lists' rows, on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient;
// YAHUI_UITEST_DEMO_HOMES: studio's home folder holds notes and scratch beside its home workspace `~`;
// YAHUI_UITEST_DEMO_STILL: no agent works, so the lists rest), with "Group matching projects across machines" on: the
// project on two machines (carousel, studio's workspace first) is led by its first main workspace's colour, studio's,
// not the folder; studio's Home row is its home workspace: led by its colour, it opens in place as a repository with
// its worktrees does, the home workspace's own line first and the other workspaces of the home folder after it, `~`
// on none of them; that line opens the home workspace. iPhone (All) and iPad (the sidebar's All chip). Pictures
// (YAHUI_SHOTS: marks-*-light.png, marks-*-dark.png).

final class HomeMarkTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    var pad: Bool { UIDevice.current.userInterfaceIdiom == .pad }

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
        if pad { XCUIDevice.shared.orientation = .landscapeLeft }
    }

    func launch(theme: String) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", theme]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_HOMES"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_STILL"] = "1"
        app.launch()
        if pad {
            let all = el("sidebar.tab.all")
            if !all.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
            wait(all, 10, "the sidebar's chips")
            // Settings › Appearance › Group matching projects across machines (off in a reset app).
            wait(el("sidebar.settings"), 5, "the sidebar's gear").tap()
            wait(el("settings.appearance"), 5, "Settings › Appearance").tap()
            let toggle = el("settings.groupProjects")
            for _ in 0..<6 where !toggle.waitForExistence(timeout: 1) || !toggle.isHittable { app.switches.firstMatch.swipeUp() }
            wait(toggle, 5, "Group matching projects across machines")
            if (toggle.value as? String) != "1" {
                if toggle.switches.firstMatch.exists { toggle.switches.firstMatch.tap() } else { toggle.tap() }
            }
            XCTAssertTrue(waitFor(5) { (toggle.value as? String) == "1" }, "projects grouped across machines")
            el("settings.done").tap()
            wait(all, 10, "the sidebar's chips").tap()
        } else {
            app.setGroupProjects(true)
            app.showHomeTab("All")
        }
    }

    /// The colour at the middle of `e` (an element's own picture), as red, green, blue.
    func middle(_ e: XCUIElement) -> [Int] {
        guard let cg = e.screenshot().image.cgImage else { return [] }
        let w = cg.width, h = cg.height
        var px = [UInt8](repeating: 0, count: w * h * 4)
        let ctx = CGContext(data: &px, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        ctx?.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
        let i = ((h / 2) * w + w / 2) * 4
        return [Int(px[i]), Int(px[i + 1]), Int(px[i + 2])]
    }

    func same(_ a: [Int], _ b: [Int]) -> Bool { a.count == 3 && b.count == 3 && zip(a, b).allSatisfy { abs($0 - $1) <= 12 } }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent("marks-\(name).png"))
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 15, _ what: String = "", file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(what.isEmpty ? e.description : what)", file: file, line: line)
        return e
    }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }

    /// `icon` is drawn on `row`'s line.
    func leads(_ icon: XCUIElement, _ row: XCUIElement) -> Bool {
        icon.exists && row.exists && row.frame.insetBy(dx: -2, dy: -2).contains(icon.frame)
    }

    /// Studio's Home row opened in place: its lines, the home workspace's own first.
    func openHome() -> XCUIElementQuery {
        let home = wait(el("home.row.Home"), 15, "studio's Home row")
        if (home.value as? String) != "expanded" { home.tap() }
        XCTAssertTrue(waitFor(5) { (home.value as? String) == "expanded" }, "the Home row opens in place")
        wait(el("home.row.notes"), 5, "notes under Home")
        wait(el("home.row.scratch"), 5, "scratch under Home")
        return app.descendants(matching: .any).matching(identifier: "home.row.Home")
    }

    func test1ProjectAndHomeCarryAWorkspacesMark() throws {
        launch(theme: "light")
        // The first carousel row is the project's (Projects comes first); it opens its machines in place.
        let carousel = wait(el("home.row.carousel"), 15, "the project on two machines")
        XCTAssertTrue(waitFor(5) { ["collapsed", "expanded"].contains(carousel.value as? String) }, "carousel is the project's row")
        let blocks = app.descendants(matching: .any).matching(identifier: "home.icon.block.carousel")
        XCTAssertTrue(waitFor(5) { blocks.allElementsBoundByIndex.contains { self.leads($0, carousel) } },
                      "carousel is led by a colour block, not the folder")
        if (carousel.value as? String) != "expanded" { carousel.tap() }
        XCTAssertTrue(waitFor(5) { blocks.count == 3 }, "the project and its workspace on each machine, each led by its colour")
        let led = blocks.allElementsBoundByIndex.sorted { $0.frame.minY < $1.frame.minY }
        let (project, studio, build) = (middle(led[0]), middle(led[1]), middle(led[2]))
        XCTAssertTrue(same(project, studio) && !same(project, build),
                      "the project's colour is its first main workspace's (studio \(studio)), not build-box's \(build): \(project)")
        shot("project-light")
        carousel.tap()
        XCTAssertTrue(waitFor(5) { (carousel.value as? String) == "collapsed" }, "the project folds again")
        let home = wait(el("home.row.Home"), 5, "studio's Home row")
        XCTAssertTrue(leads(el("home.icon.block.Home"), home), "the Home row is led by the home workspace's colour")
        XCTAssertFalse(el("home.row.~").exists, "the home workspace is the Home row, not a line of its own")
        shot("closed-light")

        let lines = openHome()
        let notes = el("home.row.notes").frame
        let below = lines.allElementsBoundByIndex.filter { $0.frame.minY >= home.frame.maxY - 1 && $0.frame.maxY <= notes.minY + 1 }
        XCTAssertFalse(below.isEmpty, "the home workspace's own line first under the Home row, before notes")
        guard let own = below.first else { return }
        XCTAssertTrue(leads(el("home.icon.block.notes"), el("home.row.notes")), "notes keeps its own colour")
        XCTAssertFalse(el("home.row.~").exists, "no ~ among the lines")
        sleep(1)
        shot("open-light")

        own.tap()
        if pad {
            XCTAssertTrue(waitFor(10) { own.isSelected }, "the home workspace is what the window shows")
        } else {
            wait(el("pane.back"), 10, "the home workspace's pane screen")
        }
        sleep(1)
        shot("opened-light")
    }

    func test2PicturesInDark() throws {
        launch(theme: "dark")
        let carousel = wait(el("home.row.carousel"), 15, "the project on two machines")
        if (carousel.value as? String) != "expanded" { carousel.tap() }
        sleep(1)
        shot("project-dark")
        carousel.tap()
        sleep(1)
        shot("closed-dark")
        _ = openHome()
        sleep(1)
        shot("open-dark")
    }
}
