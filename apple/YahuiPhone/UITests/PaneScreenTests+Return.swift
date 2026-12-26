import XCTest

// The way back from the pane screen to Home, frame by frame: the app writes a line for every frame of the push and of
// the return (YAHUI_UITEST_RETURN_LOG: where the pane is, the tab bar's state and place, Home's list's bottom inset and
// offset, as drawn), and the test takes screenshots while the finger moves (YAHUI_SHOTS). And a start on a pane screen
// (the stack kept from the last run): the edge swipe goes back to Home there too.

extension PaneScreenTests {
    /// One frame of the return log: its `name=value` words.
    struct ReturnFrame {
        let words: [String: String]
        var phase: String { words["phase"] ?? "" }
        func number(_ name: String) -> Double { Double(words[name] ?? "") ?? .nan }
        var pane: Double { number("pane") }
        /// The tab bar's frame as drawn: x, y, width, height.
        var bar: [Double] { (words["bar"] ?? "").split(separator: ",").compactMap { Double($0) } }
        /// The tab bar is drawn: not hidden, not transparent, and on the screen.
        func barShown(height: Double) -> Bool {
            number("tbHidden") == 0 && number("barHidden") == 0 && number("alpha") > 0.05 && bar.count == 4 && bar[1] < height
        }
        var line: String { words.sorted { $0.key < $1.key }.map { "\($0.key)=\($0.value)" }.joined(separator: " ") }
    }

    /// The file the app writes the frames to, new for each run.
    func returnLogFile(_ name: String) -> URL {
        let dir = env["YAHUI_SHOTS"].map { URL(fileURLWithPath: $0) } ?? URL(fileURLWithPath: NSTemporaryDirectory())
        return dir.appendingPathComponent("return-\(name)-\(Int(Date().timeIntervalSince1970 * 1000)).txt")
    }

    func returnFrames(_ file: URL) -> [ReturnFrame] {
        let text = (try? String(contentsOf: file, encoding: .utf8)) ?? ""
        return text.split(separator: "\n").map { line in
            ReturnFrame(words: Dictionary(line.split(separator: " ").compactMap { w -> (String, String)? in
                let p = w.split(separator: "=", maxSplits: 1)
                return p.count == 2 ? (String(p[0]), String(p[1])) : nil
            }, uniquingKeysWith: { $1 }))
        }
    }

    /// Screenshots, one after another, while `touch` runs and for `after` seconds more (`name-NN.png`).
    func frames(_ name: String, while touch: TouchPath.Running, after: TimeInterval = 0.6) {
        var n = 0, end: Date?
        while end.map({ Date() < $0 }) ?? true {
            if end == nil, touch.done { end = Date().addingTimeInterval(after) }
            let png = XCUIScreen.main.screenshot().pngRepresentation
            if let dir = env["YAHUI_SHOTS"] {
                try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent(String(format: "%@-%02d.png", name, n)))
            }
            n += 1
        }
    }

    /// Home's list keeps the tab bar's room at its bottom and its place in every frame of the push and the return:
    /// its bottom inset and offset are the ones it had at rest before the push.
    func assertListHeld(_ log: [ReturnFrame], _ what: String, file: StaticString = #filePath, line: UInt = #line) {
        guard let rest = log.first(where: { $0.phase == "push" }) else {
            return XCTFail("\(what): no frame of the push", file: file, line: line)
        }
        // Drawn frames only (the list's first frame back in the window is not laid out yet).
        for f in log where f.number("rootIn") == 1 && !f.number("inset").isNaN {
            XCTAssertEqual(f.number("inset"), rest.number("inset"), accuracy: 0.5, "\(what): the list's bottom inset: \(f.line)", file: file, line: line)
            XCTAssertEqual(f.number("offset"), rest.number("offset"), accuracy: 0.5, "\(what): the list's offset: \(f.line)", file: file, line: line)
        }
    }

    /// The back circle: the tab bar comes in with the pop's animation (drawn in the frames while the pane slides away),
    /// and Home's list keeps the bar's room meanwhile.
    func test16ReturnByTheBackCircleBringsTheBar() throws {
        let file = returnLogFile("back-circle")
        app.launchEnvironment["YAHUI_UITEST_RETURN_LOG"] = file.path
        launch()
        openMeadow()
        sleep(2)
        let back = wait(el("pane.back"), 5, "the back circle").frame
        let touch = try TouchPath(down: screen(CGPoint(x: back.midX, y: back.midY)), hold: 0.05).start(in: app)
        frames("return-back-circle", while: touch, after: 0.8)
        try touch.wait()
        XCTAssertTrue(waitFor(5) { self.app.onHome }, "Home")
        sleep(1)
        let log = returnFrames(file)
        let width = Double(window.width), height = Double(window.height)
        let moving = log.filter { $0.phase == "back" && $0.pane > width * 0.1 && $0.pane < width * 0.9 }
        XCTAssertFalse(moving.isEmpty, "frames while the pane slides away: \(log.map(\.line).joined(separator: "\n"))")
        XCTAssertTrue(moving.contains { $0.barShown(height: height) }, "the bar drawn while the pane slides away:\n\(log.map(\.line).joined(separator: "\n"))")
        assertListHeld(log, "the back circle")
    }

    /// The edge swipe: held halfway, the tab bar is part way in (it follows the finger); back near the edge and let go
    /// short, it goes back under the pane; carried through, it is there with Home. Home's list keeps the bar's room in
    /// every frame.
    func test17ReturnByTheEdgeSwipeFollowsTheFinger() throws {
        let file = returnLogFile("edge-swipe")
        app.launchEnvironment["YAHUI_UITEST_RETURN_LOG"] = file.path
        launch()
        openMeadow()
        sleep(2)
        let width = Double(window.width), height = Double(window.height)
        let y = window.height * 0.55
        var short = TouchPath(down: screen(CGPoint(x: 1, y: y)), hold: 0.05)
        short.move(to: screen(CGPoint(x: window.width * 0.5, y: y)), speed: 250, rest: 1.5)
        short.move(to: screen(CGPoint(x: window.width * 0.1, y: y)), speed: 250, rest: 0.6)
        let touch = try short.start(in: app)
        frames("return-edge-short", while: touch, after: 0.8)
        try touch.wait()
        XCTAssertTrue(waitFor(3) { self.el("pane.tabCapsule").isHittable }, "let go short: still the pane screen")
        let held = returnFrames(file).filter { $0.phase == "back" && abs($0.pane - width * 0.5) < width * 0.12 }
        XCTAssertFalse(held.isEmpty, "frames while held halfway: \(returnFrames(file).map(\.line).joined(separator: "\n"))")
        let rest = returnFrames(file).last { $0.phase == "push" }
        let partWay = held.filter { f in
            guard f.barShown(height: height), let r = rest?.bar, r.count == 4, f.bar.count == 4 else { return false }
            return f.number("alpha") < 0.95 || abs(f.bar[0] - r[0]) > 2 || abs(f.bar[1] - r[1]) > 2 || abs(f.bar[2] - r[2]) > 2
        }
        XCTAssertFalse(partWay.isEmpty, "held halfway: the bar part way in:\n\(returnFrames(file).map(\.line).joined(separator: "\n"))")
        XCTAssertFalse(returnFrames(file).last.map { $0.phase == "cancelled" && $0.barShown(height: height) } ?? true,
                       "let go short: the bar hidden again: \(returnFrames(file).last?.line ?? "")")

        var through = TouchPath(down: screen(CGPoint(x: 1, y: y)), hold: 0.05)
        through.move(to: screen(CGPoint(x: window.width * 0.9, y: y)), speed: 600)
        let touch2 = try through.start(in: app)
        frames("return-edge-through", while: touch2, after: 0.8)
        try touch2.wait()
        XCTAssertTrue(waitFor(5) { self.app.onHome && self.app.homeTabButton("All").isHittable }, "carried through: Home with its bar")
        sleep(1)
        let log = returnFrames(file)
        XCTAssertTrue(log.last { $0.phase == "done" }?.barShown(height: height) == true, "the bar there once back: \(log.last?.line ?? "")")
        assertListHeld(log, "the edge swipe")
    }

    /// How far Home's top (the navigation bar: the title, the search field, "+" and Settings) is drawn in a frame: its
    /// opacity, 0 while it is hidden or off the screen.
    func topShown(_ f: ReturnFrame) -> Double {
        let top = (f.words["top"] ?? "").split(separator: ",").compactMap { Double($0) }
        guard top.count == 4, top[2] > 0, top[0] < Double(window.width), top[0] + top[2] > 0 else { return 0 }
        return f.number("topAlpha")
    }

    /// How far the tab bar is drawn in a frame: its opacity, 0 while it is hidden or off the screen.
    func barShown(_ f: ReturnFrame) -> Double { f.barShown(height: Double(window.height)) ? f.number("alpha") : 0 }

    /// Home's top comes in with the tab bar, from the same progress: the edge swipe held at a tenth, half and nine
    /// tenths of the way draws the top as far in as the bar, and let go short both go again with the pane coming
    /// back, the top not drawn over the pane screen once it is back; the back circle brings both in step with the pop.
    func test19HomeTopComesInWithTheTabBar() throws {
        // Each held point and each frame is checked on its own: the report names every one that is off.
        continueAfterFailure = true
        let file = returnLogFile("top")
        app.launchEnvironment["YAHUI_UITEST_RETURN_LOG"] = file.path
        launch()
        openMeadow()
        sleep(2)
        let width = Double(window.width)
        let y = window.height * 0.55
        var path = TouchPath(down: screen(CGPoint(x: 1, y: y)), hold: 0.05)
        for f in [0.1, 0.5, 0.9] as [CGFloat] {
            path.move(to: screen(CGPoint(x: window.width * f, y: y)), speed: 250, rest: 1.2)
        }
        path.move(to: screen(CGPoint(x: window.width * 0.04, y: y)), speed: 500, rest: 0.3)
        try path.start(in: app).wait()
        XCTAssertTrue(waitFor(3) { self.el("pane.tabCapsule").isHittable }, "let go short: still the pane screen")
        sleep(1)
        let swipe = returnFrames(file)
        let all = swipe.map(\.line).joined(separator: "\n")
        for f in [0.1, 0.5, 0.9] {
            guard let held = swipe.last(where: { $0.phase == "back" && abs($0.pane - width * f) < width * 0.05 }) else {
                XCTFail("no frame held at \(f): \(all)")
                continue
            }
            XCTAssertEqual(topShown(held), barShown(held), accuracy: 0.12, "held at \(f): the top as far in as the tab bar: \(held.line)")
        }
        XCTAssertTrue(swipe.contains { $0.phase == "back" && topShown($0) > 0.2 && topShown($0) < 0.8 }, "the top part way in: \(all)")
        let back = swipe.filter { $0.phase == "cancelled" }
        XCTAssertFalse(back.isEmpty, "the swipe cancelled: \(all)")
        for f in back { XCTAssertLessThan(topShown(f), 0.05, "let go short: the top not drawn over the pane screen: \(f.line)") }

        let circle = wait(el("pane.back"), 5, "the back circle").frame
        try TouchPath(down: screen(CGPoint(x: circle.midX, y: circle.midY)), hold: 0.05).start(in: app).wait()
        XCTAssertTrue(waitFor(5) { self.app.onHome }, "Home")
        sleep(1)
        let pop = returnFrames(file).dropFirst(swipe.count).filter { $0.phase == "back" && $0.pane > width * 0.15 && $0.pane < width * 0.85 }
        XCTAssertFalse(pop.isEmpty, "frames while the pane slides away")
        for f in pop { XCTAssertEqual(topShown(f), barShown(f), accuracy: 0.12, "the back circle: the top in step with the tab bar: \(f.line)") }
        XCTAssertTrue(pop.contains { topShown($0) < 0.9 }, "the back circle: the top part way in while the pane slides away")
        XCTAssertGreaterThan(returnFrames(file).last.map(topShown) ?? 0, 0.95, "back on Home: its top drawn")
    }

    /// A start on a pane screen (the stack kept from the last run, Home never shown in this one): the edge swipe goes
    /// back to Home, as from a pane screen opened from Home.
    func test18StartOnAPaneScreenSwipesBack() {
        launch()
        openMeadow()
        sleep(2)
        app.terminate()
        app.launchArguments = ["-appearanceTheme", "light"]
        app.launch()
        wait(el("pane.tabCapsule"), 15, "the pane screen at the start")
        shot("panescreen-18-started-on-the-pane")
        XCTAssertFalse(el("home.row.Compaction").isHittable, "started on the pane screen")
        let y = window.height * 0.55
        point(1, y).press(forDuration: 0.05, thenDragTo: point(window.width * 0.9, y), withVelocity: .fast, thenHoldForDuration: 0.15)
        XCTAssertTrue(waitFor(5) { self.app.onHome && self.el("home.row.Compaction").isHittable }, "swiped back to Needs you")
        shot("panescreen-18-swiped-back")
    }
}
