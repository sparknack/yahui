import UIKit
import XCTest

// An iPad chat plate on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: kingfish's agent on
// build-box, its chat on DemoConversation; with YAHUI_UITEST_DEMO_CHATS kingfish's tab is split in two chat
// panes). As on the iPhone: the page draws no composer of its own, the native message box sits at the plate's
// bottom; typing and Send; the Tasks and Model sheets from the box open and close; the sub-agent sheet the page
// asks for is the window's. With two chat plates each has its own box and only the focused plate's box holds
// the keyboard. The tasks are put into the page (PhoneDebugBridge, YAHUI_CTL). Screenshots, upright, light and
// dark (YAHUI_SHOTS): plate-wide, plate-stacked, plate-narrow, plate-tasks, plate-model, plate-subagent.

final class PadChatPlateTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    var win: CGRect { app.windows.firstMatch.frame }
    func at(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }
    var keyboardUp: Bool { app.keyboards.count > 0 }
    func hasFocus(_ e: XCUIElement) -> Bool { (e.value(forKey: "hasKeyboardFocus") as? Bool) ?? false }
    func value(_ e: XCUIElement) -> String { e.value as? String ?? "" }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }

    /// The screen as the user sees it, upright, into `$YAHUI_SHOTS/<name>.png`.
    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        let image = XCUIScreen.main.screenshot().image
        let format = UIGraphicsImageRendererFormat()
        format.scale = image.scale
        let (w, h) = (image.size.width, image.size.height)
        let turn = (h > w) != (win.height > win.width)
        let out = UIGraphicsImageRenderer(size: turn ? CGSize(width: h, height: w) : image.size, format: format).image { c in
            let g = c.cgContext
            if turn, XCUIDevice.shared.orientation == .landscapeRight { g.translateBy(x: h, y: 0); g.rotate(by: .pi / 2) }
            else if turn { g.translateBy(x: 0, y: w); g.rotate(by: -.pi / 2) }
            image.draw(at: .zero)
        }
        try? out.pngData()?.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    /// A script in the focused plate's chat page (PhoneDebugBridge, with YAHUI_CTL); its result as text.
    func page(_ js: String, _ t: TimeInterval = 10) -> String? {
        guard let dir = env["YAHUI_CTL"] else { return nil }
        let out = dir + "/eval.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/eval.js", contents: Data(js.utf8))
        guard waitFor(t, { FileManager.default.fileExists(atPath: out) }) else { return nil }
        return try? String(contentsOfFile: out, encoding: .utf8)
    }

    /// The layout as the app reports it, in window points (PhoneDebugBridge's geometry, with YAHUI_CTL).
    func geometry() -> [String: Any]? {
        guard let dir = env["YAHUI_CTL"] else { return nil }
        let out = dir + "/geometry.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/geometry", contents: Data())
        guard waitFor(5, { FileManager.default.fileExists(atPath: out) }), let d = FileManager.default.contents(atPath: out) else { return nil }
        return try? JSONSerialization.jsonObject(with: d) as? [String: Any]
    }

    /// The focused plate laid out for its own width (docs 01.03): within 600 pt the page's column spans the plate,
    /// 16 pt each side and no maximum; wider, it is the Message width's column with its gutters. The box's glass
    /// spans the plate inside its 10 pt inset while the plate is narrower than the column's text width at the
    /// page's zoom (ChatColumn.boxMaxWidth), and is that wide, centred, in a wider plate. The column's numbers
    /// are the page's own (its tokens and zoom); the plate and the glass as laid out (PhoneDebugBridge). The
    /// box's accessibility frame is not the glass: it is the union of its controls' frames.
    func checkLayoutFollowsWidth(_ when: String) {
        let js = "(()=>{const r=document.documentElement,t=getComputedStyle(r),c=getComputedStyle(document.querySelector('.kf-pane .col'));"
            + "return JSON.stringify({width:innerWidth,narrow:matchMedia('(max-width: 600px)').matches,pad:parseFloat(c.paddingLeft),"
            + "max:parseFloat(c.maxWidth),col:parseFloat(t.getPropertyValue('--chat-content-max-width')),"
            + "gutter:parseFloat(t.getPropertyValue('--chat-content-gutter')),zoom:parseFloat(r.style.zoom||'1')})})()"
        let rect = { (a: Any?) -> CGRect? in (a as? [Double]).flatMap { $0.count == 4 ? CGRect(x: $0[0], y: $0[1], width: $0[2], height: $0[3]) : nil } }
        let text = page(js) ?? "-"
        let parsed = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any]
        let n = { (k: String) -> CGFloat? in (parsed?[k] as? NSNumber).map { CGFloat($0.doubleValue) } }
        let g = geometry()
        guard let laid = parsed, let width = n("width"), let pad = n("pad"), let gutter = n("gutter"), let zoom = n("zoom"),
              let web = rect((g?["chat"] as? [String: Any])?["in_window"]), let glass = rect((g?["composer"] as? [String: Any])?["glass"]) else {
            return XCTFail("\(when): the focused plate's page and box as laid out (YAHUI_CTL): page \(text), geometry \(g.map { "\($0["chat"] ?? "-") \($0["composer"] ?? "-")" } ?? "-")")
        }
        let narrow = web.width <= 600
        let report = "\(when): plate \(web), glass \(glass), page \(text)"
        XCTAssertEqual(width, web.width, accuracy: 1, "the page as wide as its plate: \(report)")
        XCTAssertEqual(laid["narrow"] as? Bool, narrow, "the page's layout for its width: \(report)")
        XCTAssertEqual(pad, narrow ? 16 : gutter, accuracy: 0.5, "the column's side margins: \(report)")
        if narrow {
            XCTAssertNil(n("max"), "no maximum on a narrow plate's column: \(report)")
        } else {
            XCTAssertEqual(n("max"), n("col"), "the Message width's maximum on the column: \(report)")
        }
        let boxMax = n("col").map { ($0 - 2 * gutter) * zoom } ?? .infinity
        XCTAssertEqual(glass.width, min(web.width - 20, boxMax), accuracy: 1, "the box's width: \(report)")
        XCTAssertEqual(glass.midX, web.midX, accuracy: 1, "the box centred under its page: \(report)")
    }

    /// kingfish's tab in the window: its chat plates (one, or two with `two`), each page loaded.
    func open(dark: Bool, two: Bool) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", dark ? "dark" : "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_CHATS"] = two ? "1" : nil
        if let ctl = env["YAHUI_CTL"] { app.launchEnvironment["YAHUI_CTL"] = ctl }
        app.launch()
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        if machines.waitForExistence(timeout: 10) { machines.tap() }
        let row = el("home.row.kingfish")
        XCTAssertTrue(row.waitForExistence(timeout: 20), "kingfish in the sidebar")
        row.tap()
        let n = two ? 2 : 1
        XCTAssertTrue(waitFor(20) { self.pages().count == n }, "\(n) chat plate(s): \(pages().map { "\($0.frame)" })")
        // A short plate shows only the last lines of the conversation, so one text is enough.
        XCTAssertTrue(waitFor(15) { self.pages().allSatisfy { $0.staticTexts.count > 0 } }, "the conversation on each page: \(pages().map { $0.staticTexts.count })")
    }

    /// The pages on screen, one per plate: a page is in the tree as several nested web views with the same frame.
    /// With the keyboard up a page can be short.
    func pages() -> [XCUIElement] {
        var seen: [CGRect] = []
        return app.webViews.allElementsBoundByIndex.filter { w in
            let f = w.frame
            guard f.width > 100, f.height > 30, !seen.contains(f) else { return false }
            seen.append(f)
            return true
        }
    }

    /// The chat plates, in reading order: each page and the message box under it.
    func plates() -> [(web: XCUIElement, box: XCUIElement)] {
        let order: (XCUIElement, XCUIElement) -> Bool = { a, b in
            abs(a.frame.minY - b.frame.minY) > 4 ? a.frame.minY < b.frame.minY : a.frame.minX < b.frame.minX
        }
        let webs = pages().sorted(by: order)
        let boxes = app.descendants(matching: .any).matching(identifier: "composer.box").allElementsBoundByIndex
        return webs.compactMap { w in
            boxes.first { b in b.frame.midX > w.frame.minX && b.frame.midX < w.frame.maxX && abs(b.frame.minY - w.frame.maxY) < 80 }.map { (w, $0) }
        }
    }
    func field(_ box: XCUIElement) -> XCUIElement { box.descendants(matching: .any).matching(identifier: "composer.field").firstMatch }
    func control(_ id: String, _ box: XCUIElement) -> XCUIElement { box.descendants(matching: .any).matching(identifier: id).firstMatch }
    /// The title in a plate's header: the agent's name, or the pane's title. The tab strip above the plates may
    /// show the same name (the focused pane's), so the lowest one outside the pages.
    func title(_ name: String) -> XCUIElement? {
        let webs = pages().map { $0.frame }
        return app.staticTexts.matching(NSPredicate(format: "label == %@", name)).allElementsBoundByIndex
            .filter { t in !t.frame.isEmpty && !webs.contains { $0.intersects(t.frame) } }
            .max { $0.frame.minY < $1.frame.minY }
    }
    /// The named plate's page and box; nil while the plate is folded to its header (the keyboard leaves the grid
    /// too little room).
    func plate(_ name: String) -> (web: XCUIElement, box: XCUIElement)? {
        guard let t = title(name) else { return nil }
        return plates().first { $0.web.frame.minY > t.frame.midY && $0.web.frame.minY - t.frame.maxY < 40 && abs($0.web.frame.minX - t.frame.minX) < 60 }
    }
    func field(of name: String) -> XCUIElement? { plate(name).map { field($0.box) } }
    func boxHasKeyboard(_ name: String) -> Bool { field(of: name).map { hasFocus($0) } ?? false }
    /// The two chat plates' titles (DemoClient: kingfish's agent and the Review pane).
    let plateNames = ["claude", "Review"]
    /// The named plate is focused: its title is marked selected (only the focused plate's is; every plate has •••).
    func isFocused(_ name: String) -> Bool { title(name)?.isSelected ?? false }
    /// Where the keyboard is, for a failure's message.
    func focusReport(_ names: String...) -> String {
        let holder = app.descendants(matching: .any).matching(NSPredicate(format: "hasKeyboardFocus == true")).firstMatch
        let plates = names.map { n in "\(n): title \(title(n)?.frame ?? .zero) plate \(plate(n).map { "\($0.web.frame) box \($0.box.frame)" } ?? "-") has \(boxHasKeyboard(n))" }
        return plates.joined(separator: "; ") + "; holder \(holder.exists ? "\(holder.elementType.rawValue) '\(holder.identifier)' \(holder.frame)" : "-"); pages \(pages().map { $0.frame }); boxes \(app.descendants(matching: .any).matching(identifier: "composer.box").allElementsBoundByIndex.map { $0.frame })"
    }
    /// The keyboard's own dismiss key (`putKeyboardAway`).
    func hideKeyboard() {
        XCTAssertTrue(app.putKeyboardAway(), "the keyboard down: \(app.keyboards.firstMatch.frame)")
        sleep(1)
    }
    /// A tap on the title in the plate's header (it focuses the plate).
    func tapHeader(_ name: String) {
        guard let t = title(name) else { return XCTFail("\(name)'s header") }
        t.tap()
        sleep(1)
    }

    // MARK: -

    /// One chat plate (wide), then two: each with the native box and no composer in its page; typing and
    /// Send; the Tasks, Model and sub-agent sheets; only the focused plate's box holds the keyboard.
    func testChatPlatesHaveTheNativeBox() throws {
        guard env["YAHUI_CTL"] != nil else { return XCTFail("no control directory (YAHUI_CTL): the tasks are put into the page") }
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"

            // One plate, as wide as the window leaves it: the box under the page.
            open(dark: dark, two: false)
            var p = plates()
            XCTAssertEqual(p.count, 1, "a message box under the chat page")
            XCTAssertEqual(p[0].web.textViews.count, 0, "no composer in the page")
            XCTAssertGreaterThan(p[0].web.frame.width, 600, "a wide plate: \(p[0].web.frame)")
            shot("plate-wide-\(mode)")
            app.terminate()

            // Two chat plates (stacked beside the sidebar).
            open(dark: dark, two: true)
            XCTAssertTrue(waitFor(10) { self.plates().count == 2 }, "a box per chat plate: \(plates().count)")
            p = plates()
            for (i, x) in p.enumerated() {
                XCTAssertEqual(x.web.textViews.count, 0, "plate \(i): no composer in the page")
                XCTAssertGreaterThanOrEqual(x.box.frame.minY, x.web.frame.maxY - 1, "plate \(i): the box under the page")
            }
            shot("plate-stacked-\(mode)")

            // The focused plate's box: typing and Send; the message in that plate's transcript.
            let names = plateNames
            guard let a = names.first(where: { isFocused($0) }), names.contains(where: { !isFocused($0) }), let pa = plate(a) else {
                return XCTFail("one focused plate of two: \(names.map { isFocused($0) })")
            }
            let fa = field(pa.box), send = control("composer.send", pa.box)
            fa.tap()
            XCTAssertTrue(waitFor(5) { self.hasFocus(fa) }, "the focused plate's box takes the keyboard")
            let prompt = "Count the sealed segments \(dark ? "B" : "A")"
            fa.typeText(prompt)
            XCTAssertTrue(waitFor(3) { self.value(fa) == prompt }, "typed: \(value(fa))")
            XCTAssertTrue(send.isEnabled, "Send")
            send.tap()
            XCTAssertTrue(waitFor(15) { self.value(fa) != prompt }, "sent: the box empty (\(value(fa)))")
            XCTAssertTrue(pa.web.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", prompt)).firstMatch.waitForExistence(timeout: 10),
                          "the message in the plate's transcript")

            // Without the sidebar, the two side by side, each about half the window and laid out for that width
            // (within 600 pt on an 11-inch iPad, wider on a 13-inch). There both headers stay in sight with the
            // keyboard up (stacked, the grid keeps the focused plate's box above the keyboard and the other plate
            // can be out of the window).
            hideKeyboard()
            guard app.buttons["Hide Sidebar"].exists else { return XCTFail("Hide Sidebar") }
            app.buttons["Hide Sidebar"].tap()
            sleep(2)
            let q = plates()
            XCTAssertTrue(q.count == 2 && abs(q[0].web.frame.minY - q[1].web.frame.minY) < 4, "side by side: \(q.map { $0.web.frame })")
            checkLayoutFollowsWidth("side by side")
            shot("plate-narrow-\(mode)")
            guard let other = names.first(where: { !isFocused($0) }), let fOther = field(of: other) else {
                return XCTFail("the other plate's box: \(focusReport(a, names[0] == a ? names[1] : names[0]))")
            }
            // A tap in the other plate's box: that plate is focused and only its box holds the keyboard.
            fOther.tap()
            XCTAssertTrue(waitFor(5) { self.isFocused(other) && self.boxHasKeyboard(other) && !self.boxHasKeyboard(a) },
                          "the tapped plate's box holds the keyboard: \(focusReport(a, other))")
            // The focus moved back by the first plate's header while the keyboard is in use: the keyboard goes with
            // it, to that plate's box (Shell.keyboardFollowsFocus, ChatWebController.focusComposer); typing goes
            // there, and the box of the plate that lost focus lets the keyboard go.
            tapHeader(a)
            XCTAssertTrue(waitFor(5) { self.isFocused(a) && !self.isFocused(other) }, "the header's plate focused: \(focusReport(a, other))")
            XCTAssertTrue(waitFor(5) { self.boxHasKeyboard(a) && !self.boxHasKeyboard(other) }, "the keyboard follows the focus to that plate's box: \(focusReport(a, other))")
            app.typeText("second plate")
            XCTAssertTrue(waitFor(3) { self.field(of: a).map { self.value($0) } == "second plate" && !(self.field(of: other).map { self.value($0) } ?? "").contains("second plate") },
                          "typed into the focused plate's box")
            hideKeyboard()
            app.buttons["Show Sidebar"].tap()
            sleep(2)

            // The Tasks sheet from the focused plate's box (tasks put into its page).
            let apply = "(()=>{const ago=s=>new Date(Date.now()-s*1000).toISOString();"
                + "yahuiChat.apply({header:{live:{activity:{state:'idle'},requests:[],queue:[],schedules:[],settings:[],tasks:["
                + "{id:'t-serve',kind:'background_shell',state:'running',title:'npm run dev',started_at:ago(300)},"
                + "{id:'t-bench',kind:'background_shell',state:'running',title:'cargo bench',started_at:ago(90)},"
                + "{id:'t-lint',kind:'background_shell',state:'completed',title:'make lint',duration_ms:40000}"
                + "]}}});return 'ok'})()"
            XCTAssertTrue(waitFor(20) { self.page(apply) == "ok" }, "the made-up tasks in the focused plate's page")
            guard let ab = plate(a)?.box else { return XCTFail("\(a)'s box") }
            let tasks = control("composer.tasks", ab)
            XCTAssertTrue(waitFor(10) { tasks.exists && tasks.label.contains("2 running") }, "the tasks button: \(tasks.label)")
            tasks.tap()
            XCTAssertTrue(el("taskSheet.running").waitForExistence(timeout: 5), "the tasks sheet")
            sleep(1)
            shot("plate-tasks-\(mode)")
            el("taskSheet.close").tap()
            XCTAssertTrue(waitFor(5) { !self.el("taskSheet").exists }, "the tasks sheet closed")

            // The Model sheet.
            control("composer.models", ab).tap()
            XCTAssertTrue(el("modelSheet.row.opus").waitForExistence(timeout: 10), "the model sheet")
            sleep(1)
            shot("plate-model-\(mode)")
            el("modelSheet.close").tap()
            XCTAssertTrue(waitFor(5) { !self.el("modelSheet.close").exists }, "the model sheet closed")

            // The sub-agent sheet, as the page asks for it on touch (a sub-agent's Open): the window's sheet, on a
            // conversation the made-up fleet serves.
            let openChild = "(()=>{window.webkit.messageHandlers.yahui.postMessage({type:'openChild',conversationId:'demo-conversation-child',"
                + "title:'inventory',sheet:true,state:'running'});return 'ok'})()"
            XCTAssertTrue(waitFor(20) { self.page(openChild) == "ok" }, "the page's request")
            let title = el("subagentSheet.title")
            XCTAssertTrue(title.waitForExistence(timeout: 10), "the sub-agent sheet")
            XCTAssertEqual(title.label, "inventory")
            sleep(2)
            shot("plate-subagent-\(mode)")
            el("subagentSheet.done").tap()
            XCTAssertTrue(waitFor(5) { !self.el("subagentSheet.title").exists }, "Done closes it")
            app.terminate()
        }
    }
}
