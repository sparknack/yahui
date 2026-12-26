import UIKit
import XCTest

// The pane screen's margins at the screen's edges: the tab capsule row under the screen's top, the message box over
// its bottom. On the debug build's made-up fleet (YAHUI_UITEST_DEMO), ZeroKit drawing kingfish's chat.

final class SideBarPaneMarginsTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        continueAfterFailure = false
        app = XCUIApplication()
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 15, _ what: String = "") -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(what.isEmpty ? e.description : what)")
        return e
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    /// The debug bridge's geometry (YAHUI_CTL).
    func geometry() -> [String: Any] {
        guard let dir = env["YAHUI_CTL"] else { return [:] }
        let out = dir + "/geometry.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/geometry", contents: Data())
        let end = Date().addingTimeInterval(10)
        while Date() < end, !FileManager.default.fileExists(atPath: out) { RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        guard let data = FileManager.default.contents(atPath: out),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return [:] }
        return json
    }

    /// With the system's bar on a side, the screen's top and bottom edges carry no status bar and no home indicator:
    /// the tab capsule row keeps the gap from the top edge that it keeps from the screen's side, and the message box
    /// the gap from the bottom edge that it keeps from the screen's side. Without a bar the frames are only printed
    /// (the ordinary iPhone's are compared before and after a change).
    func testEdgesKeepTheSideInsetWithTheBarOnASide() throws {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"]
        app.launchEnvironment = ["YAHUI_UITEST_DEMO": "1"]
        if let dir = env["YAHUI_CTL"] { app.launchEnvironment["YAHUI_CTL"] = dir }
        app.launch()
        app.showHomeTab("Settings")
        wait(el("settings.appearance"), 10, "Settings › Appearance").tap()
        wait(app.buttons["ZeroKit"], 5, "the ZeroKit segment").tap()
        // Back to Settings' list: in its top bar, or in the system's bar on a side.
        let back = app.buttons["BackButton"]
        (back.exists ? back : app.navigationBars.buttons.element(boundBy: 0)).tap()
        app.showHomeTab("All")
        wait(el("home.row.kingfish"), 15, "kingfish on build-box").tap()
        let box = wait(el("composer.box"), 15, "the message box")
        let capsule = wait(el("pane.tabCapsule"), 5, "the tab capsule")
        RunLoop.current.run(until: Date().addingTimeInterval(1))
        shot("pane-chat")
        let g = geometry()
        let window = app.windows.firstMatch.frame
        print("MEASURE window=\(window) capsule=\(capsule.frame) box=\(box.frame) field=\(el("composer.field").frame)")
        for k in ["window", "safe_area", "duo"] {
            if let v = g[k], let d = try? JSONSerialization.data(withJSONObject: v) { print("MEASURE \(k)=\(String(decoding: d, as: UTF8.self))") }
        }
        guard let duo = g["duo"] as? [String: Any], let bar = duo["side_bar"] as? [String: Any],
              let f = bar["frame"] as? [Double], f.count == 4 else {
            // No bar on a side: the frames held wide too.
            XCUIDevice.shared.orientation = .landscapeLeft
            RunLoop.current.run(until: Date().addingTimeInterval(2))
            shot("pane-chat-wide")
            print("MEASURE wide window=\(app.windows.firstMatch.frame) capsule=\(capsule.frame) box=\(box.frame)")
            XCUIDevice.shared.orientation = .portrait
            return
        }
        // The side away from the bar.
        let onRight = f[0] + f[2] / 2 > Double(window.midX)
        let capsuleSide = onRight ? capsule.frame.minX - window.minX : window.maxX - capsule.frame.maxX
        let boxSide = onRight ? box.frame.minX - window.minX : window.maxX - box.frame.maxX
        XCTAssertEqual(capsule.frame.minY - window.minY, capsuleSide, accuracy: 0.5,
                       "the capsule row's gap from the top edge is its side inset: \(capsule.frame) in \(window)")
        XCTAssertEqual(window.maxY - box.frame.maxY, boxSide, accuracy: 0.5,
                       "the message box's gap from the bottom edge is its side inset: \(box.frame) in \(window)")
    }
}
