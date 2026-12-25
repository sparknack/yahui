import XCTest

// The usage widget itself on the Home Screen, with the demo fleet's readings as the app writes them through its real
// path (the feed writes the App Group's file; the widget reads it): placed through the Home Screen's own edit mode and
// widget gallery, pictured in light, dark and the tinted look (YAHUI_SHOTS: home-widget-*.png), then tapped: the app
// opens where it was. Its background refresh run as the system would, through the debug bridge
// (YAHUI_CTL): the client ended, a newer reading written within 20 s.
extension PhoneComposerTests {
    private var board: XCUIApplication { XCUIApplication(bundleIdentifier: "com.apple.springboard") }

    /// Springboard's elements at a step, for when its words differ from these (YAHUI_SHOTS: springboard-<step>.txt).
    private func dump(_ step: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? board.debugDescription.write(toFile: dir + "/springboard-\(step).txt", atomically: true, encoding: .utf8)
    }

    /// The first of `labels` springboard shows (a label may start with a space, before its symbol), tapped; nil (with a
    /// dump) when none appears in `t` seconds.
    @discardableResult private func tapBoard(_ labels: [String], _ step: String, _ t: TimeInterval = 5) -> String? {
        let deadline = Date().addingTimeInterval(t)
        repeat {
            for l in labels {
                let e = board.descendants(matching: .any).matching(NSPredicate(format: "label IN %@ AND elementType != %d", [l, " " + l],
                                                                               XCUIElement.ElementType.icon.rawValue)).firstMatch
                if e.exists, e.isHittable { e.tap(); return l }
            }
            Thread.sleep(forTimeInterval: 0.3)
        } while Date() < deadline
        dump(step)
        shot("springboard-" + step)
        return nil
    }

    /// The app's icon and the placed widget: both icons named Yahui, the widget's value "Widget".
    private var icon: XCUIElement { board.icons.matching(NSPredicate(format: "label == 'Yahui' AND value != 'Widget'")).firstMatch }
    private var widget: XCUIElement { board.icons.matching(NSPredicate(format: "label == 'Yahui' AND value == 'Widget'")).firstMatch }

    /// The system's appearance, switched by the script that runs the test (ui2.sh watches YAHUI_CTL for `want-<look>`).
    private func appearance(_ look: String) {
        guard let dir = env["YAHUI_CTL"] else { return }
        try? FileManager.default.removeItem(atPath: dir + "/done-" + look)
        FileManager.default.createFile(atPath: dir + "/want-" + look, contents: Data())
        XCTAssertTrue(waitFor(20) { FileManager.default.fileExists(atPath: dir + "/done-" + look) }, "appearance \(look)")
        Thread.sleep(forTimeInterval: 2)
    }

    /// Edit › Customize on the Home Screen, from the app's icon; true when the panel opened.
    private func customize(_ step: String) -> Bool {
        icon.press(forDuration: 1.2)
        return tapBoard(["Edit Home Screen"], "menu-" + step) != nil && tapBoard(["Edit"], "edit-" + step) != nil
            && tapBoard(["Customize"], "customize-" + step) != nil
    }

    func test5hUsageWidgetOnTheHomeScreen() throws {
        launch()
        app.showHomeTab("Settings")
        let claude = el("settings.usageWidget.claude"), codex = el("settings.usageWidget.codex"), agy = el("settings.usageWidget.agy")
        for _ in 0..<10 where !(agy.exists && agy.isHittable && codex.isHittable) { app.swipeUp() }
        _ = wait(agy, 5, "the widget's providers")
        // Nothing chosen: the widget shows the first three with a reading.
        for e in [codex, agy, claude] where !((e.value as? String) ?? "").isEmpty { e.tap() }
        XCUIDevice.shared.press(.home)

        // The Home Screen's edit mode, from the app's icon (on whichever page it is), its gallery, Yahui's widget.
        XCTAssertTrue(icon.waitForExistence(timeout: 10), "the app's icon")
        for _ in 0..<4 where !icon.isHittable { board.swipeLeft() }
        icon.press(forDuration: 1.2)
        XCTAssertNotNil(tapBoard(["Edit Home Screen"], "menu"), "Edit Home Screen")
        if tapBoard(["Add Widget"], "add", 2) == nil {
            XCTAssertNotNil(tapBoard(["Edit"], "edit"), "Edit")
            XCTAssertNotNil(tapBoard(["Add Widget"], "add-menu"), "Add Widget")
        }
        let search = board.searchFields.firstMatch
        XCTAssertTrue(search.waitForExistence(timeout: 10), "the gallery's search")
        search.tap()
        search.typeText("Yahui")
        XCTAssertNotNil(tapBoard(["Yahui"], "result", 10), "Yahui in the gallery")
        shot("home-widget-gallery")
        XCTAssertNotNil(tapBoard(["Add Widget"], "detail", 10), "Add Widget")
        XCTAssertNotNil(tapBoard(["Done"], "done", 10), "Done")
        XCTAssertTrue(widget.waitForExistence(timeout: 5), "the placed widget")
        Thread.sleep(forTimeInterval: 2)
        shot("home-widget-light")
        appearance("dark")
        shot("home-widget-dark")
        appearance("light")
        // The tinted look (Edit › Customize), when this system offers it; back to the default after.
        if customize("tint") {
            dump("customize")
            shot("home-widget-customize")
            if tapBoard(["Tinted"], "tinted") != nil {
                Thread.sleep(forTimeInterval: 1)
                XCUIDevice.shared.press(.home)
                XCUIDevice.shared.press(.home)
                Thread.sleep(forTimeInterval: 3)
                shot("home-widget-tinted")
                if customize("default") { tapBoard(["Default"], "default") }
            }
        }
        XCUIDevice.shared.press(.home)
        XCUIDevice.shared.press(.home)
        Thread.sleep(forTimeInterval: 2)

        // A tap on the widget opens the app where it was: the list the app showed before, not Account Usage.
        app.activate()
        app.showHomeTab("Machines")
        XCUIDevice.shared.press(.home)
        XCTAssertTrue(widget.waitForExistence(timeout: 5), "the placed widget")
        widget.tap()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        Thread.sleep(forTimeInterval: 2)
        XCTAssertFalse(app.navigationBars["Account Usage"].exists, "the tap leads nowhere of its own")
        shot("home-widget-tap")

        // The Home Screen as it was: the widget removed.
        XCUIDevice.shared.press(.home)
        if widget.waitForExistence(timeout: 5) {
            widget.press(forDuration: 1.2)
            if tapBoard(["Remove Widget"], "remove") != nil { tapBoard(["Remove"], "remove-confirm") }
        }
        XCUIDevice.shared.press(.home)
    }

    func test5iUsageWidgetBackgroundRefresh() throws {
        let dir = try XCTUnwrap(env["YAHUI_CTL"], "needs YAHUI_CTL")
        launch()
        app.showHomeTab("Settings")
        let out = dir + "/usage-refresh.out"
        try? FileManager.default.removeItem(atPath: out)
        // The first reading is written at launch; a later client brings a newer one.
        Thread.sleep(forTimeInterval: 2)
        FileManager.default.createFile(atPath: dir + "/usage-refresh", contents: Data())
        XCTAssertTrue(waitFor(25) { FileManager.default.fileExists(atPath: out) }, "the refresh's result")
        let text = try String(contentsOfFile: out, encoding: .utf8)
        if let shots = env["YAHUI_SHOTS"] { try? text.write(toFile: shots + "/usage-refresh.txt", atomically: true, encoding: .utf8) }
        XCTAssertTrue(text.hasPrefix("written "), text)
        let ms = Int(text.dropFirst("written ".count).prefix { $0.isNumber }) ?? .max
        XCTAssertLessThan(ms, 20_000, text)
        let times = text.components(separatedBy: "file read_at ").last?.components(separatedBy: ";").first?.components(separatedBy: " -> ") ?? []
        XCTAssertEqual(times.count, 2, text)
        XCTAssertLessThan(Double(times.first ?? "") ?? .infinity, Double(times.last ?? "") ?? 0, "the file holds the newer reading: \(text)")
    }
}
