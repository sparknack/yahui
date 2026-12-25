import ObjectiveC
import UIKit
import XCTest

/// The ZeroKit chat on the iPhone: chosen in Settings › Appearance › Renderer, then the demo conversation (made
/// long by `YAHUI_UITEST_DEMO_LONG`) scrolled by the finger: slow drags, flings, and a fling caught by a touch.
final class ZeroKitTouchChatTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        continueAfterFailure = false
        app = XCUIApplication()
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 15, _ what: String) -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(what)")
        return e
    }

    func shot(_ name: String) {
        let s = XCUIScreen.main.screenshot()
        let a = XCTAttachment(screenshot: s)
        a.name = name
        a.lifetime = .keepAlways
        add(a)
        if let dir = env["YAHUI_SHOTS"] {
            try? s.pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
        }
    }

    /// The chat's scroll state as the DEBUG build exposes it (`key=value`).
    func state(_ chat: String = "pane.chat.zerokit") -> [String: String] {
        let value = wait(el(chat + ".state"), 5, "the chat's state").value as? String ?? ""
        print("chat state: \(value)")
        var d: [String: String] = [:]
        for part in value.split(separator: " ") {
            let kv = part.split(separator: "=", maxSplits: 1)
            if kv.count == 2 { d[String(kv[0])] = String(kv[1]) }
        }
        return d
    }

    func num(_ s: [String: String], _ key: String) -> Double { Double(s[key] ?? "") ?? .nan }

    func waitFor(_ timeout: TimeInterval, _ ok: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(timeout)
        repeat {
            if ok() { return true }
            Thread.sleep(forTimeInterval: 0.1)
        } while Date() < end
        return false
    }

    /// The readings for `seconds`.
    func watch(_ seconds: TimeInterval) -> [[String: String]] {
        var all: [[String: String]] = []
        let end = Date().addingTimeInterval(seconds)
        repeat { all.append(state()) } while Date() < end
        return all
    }

    func atEnd(_ s: [String: String]) -> Bool { s["follow"] == "1" && abs(num(s, "y") - num(s, "max")) < 1 }

    /// The long demo (with `extra` in the environment and `arguments` among the launch arguments), ZeroKit chosen in
    /// Settings › Appearance › Renderer, and kingfish's chat open.
    @discardableResult
    func openChat(_ extra: [String: String] = [:], theme: String = "light", arguments: [String] = []) -> XCUIElement {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", theme] + arguments
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_LONG"] = "1"
        for (k, v) in extra { app.launchEnvironment[k] = v }
        if let by = env["YAHUI_SHIFT_BY"] { app.launchEnvironment["YAHUI_UITEST_SHIFT_BY"] = by }
        app.launch()
        app.showHomeTab("Settings")
        wait(el("settings.appearance"), 10, "Settings › Appearance").tap()
        wait(app.buttons["ZeroKit"], 5, "the ZeroKit segment").tap()
        wait(el("settings.showFrameRate"), 5, "Show frame rate")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.showHomeTab("Machines")
        wait(el("home.row.kingfish"), 15, "kingfish on build-box").tap()
        let chat = wait(el("pane.chat.zerokit"), 15, "the ZeroKit chat")
        wait(el("composer.box"), 15, "the message box")
        XCTAssertFalse(app.webViews.firstMatch.exists, "no chat page")
        return chat
    }

    /// The chat as drawn, without the strip at its right edge where the scrollbar fades on its own.
    func content(_ chat: XCUIElement) -> Data {
        let image = XCUIScreen.main.screenshot().image
        let f = chat.frame, s = image.scale
        let rect = CGRect(x: f.minX * s, y: f.minY * s, width: max(1, f.width - 24) * s, height: f.height * s)
        guard let cg = image.cgImage?.cropping(to: rect) else { return Data() }
        return UIImage(cgImage: cg).pngData() ?? Data()
    }

    /// The chat once it stops moving (two captures a quarter second apart are the same).
    @discardableResult
    func atRest(_ chat: XCUIElement, _ timeout: TimeInterval = 8) -> Data {
        var last = content(chat)
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            Thread.sleep(forTimeInterval: 0.25)
            let now = content(chat)
            if now == last { return now }
            last = now
        }
        XCTFail("the chat did not come to rest within \(timeout) s")
        return last
    }


    /// A fast fling toward the end, then `touch`: it comes down while the scroll view moves and stops it there, far
    /// short of where the fling was going; it taps nothing (the system does not pass that touch on); the content stays
    /// where it stopped.
    func catchFling(_ chat: XCUIElement, _ what: String, _ touch: @escaping () -> Void) {
        withoutIdleWait { catchFlingNow(chat, what, touch) }
        atRest(chat)
    }

    func catchFlingNow(_ chat: XCUIElement, _ what: String, _ touch: () -> Void) {
        chat.swipeUp(velocity: .fast)
        let flung = state()
        XCTAssertEqual(flung["moving"], "1", "the fling moves (\(what))")
        touch()
        let caught = state()
        XCTAssertEqual(caught["taps"], flung["taps"], "the lift of \(what) tapped nothing")
        var stopped: [String: String] = [:]
        XCTAssertTrue(waitFor(1) { stopped = self.state(); return stopped["moving"] == "0" }, "at rest after \(what)")
        XCTAssertLessThan(num(stopped, "y") - num(flung, "y"), 300, "stopped short of where the fling was going (\(what))")
        Thread.sleep(forTimeInterval: 0.6)
        XCTAssertEqual(num(state(), "y"), num(stopped, "y"), accuracy: 0.01, "the fling caught by \(what) does not move on")
    }

    /// The system's scroll view: a slow drag moves the content with the finger; flings decelerate, go past either
    /// end and come back; a touch catches a fling; the Latest pill animates to the end; the scroll indicator is the
    /// system's.
    func testScrollsLikeASystemScrollView() {
        let chat = openChat()
        atRest(chat)
        let bottom = state()
        XCTAssertTrue(atEnd(bottom), "at the latest message, following it")
        XCTAssertEqual(num(bottom, "h"), num(bottom, "max") + num(bottom, "vh"), accuracy: 1, "the content is the conversation's height")
        XCTAssertEqual(bottom["indicator"], "1", "the system's scroll indicator")
        XCTAssertFalse(el("latest-pill").exists, "no Latest pill at the end")
        shot("zk-01-bottom")

        // A slow drag down: the content moves with the finger and stays; following ends; the Latest pill shows.
        let upper = chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3))
        let lower = chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75))
        upper.press(forDuration: 0.05, thenDragTo: lower, withVelocity: .slow, thenHoldForDuration: 0.3)
        atRest(chat)
        let middle = state()
        let travel = Double(chat.frame.height) * 0.45
        XCTAssertEqual(num(bottom, "y") - num(middle, "y"), travel, accuracy: travel * 0.15, "the content moved with the finger")
        XCTAssertEqual(middle["follow"], "0", "no longer following")
        XCTAssertTrue(el("latest-pill").exists, "the Latest pill")
        shot("zk-02-middle-pill")

        // The pill: the scroll view goes to the end by itself, following again.
        el("latest-pill").tap()
        XCTAssertTrue(waitFor(4) { self.atEnd(self.state()) }, "at the end after the pill: \(state())")
        atRest(chat)

        // Past the end and back (the furthest is read out: the bounce ends before a reading can be taken).
        let ended = state()
        chat.swipeUp(velocity: .fast)
        atRest(chat)
        let bounced = state()
        XCTAssertGreaterThan(num(bounced, "pastEnd"), num(ended, "pastEnd") + 1, "past the end while bouncing")
        XCTAssertTrue(atEnd(bounced), "back at the end")

        // Flings to the start: past it and back, at rest at 0 with the first row below the top bar.
        for _ in 0..<6 { chat.swipeDown(velocity: .fast) }
        atRest(chat)
        let top = state()
        XCTAssertGreaterThan(num(top, "pastStart"), 1, "past the start while bouncing")
        XCTAssertEqual(num(top, "y"), 0, accuracy: 0.5, "at the start")
        let bar = wait(el("pane.back"), 5, "the back button").frame.maxY
        XCTAssertGreaterThanOrEqual(Double(chat.frame.minY) + num(top, "insetTop"), Double(bar), "the content starts below the top bar")
        shot("zk-03-top")
        // Held past the start: the run's script takes the screenshot while the finger holds (`shoot-overscroll`).
        if let dir = env["YAHUI_CTL"] { FileManager.default.createFile(atPath: dir + "/shoot-overscroll", contents: Data()) }
        upper.press(forDuration: 0.05, thenDragTo: lower, withVelocity: .slow, thenHoldForDuration: 2.5)
        atRest(chat)
        XCTAssertEqual(num(state(), "y"), 0, accuracy: 0.5, "back at the start")

        // A fling caught by a touch: a quick tap, then a touch held still.
        let centre = chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        catchFling(chat, "a tap") { centre.tap() }
        for _ in 0..<6 { chat.swipeDown(velocity: .fast) }
        atRest(chat)
        catchFling(chat, "a held touch") { centre.press(forDuration: 0.4) }
        shot("zk-05-caught")
    }

    /// The scroll views a status bar tap may scroll (the reading's `stt`: `type@top+height`, comma-separated).
    func scrollsToTop(_ s: [String: String]) -> [String] {
        (s["stt"] ?? "none").split(separator: ",").map(String.init).filter { $0 != "none" }
    }

    /// The first region drawn whose id begins with `prefix` (the canvas's accessibility elements are its hit
    /// regions, as taps take them).
    func region(_ prefix: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH %@", prefix)).firstMatch
    }

    /// The sideways zones drawn and their offsets (`hx=id@offset,…`).
    func zones(_ s: [String: String]) -> [String: Double] {
        var d: [String: Double] = [:]
        for part in (s["hx"] ?? "").split(separator: ",") {
            guard let at = part.lastIndex(of: "@") else { continue }
            d[String(part[..<at])] = Double(part[part.index(after: at)...])
        }
        return d
    }

    /// A point of the screen.
    func point(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }

    /// On touch: a small button takes taps over 44 pt (a tap beside its drawn edge is its), a touch on it that turns
    /// into a scroll taps nothing, a wide code block scrolls sideways in its own scroll view while the conversation
    /// stays, the back swipe from the screen's edge over it still goes back, and the chat's scroll view is the only
    /// one on screen that scrolls to the top on a status bar tap.
    func testTouchTargetsSidewaysCodeAndTheStatusBar() {
        var chat = openChat()
        atRest(chat)

        // Back from the latest messages until the code block's Copy button is in the upper part of the chat: the
        // finger down while it is above that (or not drawn yet), up while it is below.
        let copy = region("copy-code:")
        var placed = false
        for _ in 0..<16 {
            let top = chat.frame.minY, h = chat.frame.height
            let y = copy.exists ? copy.frame.minY : -.greatestFiniteMagnitude
            if y > top + 40 && y < top + h * 0.45 { placed = true; break }
            let below = y >= top + h * 0.45
            point(chat.frame.midX, top + h * (below ? 0.65 : 0.3))
                .press(forDuration: 0.05, thenDragTo: point(chat.frame.midX, top + h * (below ? 0.45 : 0.65)),
                       withVelocity: .slow, thenHoldForDuration: 0.3)
            atRest(chat)
        }
        XCTAssertTrue(placed, "the code block's Copy button in the upper part of the chat")

        // The Copy button (drawn 18 pt high) takes taps over 44 × 44; a tap 4 pt inside the top of that, 9 pt above
        // the drawn button, copies.
        let f = copy.frame
        XCTAssertGreaterThanOrEqual(f.height, 43.5, "the Copy button's touch height: \(f)")
        XCTAssertGreaterThanOrEqual(f.width, 43.5, "the Copy button's touch width: \(f)")
        shot("zk-t1-copy")
        let before = state()
        point(f.midX, f.minY + 4).tap()
        shot("zk-t2-copied")
        let tapped = state()
        XCTAssertTrue((tapped["lastTap"] ?? "").hasPrefix("copy-code:"), "the tap beside the drawn button copied")
        XCTAssertEqual(int(tapped["taps"]), int(before["taps"]) + 1, "one tap acted")
        XCTAssertEqual(num(tapped, "y"), num(before, "y"), accuracy: 0.5, "a tap does not scroll")
        atRest(chat)

        // A touch on the button that turns into a scroll taps nothing: the scroll view's pan takes the touch.
        point(f.midX, f.midY).press(forDuration: 0.05, thenDragTo: point(f.midX, f.midY + 120), withVelocity: .slow, thenHoldForDuration: 0.2)
        atRest(chat)
        let scrolled = state()
        XCTAssertEqual(scrolled["taps"], tapped["taps"], "the scroll tapped nothing")
        XCTAssertLessThan(num(scrolled, "y"), num(tapped, "y") - 60, "it scrolled")
        point(f.midX, f.midY + 120).press(forDuration: 0.05, thenDragTo: point(f.midX, f.midY), withVelocity: .slow, thenHoldForDuration: 0.2)
        atRest(chat)
        let back = state()

        // Sideways in the code: the code follows the finger to its end and stays there; a fling back glides to its
        // start. The conversation does not move.
        let page = num(back, "y")
        let start = zones(back)
        let code = start.keys.first { $0.hasPrefix("code:") }
        XCTAssertNotNil(code, "the code block has a sideways scroll view: \(back["hx"] ?? "")")
        guard let code else { return }
        let y = (region("copy-code:").exists ? region("copy-code:").frame.maxY : f.maxY) + 60
        let right = point(chat.frame.width * 0.8, y), left = point(chat.frame.width * 0.25, y)
        right.press(forDuration: 0.05, thenDragTo: left, withVelocity: .slow, thenHoldForDuration: 0.3)
        atRest(chat)
        let dragged = state()
        XCTAssertGreaterThan(zones(dragged)[code] ?? 0, (start[code] ?? 0) + 20, "the code moved sideways: \(dragged["hx"] ?? "")")
        XCTAssertEqual(num(dragged, "y"), page, accuracy: 0.5, "the conversation stayed")
        shot("zk-t3-sideways")
        left.press(forDuration: 0.02, thenDragTo: right, withVelocity: .fast, thenHoldForDuration: 0)
        atRest(chat)
        let flung = state()
        XCTAssertEqual(zones(flung)[code] ?? -1, 0, accuracy: 0.5, "a fling back reaches the start: \(flung["hx"] ?? "")")
        XCTAssertEqual(num(flung, "y"), page, accuracy: 0.5, "the conversation stayed")

        // The back swipe from the left edge across the code block goes back.
        point(2, y).press(forDuration: 0.05, thenDragTo: point(chat.frame.width * 0.85, y), withVelocity: .default,
                          thenHoldForDuration: 0)
        wait(el("home.row.kingfish"), 10, "the pane list after the edge swipe").tap()
        chat = wait(el("pane.chat.zerokit"), 15, "the ZeroKit chat again")
        atRest(chat)

        // The status bar: the chat's scroll view is the only one on screen that scrolls to the top (with more than
        // one UIKit scrolls none; the message box's text view does not). A test cannot drive the tap itself: a tap
        // on the status bar element does not reach the app as a status bar tap.
        let away = state()
        XCTAssertGreaterThan(num(away, "y"), 200, "away from the start")
        let takers = scrollsToTop(away)
        XCTAssertEqual(takers.count, 1, "one scroll view takes status bar taps: \(takers)")
        XCTAssertTrue(takers.first?.hasPrefix("ZeroKitChatScrollView@\(Int(chat.frame.minY))+") == true, "the chat's: \(takers)")
    }

    /// Home, and time for the app to reach the background. Whether it did is read from the chat's state on return
    /// (`suspends`): the reported application state is not reliable right after the press.
    func leave() {
        XCUIDevice.shared.press(.home)
        Thread.sleep(forTimeInterval: 2)
        shot("zk-suspend-away")
    }

    /// Back to the app, then until it is in the foreground.
    func comeBack() {
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10), "the app came back")
    }

    func int(_ value: String?) -> Int { Int(value ?? "") ?? -1 }

    /// The canvas draws nothing while the app is in the background, also when the appearance changes there (as for
    /// the system's snapshots): no frame is built between suspend and resume. On return it is not suspended, draws
    /// again and scrolls under the finger. A fling running when the app leaves stops where it was and does not move on.
    func testSuspendsDrawingInTheBackground() {
        let device = XCUIDevice.shared
        let appearance = device.appearance
        addTeardownBlock { XCUIDevice.shared.appearance = appearance }
        device.appearance = .light
        // The theme follows the system, so an appearance change in the background asks the canvas to draw.
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "system"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_LONG"] = "1"
        app.launch()
        app.showHomeTab("Settings")
        wait(el("settings.appearance"), 10, "Settings › Appearance").tap()
        wait(app.buttons["ZeroKit"], 5, "the ZeroKit segment").tap()
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.showHomeTab("Machines")
        wait(el("home.row.kingfish"), 15, "kingfish on build-box").tap()
        var chat = wait(el("pane.chat.zerokit"), 15, "the ZeroKit chat")
        atRest(chat)
        let before = state()
        XCTAssertEqual(before["suspended"], "0", "drawing before leaving")
        XCTAssertGreaterThan(int(before["frames"]), 0, "frames were built")

        // Away, with the appearance changed and changed back meanwhile.
        leave()
        device.appearance = .dark
        Thread.sleep(forTimeInterval: 1.5)
        device.appearance = .light
        Thread.sleep(forTimeInterval: 1.5)
        comeBack()
        chat = wait(el("pane.chat.zerokit"), 10, "the ZeroKit chat after return")
        atRest(chat)
        let back = state()
        shot("zk-suspend-01-back")
        XCTAssertEqual(int(back["suspends"]), int(before["suspends"]) + 1, "suspended once in the background")
        XCTAssertGreaterThanOrEqual(int(back["framesAtSuspend"]), int(before["frames"]), "the count at suspend")
        XCTAssertEqual(int(back["framesAtResume"]), int(back["framesAtSuspend"]), "no frame built in the background")
        XCTAssertEqual(back["suspended"], "0", "not suspended after return")
        XCTAssertGreaterThan(int(back["frames"]), int(back["framesAtResume"]), "drawn again after return")

        // A drag scrolls again.
        let upper = chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3))
        let lower = chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75))
        upper.press(forDuration: 0.05, thenDragTo: lower, withVelocity: .slow, thenHoldForDuration: 0.3)
        atRest(chat)
        let dragged = state()
        XCTAssertLessThan(num(dragged, "y"), num(back, "y") - 50, "a drag down after return shows earlier messages")
        shot("zk-suspend-02-dragged")

        // A fling from the start toward the end, and away while it moves.
        for _ in 0..<6 { chat.swipeDown(velocity: .fast) }
        atRest(chat)
        var flung: [String: String] = [:]
        withoutIdleWait {
            chat.swipeUp(velocity: .fast)
            flung = state()
            XCUIDevice.shared.press(.home)
        }
        XCTAssertEqual(flung["moving"], "1", "the fling moves")
        Thread.sleep(forTimeInterval: 2)
        Thread.sleep(forTimeInterval: 1.5)
        comeBack()
        chat = wait(el("pane.chat.zerokit"), 10, "the ZeroKit chat after the second return")
        let caught = state()
        XCTAssertEqual(int(caught["suspends"]), int(back["suspends"]) + 1, "suspended again")
        XCTAssertEqual(int(caught["framesAtResume"]), int(caught["framesAtSuspend"]), "no frame built in the background")
        XCTAssertEqual(caught["moving"], "0", "the fling stopped")
        XCTAssertEqual(num(caught, "y"), num(caught, "offsetAtSuspend"), accuracy: 0.5,
                       "where it was when the app left")
        Thread.sleep(forTimeInterval: 0.6)
        XCTAssertEqual(num(state(), "y"), num(caught, "y"), accuracy: 0.01, "and it does not move on")
        shot("zk-suspend-03-fling-back")

        // The app switcher opened from the app (a swipe up from the bottom edge, held): its card, for the screenshot.
        let edge = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.998))
        let middle = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.55))
        edge.press(forDuration: 0.05, thenDragTo: middle, withVelocity: XCUIGestureVelocity(600), thenHoldForDuration: 1.2)
        Thread.sleep(forTimeInterval: 1)
        shot("zk-suspend-04-switcher")
        comeBack()
        _ = state()
    }

    /// Earlier messages loaded above while a fling toward the start runs: the scroll view's offset moves by their
    /// height in the same frame, its deceleration runs on at the speed it had, and the content on screen does not
    /// jump.
    func testLoadEarlierDuringAFlingKeepsItGoingAndTheContentInPlace() {
        let chat = openChat(["YAHUI_UITEST_DEMO_EARLIER": "1"])
        atRest(chat)
        let before = state()
        var s = before
        for _ in 0..<12 where int(s["items"]) == int(before["items"]) {
            let from = chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.35))
            from.press(forDuration: 0.02, thenDragTo: chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.6)),
                       withVelocity: XCUIGestureVelocity(1600), thenHoldForDuration: 0)
            s = state()
        }
        Thread.sleep(forTimeInterval: 1.5)
        let loaded = state()
        shot("zk-e1-earlier-loaded")
        print("load earlier: shifts while decelerating \(loaded["shiftsDec"] ?? ""), kept \(loaded["keptDec"] ?? ""), "
              + "speed \(loaded["v0"] ?? "") -> \(loaded["v1"] ?? ""), next step \(loaded["step"] ?? ""), jump \(loaded["jump"] ?? "")")
        XCTAssertGreaterThan(int(loaded["items"]), int(before["items"]), "the earlier messages loaded")
        XCTAssertGreaterThan(int(loaded["shiftsDec"]), 0, "a shift came while the scroll view decelerated")
        XCTAssertEqual(loaded["keptDec"], loaded["shiftsDec"], "the deceleration ran on through every shift")
        let v0 = num(loaded, "v0"), v1 = num(loaded, "v1")
        if abs(v0) > 150 { XCTAssertEqual(v1, v0, accuracy: abs(v0) * 0.35, "at the speed it had") }
        XCTAssertLessThan(num(loaded, "step"), max(40, abs(v0) / 30), "it went on from the shifted offset")
        XCTAssertLessThan(num(loaded, "jump"), 1, "the content on screen did not jump")
    }

    /// A message streaming at the end: following, the end stays on screen as it grows; a drag down stops following,
    /// and then what is shown stays where it is while the message grows below.
    func testStreamingAtTheEndStaysThereAndAScrollUpStopsFollowing() {
        let chat = openChat(["YAHUI_UITEST_DEMO_STREAM": "1"])
        XCTAssertTrue(waitFor(5) { self.atEnd(self.state()) }, "at the end")
        let a = state()
        Thread.sleep(forTimeInterval: 2)
        let b = state()
        XCTAssertGreaterThan(num(b, "h"), num(a, "h") + 10, "the message grew")
        XCTAssertTrue(atEnd(b), "still at the end, following")
        shot("zk-s1-streaming-end")
        let upper = chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3))
        let lower = chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.6))
        upper.press(forDuration: 0.05, thenDragTo: lower, withVelocity: .slow, thenHoldForDuration: 0.3)
        Thread.sleep(forTimeInterval: 1)
        let c = state()
        XCTAssertEqual(c["follow"], "0", "a drag down stops following")
        Thread.sleep(forTimeInterval: 2)
        let d = state()
        XCTAssertGreaterThan(num(d, "h"), num(c, "h") + 10, "the message grew on")
        XCTAssertEqual(num(d, "y"), num(c, "y"), accuracy: 0.5, "what is shown stayed")
        XCTAssertLessThan(num(d, "jump"), 1, "the content on screen did not jump")
        shot("zk-s2-streaming-away")
    }
}

extension XCTestCase {
    /// XCTest waits for the app to be idle before and after each gesture, and a decelerating scroll view keeps it
    /// busy: `body` runs without that wait, so it can read and touch the chat while a fling runs.
    func withoutIdleWait(_ body: () -> Void) {
        let cls: AnyClass? = NSClassFromString("XCUIApplicationProcess")
        let sel = NSSelectorFromString("waitForQuiescenceIncludingAnimationsIdle:isPreEvent:")
        guard let cls, let m = class_getInstanceMethod(cls, sel) else {
            XCTFail("no idle wait to skip in this XCTest")
            return
        }
        let none: @convention(block) (AnyObject, Bool, Bool) -> Void = { _, _, _ in }
        let original = method_setImplementation(m, imp_implementationWithBlock(none))
        defer { method_setImplementation(m, original) }
        body()
    }
}
