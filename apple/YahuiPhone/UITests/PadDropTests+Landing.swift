import UIKit
import Vision
import XCTest

// The landing of a drop by touch. The runtime answers `pane.swap` and `pane.move` 1.5 s late
// (YAHUI_UITEST_DEMO_DROP_ANSWER: `slow` carries them out then, `refuse` refuses them then), so what shows before the
// answer is the window's own: the plates' pictures glide to their new places and fade into the plates there, laid out
// at their new sizes from the drop on, well before the runtime answers. On kingfish's tab with three chat plates drawn
// by ZeroKit (YAHUI_UITEST_DEMO_CHATS=3: the agent's chat on the left, Review top right, Notes bottom right) and on
// meadow's notes (a shell plate, a chat page), the sidebar hidden. With YAHUI_UITEST_DEMO_TICKER kingfish's third pane
// is Ticker instead of Notes, a shell that prints a numbered line every half second (Tick 1, Tick 2, …).

extension PadDropTests {
    /// Settings › Appearance › Renderer set to ZeroKit, then kingfish's tab with its three plates, the sidebar hidden:
    /// the chats left, top right, and bottom right a third chat or (`ticker`) Ticker's shell.
    func kingfish(answer: String, ticker: Bool = false) -> [XCUIElement] {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", env["YAHUI_THEME"] ?? "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_CHATS"] = "3"
        app.launchEnvironment["YAHUI_UITEST_DEMO_DROP_ANSWER"] = answer
        if ticker { app.launchEnvironment["YAHUI_UITEST_DEMO_TICKER"] = "1" }
        app.launch()
        let settings = el("sidebar.settings")
        if !settings.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        XCTAssertTrue(settings.waitForExistence(timeout: 10), "the sidebar's Settings")
        settings.tap()
        XCTAssertTrue(el("settings.appearance").waitForExistence(timeout: 10), "Settings › Appearance")
        el("settings.appearance").tap()
        XCTAssertTrue(app.buttons["ZeroKit"].waitForExistence(timeout: 5), "the Renderer setting")
        app.buttons["ZeroKit"].tap()
        el("settings.done").tap()
        let allChip = el("sidebar.tab.all")
        if allChip.waitForExistence(timeout: 10) { allChip.tap() }
        XCTAssertTrue(el("home.row.kingfish").waitForExistence(timeout: 20), "kingfish in the sidebar")
        el("home.row.kingfish").tap()
        sleep(2)
        if app.buttons["Hide Sidebar"].exists { app.buttons["Hide Sidebar"].tap() }
        let chats = ticker ? 2 : 3
        XCTAssertTrue(waitFor(20) { self.zeroKitChats().count == chats }, "\(chats) chat plates")
        sleep(2)
        return zeroKitChats()
    }

    /// The ZeroKit chats on screen, left to right, then top to bottom.
    func zeroKitChats() -> [XCUIElement] {
        app.descendants(matching: .any).matching(identifier: "pane.chat.zerokit").allElementsBoundByIndex
            .filter { $0.frame.width > 100 && $0.frame.height > 60 }
            .sorted { a, b in abs(a.frame.minX - b.frame.minX) > 4 ? a.frame.minX < b.frame.minX : a.frame.minY < b.frame.minY }
    }

    /// The frame of the title `name` in a plate's header (the lowest text with that label: the tab row may show it too).
    func plateTitle(_ name: String) -> CGRect? {
        app.staticTexts.matching(NSPredicate(format: "label == %@", name)).allElementsBoundByIndex
            .map { $0.frame }.filter { !$0.isEmpty }.max { $0.minY < $1.minY }
    }

    /// The plate carried from the header point `header` to `onto` (window points), resting there, and let go. Then,
    /// read as often as the screen can be read from the lift on, for `seconds` or until the landing is over: the
    /// landing's pictures, its well and, once neither shows, `placed` (the plates where the drop puts them); each
    /// reading at the time it began. The readings go to the log.
    func land(from header: CGPoint, onto: CGPoint, for seconds: TimeInterval,
              placed: () -> Bool) throws -> [(t: TimeInterval, pictures: Int, well: Bool, placed: Bool)] {
        var path = TouchPath(down: screen(header), hold: 1.2)
        path.move(to: screen(onto), rest: 1.5)
        let running = try start(path)
        XCTAssertTrue(waitFor(8) { self.well.exists }, "the plate is carried: its empty place")
        try running.wait()
        let lift = Date()
        var readings: [(t: TimeInterval, pictures: Int, well: Bool, placed: Bool)] = []
        while Date() < lift.addingTimeInterval(seconds) {
            let t = Date().timeIntervalSince(lift)
            let pictures = app.descendants(matching: .any).matching(identifier: "plate.picture").count, w = well.exists
            let p = pictures == 0 && !w && placed()
            readings.append((t, pictures, w, p))
            if p { break }
        }
        print("PadDropTests landing readings: " + readings.map {
            String(format: "%.2f:%d%@%@", $0.t, $0.pictures, $0.well ? "w" : "", $0.placed ? "p" : "")
        }.joined(separator: " "))
        return readings
    }

    /// The label of `e` as one reading, nil while it is not on screen.
    func label(_ e: XCUIElement) -> String? {
        MainActor.assumeIsolated { (try? e.snapshot())?.label }
    }

    /// Readings from the first one at which the plates show at their new places with no picture and no well over them.
    func landed(_ readings: [(t: TimeInterval, pictures: Int, well: Bool, placed: Bool)]) -> TimeInterval? {
        readings.first { $0.pictures == 0 && !$0.well && $0.placed }?.t
    }

    /// Review's plate (top right) carried from its header onto the middle of the agent's plate (left) and let go there:
    /// a swap. Within 1.2 s of the lift, while the runtime has not answered yet, the plates show at their new places
    /// (Review's title over the left plate) with no picture and no well left over them; and so they stay once the
    /// answer has come.
    func testASwapOfTwoChatsLandsBeforeTheRuntimeAnswers() throws {
        let chats = kingfish(answer: "slow")
        let left = chats[0].frame, topRight = chats[1].frame
        let readings = try land(from: CGPoint(x: topRight.minX + 90, y: topRight.minY - 22), onto: CGPoint(x: left.midX, y: left.midY),
                                for: 1.2) { (self.plateTitle("Review")?.midX ?? .infinity) < left.maxX }
        let at = landed(readings)
        XCTAssertNotNil(at, "within 1.2 s of the lift, before the runtime's answer, Review's plate on the left and nothing over the plates")
        sleep(2)
        XCTAssertTrue((plateTitle("Review")?.midX ?? .infinity) < left.maxX && (plateTitle("claude")?.minX ?? 0) > left.maxX,
                      "swapped once the runtime answered: Review \(String(describing: plateTitle("Review"))) claude \(String(describing: plateTitle("claude")))")
        shot("landing-swap-two-chats")
        nothingCarried("the swap")
    }

    /// The chat page's plate (right) carried onto the shell plate (left), a terminal taking the swap: within 1.2 s of the
    /// lift, before the runtime's answer, the chat page is on the left, nothing over the plates.
    func testAChatSwappedOntoATerminalLandsBeforeTheRuntimeAnswers() throws {
        let (web, grid) = notes(demo: ["YAHUI_UITEST_DEMO_DROP_ANSWER": "slow"])
        let readings = try land(from: header(left: false, grid), onto: point(grid, 0.25, 0.5), for: 1.2) {
            web.exists && web.frame.midX < grid.midX
        }
        XCTAssertNotNil(landed(readings), "within 1.2 s of the lift, before the runtime's answer, the chat page on the left and nothing over the plates")
        sleep(2)
        XCTAssertTrue(web.exists && web.frame.midX < grid.midX && web.frame.height > grid.height * 0.8,
                      "swapped once the runtime answered: \(frame(web)) in \(grid)")
        nothingCarried("the swap")
    }

    /// Review's plate (top right) carried onto the middle of the agent's plate (left), held there and let go: a swap.
    /// On its way the finger crosses the agent's plate's right edge, where a pane docked beside it would be too small
    /// (Too small to split), before it reaches the middle (Swap). From once the glass says Swap until a second after the
    /// touch is over, nothing on the screen says Too small to split: neither the glass nor the plates' pictures sliding
    /// to their new places (pictures of what the plates showed). The screen is taken as often as it can be and read as
    /// text afterwards.
    func testASwapLetGoShowsNoRefusalAsItLands() throws {
        let chats = kingfish(answer: "")
        let left = chats[0].frame, topRight = chats[1].frame
        var path = TouchPath(down: screen(CGPoint(x: topRight.minX + 90, y: topRight.minY - 22)), hold: 1.2)
        path.move(to: screen(CGPoint(x: left.midX, y: left.midY)), rest: 1.5)
        let running = try start(path)
        XCTAssertTrue(waitFor(10) { self.label(self.glass) == "Swap" }, "held over the middle of the agent's plate: Swap")
        // The glass's change from the edge's refusal to Swap is drawn by now.
        RunLoop.current.run(until: Date().addingTimeInterval(0.3))
        var screens: [XCUIScreenshot] = []
        var lifted: Date?
        let limit = Date().addingTimeInterval(path.duration + 20)
        while Date() < limit {
            if lifted == nil, running.done { lifted = Date() }
            if let lifted, Date().timeIntervalSince(lifted) > 1.0 { break }
            screens.append(XCUIScreen.main.screenshot())
        }
        XCTAssertNotNil(lifted, "the touch is over")
        let read = screens.map { onScreen(upright($0.image)) }
        let refusals = read.indices.filter { i in read[i].contains { $0.localizedCaseInsensitiveContains("too small") } }
        let swaps = read.indices.filter { i in read[i].contains { $0.localizedCaseInsensitiveContains("swap") } }
        print("PadDropTests screens from Swap to a second after the touch: \(screens.count); Swap on \(swaps); Too small to split on \(refusals)")
        for i in refusals { shot("landing-refusal-\(i)", upright(screens[i].image)) }
        XCTAssertFalse(swaps.isEmpty, "the glass's Swap read on the screens: the screens are read")
        XCTAssertEqual(refusals, [], "no screen from the hold over the middle to the landing's end says Too small to split")
        XCTAssertTrue(waitFor(6) { (self.plateTitle("Review")?.midX ?? .infinity) < left.maxX && (self.plateTitle("claude")?.minX ?? 0) > left.maxX },
                      "swapped: Review \(String(describing: plateTitle("Review"))) claude \(String(describing: plateTitle("claude")))")
        nothingCarried("the swap")
    }

    /// The lines of text on `image` (Vision's text recognition).
    func onScreen(_ image: UIImage) -> [String] {
        guard let cg = image.cgImage else { return [] }
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        try? VNImageRequestHandler(cgImage: cg).perform([request])
        return (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }
    }

    /// The newest of the ticker's lines written on `image` (Vision), nil when none is.
    func tickerCount(_ image: UIImage) -> Int? {
        onScreen(image).compactMap { line in
            line.range(of: #"Tick\s*\d+"#, options: .regularExpression).flatMap { Int(line[$0].filter(\.isNumber)) }
        }.max()
    }

    /// Carried along `path`, held where the glass says `says`, and let go: the ticker's newest line on each screen taken
    /// (as often as it can be) from the hold until a second after the touch is over, which covers the landing's slide
    /// and fade. The readings go to the log.
    func tickerAsItLands(_ path: TouchPath, says: String) throws -> [Int?] {
        let running = try start(path)
        XCTAssertTrue(waitFor(10) { self.label(self.glass) == says }, "held there: \(says)")
        var screens: [XCUIScreenshot] = []
        var lifted: Date?
        let limit = Date().addingTimeInterval(path.duration + 20)
        while Date() < limit {
            if lifted == nil, running.done { lifted = Date() }
            if let lifted, Date().timeIntervalSince(lifted) > 1.0 { break }
            screens.append(XCUIScreen.main.screenshot())
        }
        XCTAssertNotNil(lifted, "the touch is over")
        let read = screens.map { tickerCount(upright($0.image)) }
        print("PadDropTests ticker from the hold to a second after the touch: " + read.map { $0.map(String.init) ?? "-" }.joined(separator: " "))
        for i in stepsBack(read) { shot("landing-ticker-\(i)", upright(screens[i].image)) }
        return read
    }

    /// The readings that step back: a line at least two older than the newest read before it (one older is a line
    /// being drawn). A reading counts only when the next one agrees with it within a line: a screen taken as the
    /// pictures fade into the plates shows two lines over each other, and may be read as neither.
    func stepsBack(_ read: [Int?]) -> [Int] {
        var newest: Int?
        var out: [Int] = []
        for i in read.indices.dropLast() {
            guard let n = read[i], let next = read[i + 1], abs(n - next) <= 1 else { continue }
            if let top = newest, n < top - 1 { out.append(i) }
            newest = max(newest ?? n, n)
        }
        return out
    }

    /// Review's plate (top right) carried onto the middle of the agent's plate (left) and let go: a swap. Ticker's shell
    /// under Review keeps its place and size: from the hold through the landing (the runtime answers 1.5 s late) the
    /// screen shows its lines as they are, never stepping back to the lines of an earlier moment (a picture of it taken
    /// before the release).
    func testAPlateTheSwapLeavesInPlaceStaysLiveAsItLands() throws {
        let chats = kingfish(answer: "slow", ticker: true)
        let left = chats[0].frame, topRight = chats[1].frame
        var path = TouchPath(down: screen(CGPoint(x: topRight.minX + 90, y: topRight.minY - 22)), hold: 1.2)
        path.move(to: screen(CGPoint(x: left.midX, y: left.midY)), rest: 2.5)
        let read = try tickerAsItLands(path, says: "Swap")
        XCTAssertGreaterThan(read.compactMap { $0 }.count, read.count / 2, "the ticker's lines read on most screens: \(read)")
        XCTAssertEqual(stepsBack(read), [], "the ticker's lines never step back: \(read)")
        XCTAssertTrue(waitFor(6) { (self.plateTitle("Review")?.midX ?? .infinity) < left.maxX && (self.plateTitle("claude")?.minX ?? 0) > left.maxX },
                      "swapped: Review \(String(describing: plateTitle("Review"))) claude \(String(describing: plateTitle("claude")))")
        nothingCarried("the swap")
    }

    /// Review's plate (top right) carried near the foot of the agent's plate (left) and let go: it docks below the
    /// agent, and Ticker's shell under Review takes the right side's whole height. Its picture slides there as it was
    /// at the release: from the hold through the landing the ticker's lines never step back to those of an earlier
    /// moment.
    func testAPlateTheDropMovesIsPicturedAsAtTheRelease() throws {
        let chats = kingfish(answer: "slow", ticker: true)
        let left = chats[0].frame, topRight = chats[1].frame
        var path = TouchPath(down: screen(CGPoint(x: topRight.minX + 90, y: topRight.minY - 22)), hold: 1.2)
        path.move(to: screen(CGPoint(x: left.midX, y: left.maxY - left.height * 0.06)), rest: 2.5)
        let read = try tickerAsItLands(path, says: "Move here")
        XCTAssertGreaterThan(read.compactMap { $0 }.count, read.count / 2, "the ticker's lines read on most screens: \(read)")
        XCTAssertEqual(stepsBack(read), [], "the ticker's lines never step back: \(read)")
        XCTAssertTrue(waitFor(8) {
            guard let review = self.plateTitle("Review"), let agent = self.plateTitle("claude") else { return false }
            return review.maxX < left.maxX && agent.maxX < left.maxX && review.minY > agent.maxY + 100
        }, "Review below the agent: Review \(String(describing: plateTitle("Review"))) claude \(String(describing: plateTitle("claude")))")
        nothingCarried("the drop")
    }

    /// The same swap of two chats, which the runtime refuses 1.5 s after the drop: until then the plates show where the
    /// drop put them, then they go back to where the panes are (Review top right), nothing over them, nothing carried.
    func testASwapTheRuntimeRefusesEndsWhereThePanesAre() throws {
        let chats = kingfish(answer: "refuse")
        let left = chats[0].frame, topRight = chats[1].frame
        let readings = try land(from: CGPoint(x: topRight.minX + 90, y: topRight.minY - 22), onto: CGPoint(x: left.midX, y: left.midY),
                                for: 1.2) { (self.plateTitle("Review")?.midX ?? .infinity) < left.maxX }
        XCTAssertNotNil(landed(readings), "before the refusal the plates show where the drop put them")
        XCTAssertTrue(waitFor(6) {
            (self.plateTitle("Review").map { $0.minX > left.maxX && $0.midY < topRight.midY } ?? false)
                && !self.el("plate.picture").exists
        }, "back where the panes are once refused: Review \(String(describing: plateTitle("Review")))")
        XCTAssertTrue((plateTitle("claude")?.midX ?? .infinity) < left.maxX, "the agent's plate on the left again")
        nothingCarried("the refused swap")
    }
}
