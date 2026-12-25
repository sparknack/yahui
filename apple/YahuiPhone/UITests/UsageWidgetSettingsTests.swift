import XCTest

// Settings › Account Usage › Widget with the demo fleet's readings (Claude Code, Codex, Antigravity CLI): each pick
// shows its place in the widget, in pick order (YAHUI_SHOTS: usage-widget-settings.png).
extension PhoneComposerTests {
    func test5gUsageWidgetChoice() throws {
        launch()
        app.showHomeTab("Settings")
        let claude = el("settings.usageWidget.claude"), codex = el("settings.usageWidget.codex"), agy = el("settings.usageWidget.agy")
        for _ in 0..<10 where !(agy.exists && agy.isHittable && codex.isHittable) { app.swipeUp() }
        _ = wait(agy, 5, "the widget's providers")
        // A choice left by an earlier run (the App Group's defaults outlive -YahuiReset): taken out first.
        for e in [codex, agy, claude] where !((e.value as? String) ?? "").isEmpty { e.tap() }
        agy.tap()
        claude.tap()
        XCTAssertEqual(agy.value as? String, "1")
        XCTAssertEqual(claude.value as? String, "2")
        XCTAssertEqual((codex.value as? String) ?? "", "")
        if let dir = ProcessInfo.processInfo.environment["YAHUI_SHOTS"] {
            try XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent("usage-widget-settings.png"))
        }
    }
}
