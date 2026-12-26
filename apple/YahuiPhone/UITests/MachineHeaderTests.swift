import UIKit
import XCTest

// Machine headers on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient; YAHUI_UITEST_DEMO_STILL: no agent
// works, so no coin's arc turns and the lists rest): under the project on two machines (carousel, on studio and
// build-box) each machine is a header line with its workspace right after it; every machine header folds its rows on a
// tap, closed it shows its agents' coins, and the fold stays across a launch. A row opened in place shows no coins of
// its children. iPhone (the All tab) and iPad (the sidebar's All chip). Pictures (YAHUI_SHOTS:
// header-*.png).

final class MachineHeaderTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    var pad: Bool { UIDevice.current.userInterfaceIdiom == .pad }

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
        if pad { XCUIDevice.shared.orientation = .landscapeLeft }
    }

    func launch(reset: Bool = true) {
        app.launchArguments = (reset ? ["-YahuiReset"] : []) + ["-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_STILL"] = "1"
        app.launch()
        if pad {
            let all = el("sidebar.tab.all")
            if !all.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
            wait(all, 10, "the sidebar's chips")
        }
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent("header-\(name).png"))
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

    /// The list `name` shown: the iPhone's tab, the iPad sidebar's chip.
    func show(_ name: String) {
        if pad {
            wait(el("sidebar.tab.\(name.lowercased())"), 10, "the \(name) chip").tap()
        } else {
            app.showHomeTab(name)
        }
    }

    /// The lines with identifier `id` on screen, from one snapshot, top to bottom.
    func frames(_ id: String) -> [CGRect] {
        let a: XCUIApplication = app
        return MainActor.assumeIsolated {
            guard let root = try? a.snapshot() else { return [] }
            var out: [CGRect] = []
            var queue = [root]
            while !queue.isEmpty {
                let s = queue.removeFirst()
                if s.identifier == id, s.frame.height > 0 { out.append(s.frame) }
                queue += s.children
            }
            // One line may be several elements with its identifier (its cell and its button): one frame per line.
            var lines: [CGRect] = []
            for f in out.sorted(by: { $0.minY < $1.minY }) where !lines.contains(where: { abs($0.midY - f.midY) < 4 }) { lines.append(f) }
            return lines
        }
    }

    /// Coins drawn on the line of `frame`.
    func coins(on frame: CGRect) -> Int { frames("home.coins").filter { $0.midY > frame.minY && $0.midY < frame.maxY }.count }

    /// Projects grouped across machines (Settings › Appearance), Settings closed.
    func groupProjects() {
        guard pad else { return app.setGroupProjects(true) }
        // The iPad's Settings: Appearance's page, then Settings closed from there.
        app.homeTabButton("Settings").tap()
        wait(el("settings.appearance"), 10, "Settings › Appearance").tap()
        let toggle = el("settings.groupProjects")
        for _ in 0..<6 where !toggle.waitForExistence(timeout: 1) || !toggle.isHittable { app.swipeUp() }
        if (toggle.value as? String) != "1" {
            if toggle.switches.firstMatch.exists { toggle.switches.firstMatch.tap() } else { toggle.tap() }
        }
        XCTAssertTrue(waitFor(5) { (toggle.value as? String) == "1" }, "Group matching projects across machines on")
        if !el("settings.done").isHittable, app.navigationBars.buttons.firstMatch.exists { app.navigationBars.buttons.firstMatch.tap() }
        app.closeSettings()
    }

    func test1AProjectsMachinesAreHeadersThatFold() throws {
        launch()
        // All, projects not grouped: build-box's header folds its rows, closed it shows their agents' coins.
        show("All")
        let box = wait(el("home.section.build-box"), 20, "build-box's header")
        wait(el("home.row.kingfish"), 5, "build-box's rows")
        print("MACHINEHEADER height \(box.frame.height)")
        XCTAssertGreaterThanOrEqual(box.frame.height, 30, "the whole line a target")
        XCTAssertEqual(box.value as? String, "expanded")
        XCTAssertEqual(coins(on: box.frame), 0, "open: no coins on the header")
        XCTAssertEqual(frames("home.row.carousel").count, 2, "studio's carousel and build-box's")
        box.tap()
        XCTAssertTrue(waitFor(5) { !self.el("home.row.kingfish").exists && self.frames("home.row.carousel").count == 1 }, "closed: its rows go")
        XCTAssertEqual(box.value as? String, "collapsed")
        XCTAssertGreaterThan(coins(on: el("home.section.build-box").frame), 0, "closed: its agents' coins")
        wait(el("home.section.pi-lab"), 5, "the offline machine")
        shot("machines-closed-\(pad ? "pad" : "phone")")
        box.tap()
        XCTAssertTrue(waitFor(5) { self.el("home.row.kingfish").exists }, "open again: its rows back")
        XCTAssertEqual(coins(on: el("home.section.build-box").frame), 0)

        // The project on two machines, in All's Projects section (before the machines' own sections, so the first
        // studio and build-box headers are the project's): each machine a header, its workspace right after it, no
        // machine row.
        groupProjects()
        show("All")
        wait(el("home.section.Projects"), 15, "All's Projects section")
        let project = wait(el("home.row.carousel"), 15, "the project on two machines")
        XCTAssertEqual(project.value as? String, "collapsed")
        project.tap()
        let studio = wait(el("home.section.studio"), 5, "studio's header under the project")
        let build = wait(el("home.section.build-box"), 5, "build-box's header under the project")
        XCTAssertFalse(el("home.row.studio").exists || el("home.row.build-box").exists, "no machine rows")
        var rows = frames("home.row.carousel")
        XCTAssertEqual(rows.count, 3, "the project and its two workspaces: \(rows)")
        if rows.count == 3 {
            XCTAssertLessThan(rows[0].maxY, studio.frame.midY + 1, "the project above the headers")
            XCTAssertLessThan(studio.frame.maxY, rows[1].midY, "studio's workspace under its header")
            XCTAssertLessThan(rows[1].maxY, build.frame.midY, "build-box's header after it")
            XCTAssertLessThan(build.frame.maxY, rows[2].midY, "build-box's workspace under its header")
            XCTAssertLessThan(rows[2].minY - build.frame.maxY, 8, "right under it")
            XCTAssertEqual(abs(studio.frame.minX - build.frame.minX), 0, accuracy: 1, "the headers at one indent")
        }
        shot("project-open-\(pad ? "pad" : "phone")")
        // A tap on a header under the project: its rows go, its coins show; again: back.
        build.tap()
        XCTAssertTrue(waitFor(5) { self.frames("home.row.carousel").count == 2 }, "build-box's workspace hidden")
        XCTAssertGreaterThan(coins(on: el("home.section.build-box").frame), 0, "closed: its agents' coins")
        shot("project-machine-closed-\(pad ? "pad" : "phone")")
        build.tap()
        XCTAssertTrue(waitFor(5) { self.frames("home.row.carousel").count == 3 }, "build-box's workspace back")
        XCTAssertEqual(coins(on: el("home.section.build-box").frame), 0)
        // A tap on the workspace under build-box's header opens it.
        rows = frames("home.row.carousel")
        guard let last = rows.last else { return XCTFail("no workspace rows") }
        app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: last.midX, dy: last.midY)).tap()
        if pad {
            XCTAssertTrue(waitFor(10) { self.el("tab.capsule.m-build-w0-t0").exists }, "the window shows build-box's carousel")
        } else {
            let capsule = wait(el("pane.tabCapsule"), 10, "build-box's carousel")
            XCTAssertEqual(capsule.value as? String, "index", "its tab")
            el("pane.back").tap()
            wait(el("home.section.build-box"), 5, "back in All")
        }
        // Closed, the fold stays across a launch.
        el("home.section.build-box").tap()
        XCTAssertTrue(waitFor(5) { (self.el("home.section.build-box").value as? String) == "collapsed" })
        app.terminate()
        launch(reset: false)
        show("All")
        let again = wait(el("home.row.carousel"), 15, "the project after a launch")
        if (again.value as? String) == "collapsed" { again.tap() }
        let kept = wait(el("home.section.build-box"), 5, "build-box's header after a launch")
        XCTAssertEqual(kept.value as? String, "collapsed", "the fold kept")
        XCTAssertEqual(frames("home.row.carousel").count, 2, "its workspace still hidden")
        kept.tap()
        XCTAssertTrue(waitFor(5) { self.frames("home.row.carousel").count == 3 })
    }

    /// A parent row (yahui: its worktrees' agents) shows their coins while closed, none while open, again when closed.
    func test2ARowOpenInPlaceShowsNoCoinsOfItsChildren() throws {
        launch()
        show("All")
        let yahui = wait(el("home.row.yahui"), 20, "the repository with its worktrees")
        XCTAssertEqual(yahui.value as? String, "collapsed")
        // The repository's row: the top line titled yahui (open, its own line under it has the same title).
        let row = { self.frames("home.row.yahui").first ?? .zero }
        XCTAssertGreaterThan(coins(on: row()), 0, "closed: its children's coins")
        yahui.tap()
        wait(el("home.row.tab-bar"), 5, "its worktrees, in place")
        XCTAssertTrue(waitFor(5) { self.coins(on: row()) == 0 }, "open: none on it")
        XCTAssertGreaterThan(coins(on: el("home.row.tab-bar").frame), 0, "its worktree shows its own")
        shot("row-open-\(pad ? "pad" : "phone")")
        let r = row()
        app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: r.midX, dy: r.midY)).tap()
        XCTAssertTrue(waitFor(5) { !self.el("home.row.tab-bar").exists }, "closed again")
        XCTAssertTrue(waitFor(5) { self.coins(on: row()) > 0 }, "closed: the coins again")
    }
}
