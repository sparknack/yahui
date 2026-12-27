import UIKit
import XCTest

// Where a plate carried by its header may be dropped on the iPad, on the debug build's made-up fleet
// (YAHUI_UITEST_DEMO, DemoClient: no hub; its runtime lists the composed drop entries, as Herdr does),
// workspace meadow: notes holds a shell plate and a chat plate side by side, deploy one shell plate; the
// sidebar hidden. Held over a zone that is offered, the plate under the finger says what letting go does
// (Swap, Move here); over a plate that offers nothing (YAHUI_UITEST_DEMO_NO_PANE_MOVE: no `pane.move`), nothing
// is drawn. Settings › Dragging Panes' switches are on by default. Carried onto deploy's capsule until deploy
// springs open, then onto its plate near the left edge, the chat plate lands left of it; with Other tab: left
// and above off, it lands below (left is not offered, below is the nearer offered side). In its own tab a plate
// docks below another near that plate's foot; with both Same tab switches off it swaps whole. A tab sprung open
// on the way is left again when the drag takes nothing. A move the runtime composes that stops part-way
// (YAHUI_UITEST_DEMO_PART_MOVE) says where the pane is.

final class PadDropTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    /// Touches started by the test: a failed test still waits for its finger to lift, so the next test's taps
    /// are not refused (one gesture at a time).
    var touches: [TouchPath.Running] = []

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    override func tearDownWithError() throws {
        for t in touches { try? t.wait() }
    }

    /// `path` started (see `touches`).
    func start(_ path: TouchPath) throws -> TouchPath.Running {
        let r = try path.start(in: app)
        touches.append(r)
        return r
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    func text(_ label: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", label)).firstMatch
    }
    /// Any text whose label contains `words` (a notice's message).
    func saying(_ words: String) -> XCUIElement {
        app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", words)).firstMatch
    }
    var win: CGRect { app.windows.firstMatch.frame }
    func at(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }
    /// A point of the window as the screen's touches take it.
    func screen(_ p: CGPoint) -> CGPoint { at(p.x, p.y).screenPoint }
    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }
    /// The frame of `e` for a failure's message, or "not on screen" (reading `frame` then fails the test itself).
    func frame(_ e: XCUIElement) -> String {
        MainActor.assumeIsolated { (try? e.snapshot().frame).map { "\($0)" } ?? "not on screen" }
    }
    /// The glass over the plate under the finger, which says what letting go does.
    var glass: XCUIElement { el("drop.glass") }
    /// Where the carried plate was, while its tab is shown.
    var well: XCUIElement { el("drop.well") }

    /// With `YAHUI_SHOTS`: the screen as the user sees it (or `image`, a picture of it), its pixels upright, as `name`-<theme>.png.
    func shot(_ name: String, _ image: UIImage? = nil) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        let theme = env["YAHUI_THEME"] ?? "light"
        try? (image ?? upright()).pngData()?.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name)-\(theme).png"))
    }

    /// The screen's picture as the user sees it (or `taken`, a picture of the screen), upright: its points are the window's
    /// (the window fills the screen).
    func upright(_ taken: UIImage? = nil) -> UIImage {
        let image = taken ?? XCUIScreen.main.screenshot().image
        let format = UIGraphicsImageRendererFormat()
        format.scale = image.scale
        let (w, h) = (image.size.width, image.size.height)
        let turn = (w > h) != XCUIDevice.shared.orientation.isLandscape
        return UIGraphicsImageRenderer(size: turn ? CGSize(width: h, height: w) : image.size, format: format).image { c in
            let g = c.cgContext
            if turn, XCUIDevice.shared.orientation == .landscapeRight { g.translateBy(x: h, y: 0); g.rotate(by: .pi / 2) }
            else if turn { g.translateBy(x: 0, y: w); g.rotate(by: -.pi / 2) }
            image.draw(at: .zero)
        }
    }

    /// The demo (with `demo` added to its environment), Settings › Dragging Panes opened when `on` or `off` name
    /// any of its switches: each named one is on by default, and those in `off` are switched off there; then
    /// meadow's notes shown with the sidebar hidden: its chat plate (the second pane, on the right) and the grid's
    /// frame.
    func notes(on: [String] = [], off: [String] = [], demo: [String: String] = [:]) -> (web: XCUIElement, grid: CGRect) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", env["YAHUI_THEME"] ?? "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        for (k, v) in demo { app.launchEnvironment[k] = v }
        app.launch()
        let allChip = el("sidebar.tab.all")
        if !allChip.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        XCTAssertTrue(allChip.waitForExistence(timeout: 10), "the sidebar")
        let switches = on + off
        if !switches.isEmpty {
            el("sidebar.settings").tap()
            let page = el("settings.paneDrops")
            XCTAssertTrue(page.waitForExistence(timeout: 5), "Dragging Panes among the iPad's Settings pages")
            page.tap()
            XCTAssertTrue(el("settings.paneDrop.\(switches[0])").waitForExistence(timeout: 5), "the page's switches")
            shot("settings-dragging-panes")
            for s in switches {
                let row = el("settings.paneDrop.\(s)")
                XCTAssertTrue(row.waitForExistence(timeout: 5), "the \(s) switch")
                XCTAssertEqual(row.value as? String, "1", "\(s) is on by default")
                guard off.contains(s) else { continue }
                if row.switches.firstMatch.exists { row.switches.firstMatch.tap() }
                else { row.coordinate(withNormalizedOffset: CGVector(dx: 0.95, dy: 0.5)).tap() }
                XCTAssertTrue(waitFor(3) { row.value as? String == "0" }, "\(s) switched off")
            }
            el("settings.done").tap()
            XCTAssertTrue(waitFor(5) { !self.el("settings.machines").exists }, "Settings closed")
        }
        allChip.tap()
        XCTAssertTrue(el("home.row.meadow").waitForExistence(timeout: 20), "the demo workspace in the sidebar")
        el("home.row.meadow").tap()
        XCTAssertTrue(text("notes").waitForExistence(timeout: 15), "meadow's tabs")
        text("notes").tap()
        let toggle = app.buttons.matching(NSPredicate(format: "label == 'Hide Sidebar' OR label == 'Show Sidebar'")).firstMatch
        if toggle.waitForExistence(timeout: 5), toggle.label == "Hide Sidebar" { toggle.tap() }
        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 20), "notes' chat plate")
        sleep(2)
        let grid = CGRect(x: win.minX, y: web.frame.minY, width: win.width, height: web.frame.height)
        XCTAssertGreaterThan(web.frame.midX, grid.midX, "the chat plate is the tab's second pane: \(web.frame)")
        return (web, grid)
    }

    /// A point on the header of the plate on the `left` or right half of `grid`.
    func header(left: Bool, _ grid: CGRect) -> CGPoint { CGPoint(x: (left ? grid.minX : grid.midX) + 90, y: grid.minY - 22) }
    /// The point at `x`, `y` (shares of the grid) of a plate filling `grid` (deploy's).
    func point(_ grid: CGRect, _ x: CGFloat, _ y: CGFloat) -> CGPoint {
        CGPoint(x: grid.minX + grid.width * x, y: grid.minY + grid.height * y)
    }
    /// The middle of deploy's capsule.
    func deployCapsule() -> CGPoint {
        let deploy = text("deploy")
        XCTAssertTrue(deploy.exists, "the deploy tab")
        return CGPoint(x: deploy.frame.midX, y: deploy.frame.midY)
    }

    /// The chat plate carried from its header onto deploy's capsule, resting there until deploy springs open, then
    /// on to `then` (window points), resting there, and let go. Held there, the glass says `label` and covers
    /// where the pane lands (`placed`, the glass's frame); the screen kept as `shot`. The carry starts only once
    /// the plate's menu gives way to the drag, which can take most of a second, so the rest on the capsule is
    /// well over the spring delay.
    func carryOverDeploy(_ grid: CGRect, then: CGPoint, label: String? = nil, placed: (CGRect) -> Bool = { _ in true },
                         shot name: String? = nil) throws {
        var path = TouchPath(down: screen(header(left: false, grid)), hold: 1.2)
        path.move(to: screen(deployCapsule()), rest: 2.5)
        path.move(to: screen(then), rest: label == nil ? 1.0 : 4.0)
        let running = try start(path)
        if let label {
            let (held, seen) = glassHolds(label, where: placed)
            XCTAssertTrue(held, "held over deploy's plate: \(label) (the glass said \(seen))")
            if let name { shot(name) }
            XCTAssertFalse(running.done, "the finger is still down")
        }
        try running.wait()
        sleep(1)
    }

    /// While the finger is still down (`running`): notes' empty place for the carried plate went away (it is drawn
    /// only in the carried pane's tab, for as long as the carry lasts) and its chat plate is not on screen, so
    /// deploy is shown. The place is seen first, so the drag is under way.
    func deploySprangOpen(_ web: XCUIElement, _ running: TouchPath.Running) {
        XCTAssertTrue(waitFor(5) { self.well.exists }, "the plate is carried: notes shows its empty place")
        XCTAssertTrue(waitFor(12) { !self.well.exists && !(web.exists && web.isHittable) }, "deploy sprang open under the finger")
        XCTAssertFalse(running.done, "the finger is still down")
    }

    /// The glass under the finger says `label` and covers where the pane lands (`placed`, its frame) without a
    /// change for `seconds` (the finger at rest: on its way it crosses other zones, some with the same label),
    /// within `timeout`; and what it showed meanwhile (`label`, `label` elsewhere, "another label", "none").
    func glassHolds(_ label: String, where placed: (CGRect) -> Bool, for seconds: TimeInterval = 1.5,
                    timeout: TimeInterval = 14) -> (Bool, [String]) {
        let saying = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'drop.glass' AND label == %@", label)).firstMatch
        var seen: [String] = []
        var since: Date?
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            // A snapshot rather than `frame`: the glass can go between two reads, and `frame` then fails the test.
            let frame = MainActor.assumeIsolated { try? saying.snapshot().frame }
            let now = frame.map { placed($0) ? label : "\(label) elsewhere" } ?? (glass.exists ? "another label" : "none")
            if seen.last != now { seen.append(now) }
            if now != label { since = nil } else if let s = since, Date().timeIntervalSince(s) >= seconds { return (true, seen) }
            else if since == nil { since = Date() }
            RunLoop.current.run(until: Date().addingTimeInterval(0.15))
        }
        return (false, seen)
    }

    /// No carry left behind: no drop glass, no hole.
    func nothingCarried(_ why: String) {
        XCTAssertTrue(waitFor(5) { !self.glass.exists && !self.well.exists }, "nothing carried after \(why)")
    }

    // MARK: - What the plate under the finger says

    /// Held over a zone that is offered, the plate under the finger says what letting go does: over the shell
    /// plate of its own tab Swap; over deploy's plate (sprung open) near its foot Move here. Let go there, the
    /// chat plate lands below deploy's shell plate.
    func testAnOfferedZoneSaysWhatLettingGoDoes() throws {
        let (web, grid) = notes()
        var path = TouchPath(down: screen(header(left: false, grid)), hold: 1.2)
        path.move(to: screen(point(grid, 0.25, 0.5)), rest: 3.0)
        path.move(to: screen(deployCapsule()), rest: 1.5)
        path.move(to: screen(point(grid, 0.5, 0.92)), rest: 3.0)
        let running = try start(path)
        XCTAssertTrue(waitFor(6) { self.glass.exists && self.glass.label == "Swap" }, "over the shell plate: Swap")
        XCTAssertFalse(running.done, "the finger is still down")
        XCTAssertTrue(waitFor(10) { self.glass.exists && self.glass.label == "Move here" }, "over deploy's plate: Move here")
        XCTAssertFalse(running.done, "the finger is still down")
        try running.wait()
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.minY > grid.midY - 20 && web.frame.width > grid.width * 0.8 },
                      "the chat plate below deploy's shell plate: \(frame(web)) in \(grid)")
        nothingCarried("the drop")
    }

    /// A runtime without `pane.move`: its own tab still offers the swap (Swap over the shell plate), but a plate
    /// of another tab offers nothing, and held there nothing is drawn: no glass, no label. Let go there, nothing
    /// is taken and the window is back on notes.
    func testAZoneNotOfferedDrawsNothing() throws {
        let (web, grid) = notes(demo: ["YAHUI_UITEST_DEMO_NO_PANE_MOVE": "1"])
        let before = web.frame
        var path = TouchPath(down: screen(header(left: false, grid)), hold: 1.2)
        path.move(to: screen(point(grid, 0.25, 0.5)), rest: 3.0)
        path.move(to: screen(deployCapsule()), rest: 1.5)
        path.move(to: screen(point(grid, 0.5, 0.5)))
        let over = path.duration
        path.rest(5.0)
        let running = try start(path)
        XCTAssertTrue(waitFor(6) { self.glass.exists && self.glass.label == "Swap" }, "over the shell plate: Swap")
        deploySprangOpen(web, running)
        // Over deploy's plate for three seconds from half a second after the finger is there (it lifts after five).
        let from = running.started.addingTimeInterval(over + 0.5), until = running.started.addingTimeInterval(over + 3.5)
        while Date() < from { RunLoop.current.run(until: Date().addingTimeInterval(0.1)) }
        var drawn: [String] = []
        while Date() < until {
            if glass.exists { drawn.append("glass \(glass.label)") }
            for word in ["Move here", "Swap"] where text(word).exists { drawn.append(word) }
            RunLoop.current.run(until: Date().addingTimeInterval(0.2))
        }
        XCTAssertFalse(running.done, "the finger was still down")
        XCTAssertEqual(drawn, [], "nothing drawn over a plate that offers nothing")
        try running.wait()
        XCTAssertTrue(waitFor(8) { web.exists && abs(web.frame.midX - before.midX) < 2 && abs(web.frame.width - before.width) < 2 },
                      "nothing taken: back on notes, both plates as before: \(frame(web)) vs \(before)")
        nothingCarried("the release")
    }

    // MARK: - Another tab

    /// With Other tab: left and above switched off, another tab's plate offers right and below only: let go near
    /// its left edge, the pane lands below it (the nearer of the two), the whole width; the window stays on that tab.
    func testAnotherTabsPlateTakesRightOrBelowOnceLeftIsSwitchedOff() throws {
        let (web, grid) = notes(off: ["otherTabLeftUp"])
        try carryOverDeploy(grid, then: point(grid, 0.08, 0.5), label: "Move here",
                            placed: { $0.midY > grid.midY && $0.width > grid.width * 0.8 }, shot: "held-other-tab-default")
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.minY > grid.midY - 20 && web.frame.width > grid.width * 0.8 },
                      "the chat plate below deploy's shell plate, the whole width: \(frame(web)) in \(grid)")
        nothingCarried("the drop")
    }

    /// With Other tab: left and above on (by default), the same drop lands left of the plate, the whole height.
    func testAnotherTabsPlateTakesLeftByDefault() throws {
        let (web, grid) = notes(on: ["otherTabLeftUp"])
        try carryOverDeploy(grid, then: point(grid, 0.08, 0.5), label: "Move here",
                            placed: { $0.midX < grid.midX && $0.height > grid.height * 0.8 }, shot: "held-other-tab-left-on")
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.midX < grid.midX && web.frame.height > grid.height * 0.8 },
                      "the chat plate left of deploy's shell plate: \(frame(web)) in \(grid)")
        nothingCarried("the drop")
    }

    /// The runtime stops that composed move part-way, the pane right of the target: a notice says where it is.
    func testAMoveStoppedPartWaySaysWhereThePaneIs() throws {
        let (web, grid) = notes(on: ["otherTabLeftUp"], demo: ["YAHUI_UITEST_DEMO_PART_MOVE": "right"])
        try carryOverDeploy(grid, then: point(grid, 0.08, 0.5))
        XCTAssertTrue(saying("it is right of the pane it was dropped on").waitForExistence(timeout: 8),
                      "the notice says where the pane is")
        shot("part-way-notice")
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.midX > grid.midX && web.frame.height > grid.height * 0.8 },
                      "the chat plate right of deploy's shell plate: \(frame(web)) in \(grid)")
        nothingCarried("the drop")
    }

    /// A tab sprung open on the way, then let go over nothing (the sidebar button): the drag took nothing, so
    /// the window is back on notes with both plates as before.
    func testLetGoOverNothingAfterASpringOpenGoesBack() throws {
        let (web, grid) = notes()
        let before = web.frame
        // Slowly to deploy (notes and its empty place stay a while), resting there; then along the tab row,
        // quickly over the capsules on the way (none springs open).
        var path = TouchPath(down: screen(header(left: false, grid)), hold: 1.2)
        path.move(to: screen(deployCapsule()), speed: 120, rest: 3.0)
        path.move(to: screen(CGPoint(x: win.minX + 30, y: grid.minY - 70)), speed: 900, rest: 2.5)
        let running = try start(path)
        deploySprangOpen(web, running)
        try running.wait()
        sleep(1)
        XCTAssertEqual(app.state, .runningForeground)
        XCTAssertTrue(waitFor(8) { web.exists && abs(web.frame.midX - before.midX) < 2 && abs(web.frame.width - before.width) < 2 },
                      "back on notes, both plates as before: \(frame(web)) vs \(before)")
        nothingCarried("the release over nothing")
    }

    // MARK: - Its own tab

    /// With both Same tab switches off, a plate of its own tab offers only the swap: let go near its foot, the two
    /// swap places.
    func testInItsOwnTabAPlateSwapsWholeOnceItsDropsAreSwitchedOff() throws {
        let (web, grid) = notes(off: ["sameTabRightDown", "sameTabLeftUp"])
        let from = header(left: false, grid), to = point(grid, 0.25, 0.92)
        at(from.x, from.y).press(forDuration: 1.2, thenDragTo: at(to.x, to.y), withVelocity: XCUIGestureVelocity(400), thenHoldForDuration: 1.0)
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.midX < grid.midX && web.frame.height > grid.height * 0.8 },
                      "swapped: the chat plate where the shell was, the whole height: \(frame(web)) in \(grid)")
        nothingCarried("the swap")
    }

    /// With Same tab: right and below on (by default), let go near the foot of the shell plate: the chat plate
    /// docks below it, the whole width.
    func testDocksBelowAPlateOfItsOwnTabByDefault() throws {
        let (web, grid) = notes(on: ["sameTabRightDown"])
        var path = TouchPath(down: screen(header(left: false, grid)), hold: 1.2)
        path.move(to: screen(point(grid, 0.25, 0.92)), rest: 4.0)
        let running = try start(path)
        let (held, seen) = glassHolds("Move here", where: { $0.midY > grid.midY && $0.width > grid.width * 0.8 })
        XCTAssertTrue(held, "held near the shell plate's foot: Move here over the lower part (the glass showed \(seen))")
        shot("held-own-tab-below-on")
        XCTAssertFalse(running.done, "the finger is still down")
        try running.wait()
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.minY > grid.midY - 20 && web.frame.width > grid.width * 0.8 },
                      "the chat plate below the shell plate, the whole width: \(frame(web)) in \(grid)")
        nothingCarried("the drop")
    }
}

/// One touch through several points, with taps of a second finger on the way: XCUITest's own drags go to a single
/// point, and a plate carried to another tab's plate rests on the tab's capsule first. Made of XCTest's event paths (what its own drags are made of),
/// reached by name; without them the test fails with what is missing. Started, it runs while the test looks at
/// the screen (`start`); `perform` waits for its end.
struct TouchPath {
    typealias Missing = TouchPathMissing
    typealias Running = TouchPathRunning

    /// Screen points and their times, in seconds from the touch down.
    private var moves: [(point: CGPoint, at: TimeInterval)]
    /// Taps of a second finger while this one is down: screen points and times, in seconds from the touch down.
    private var taps: [(point: CGPoint, at: TimeInterval)] = []
    /// When the finger lifts, in seconds from the touch down (so far: where the path ends now).
    private(set) var duration: TimeInterval

    /// Down at `point`, held `hold` seconds (the long press that lifts a plate).
    init(down point: CGPoint, hold: TimeInterval) {
        moves = [(point, 0), (point, hold)]
        duration = hold
    }

    /// On to `point` at `speed` points a second in short straight steps, then resting `rest` seconds.
    mutating func move(to point: CGPoint, speed: CGFloat = 400, rest seconds: TimeInterval = 0) {
        let from = moves[moves.count - 1].point
        let time = max(0.05, Double(hypot(point.x - from.x, point.y - from.y) / speed))
        let steps = max(1, Int(time / 0.02))
        for i in 1...steps {
            let f = CGFloat(i) / CGFloat(steps)
            moves.append((CGPoint(x: from.x + (point.x - from.x) * f, y: from.y + (point.y - from.y) * f), duration + time * Double(f)))
        }
        duration += time
        rest(seconds)
    }

    /// Resting where it is `seconds`.
    mutating func rest(_ seconds: TimeInterval) {
        guard seconds > 0 else { return }
        duration += seconds
        moves.append((moves[moves.count - 1].point, duration))
    }

    /// A second finger taps `point` where the path is now (it goes on from there).
    mutating func tap(_ point: CGPoint) {
        taps.append((point, duration))
    }

    private typealias Alloc = @convention(c) (AnyObject, Selector) -> AnyObject?
    private typealias InitPath = @convention(c) (AnyObject, Selector, CGPoint, Double) -> AnyObject?
    private typealias MovePath = @convention(c) (AnyObject, Selector, CGPoint, Double) -> Void
    private typealias LiftPath = @convention(c) (AnyObject, Selector, Double) -> Void
    private typealias InitRecord = @convention(c) (AnyObject, Selector, NSString, Int) -> AnyObject?
    private typealias AddPath = @convention(c) (AnyObject, Selector, AnyObject) -> Void
    private typealias Getter = @convention(c) (AnyObject, Selector) -> AnyObject?
    private typealias Completion = @convention(block) (Bool, NSError?) -> Void
    // The completion outlives the call: XCTest keeps it until the touch is over.
    private typealias Synthesize = @convention(c) (AnyObject, Selector, AnyObject, @escaping Completion) -> Void
    private typealias SynthesizeNow = @convention(c) (AnyObject, Selector, AutoreleasingUnsafeMutablePointer<NSError?>?) -> Bool

    /// `name`'s implementation for `object` (for a class: its class method). Objects made here are never
    /// released by hand.
    private static func method<F>(_ object: AnyObject, _ name: String, as _: F.Type) throws -> (F, Selector) {
        let sel = NSSelectorFromString(name)
        guard let cls = object_getClass(object), let m = class_getInstanceMethod(cls, sel) else { throw Missing(what: name) }
        return (unsafeBitCast(method_getImplementation(m), to: F.self), sel)
    }

    private static func allocate(_ className: String) throws -> AnyObject {
        guard let cls = NSClassFromString(className) else { throw Missing(what: className) }
        let (alloc, sel) = try method(cls as AnyObject, "alloc", as: Alloc.self)
        guard let o = alloc(cls as AnyObject, sel) else { throw Missing(what: className) }
        return o
    }

    /// The app's interface orientation, which the record's points are in.
    private static func orientation(_ app: XCUIApplication) -> Int {
        if app.responds(to: NSSelectorFromString("interfaceOrientation")),
           let n = app.value(forKey: "interfaceOrientation") as? NSNumber, n.intValue != 0 { return n.intValue }
        switch XCUIDevice.shared.orientation {
        case .landscapeLeft: return UIInterfaceOrientation.landscapeRight.rawValue
        case .landscapeRight: return UIInterfaceOrientation.landscapeLeft.rawValue
        case .portraitUpsideDown: return UIInterfaceOrientation.portraitUpsideDown.rawValue
        default: return UIInterfaceOrientation.portrait.rawValue
        }
    }

    /// Starts the touch, lifted at its end, and returns at once.
    func start(in app: XCUIApplication) throws -> Running {
        let blank = try Self.allocate("XCPointerEventPath")
        let (initPath, s1) = try Self.method(blank, "initForTouchAtPoint:offset:", as: InitPath.self)
        guard let path = initPath(blank, s1, moves[0].point, 0) else { throw Missing(what: "touch path") }
        let (move, s2) = try Self.method(path, "moveToPoint:atOffset:", as: MovePath.self)
        for m in moves.dropFirst() { move(path, s2, m.point, m.at) }
        let (lift, s3) = try Self.method(path, "liftUpAtOffset:", as: LiftPath.self)
        lift(path, s3, duration)
        let blankRecord = try Self.allocate("XCSynthesizedEventRecord")
        let (initRecord, s4) = try Self.method(blankRecord, "initWithName:interfaceOrientation:", as: InitRecord.self)
        guard let record = initRecord(blankRecord, s4, "touch path" as NSString, Self.orientation(app)) else {
            throw Missing(what: "event record")
        }
        let (add, s5) = try Self.method(record, "addPointerEventPath:", as: AddPath.self)
        add(record, s5, path)
        for t in taps {
            let blankTap = try Self.allocate("XCPointerEventPath")
            guard let tap = initPath(blankTap, s1, t.point, t.at) else { throw Missing(what: "touch path") }
            lift(tap, s3, t.at + 0.1)
            add(record, s5, tap)
        }
        let finish = TouchPathFinish()
        let started = Date()
        let device = XCUIDevice.shared
        if case let (getter, s6)? = try? Self.method(device, "eventSynthesizer", as: Getter.self), let synthesizer = getter(device, s6),
           case let (synthesize, s7)? = try? Self.method(synthesizer, "synthesizeEvent:completion:", as: Synthesize.self) {
            // Sendable: called on XCTest's own queue, never isolated to the main actor.
            let completion: @Sendable (Bool, NSError?) -> Void = { _, error in finish.set(error) }
            synthesize(synthesizer, s7, record, completion)
        } else {
            // This XCTest synthesizes only while the caller waits: the touch is over when it returns.
            let (synthesize, s) = try Self.method(record, "synthesizeWithError:", as: SynthesizeNow.self)
            var error: NSError?
            guard synthesize(record, s, &error) else { throw error ?? Missing(what: "synthesized touch") }
            finish.set(nil)
        }
        return Running(started: started, finish: finish, until: started.addingTimeInterval(duration + 30))
    }

    /// The touch, lifted at its end; returns once it is done.
    func perform(in app: XCUIApplication) throws { try start(in: app).wait() }
}

// The end of the touch is reported on XCTest's own queue.

struct TouchPathMissing: Error, CustomStringConvertible {
    let what: String
    var description: String { "XCTest has no \(what)" }
}

final class TouchPathFinish: @unchecked Sendable {
    private let lock = NSLock()
    private var finished = false
    private var failure: NSError?
    func set(_ error: NSError?) { lock.withLock { finished = true; failure = error } }
    var done: Bool { lock.withLock { finished } }
    var error: NSError? { lock.withLock { failure } }
}

/// A touch under way.
struct TouchPathRunning {
    /// When the finger went down.
    let started: Date
    let finish: TouchPathFinish
    let until: Date

    /// The finger lifted.
    var done: Bool { finish.done }

    /// Returns once the finger lifted.
    func wait() throws {
        while !finish.done, Date() < until { RunLoop.current.run(until: Date().addingTimeInterval(0.05)) }
        guard finish.done else { throw TouchPathMissing(what: "end of the synthesized touch") }
        if let e = finish.error { throw e }
    }
}
