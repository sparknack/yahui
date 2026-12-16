import UIKit
import XCTest

// Audio and video on the iPhone, against the test stack as PhoneFlowTests, after its pairing (test1Pair):
// the workspace chat-agents, whose folder holds media/ (ios_stack.py setup; a video without a sound track, so
// nothing is heard). A copy of the rich answer's file link pointing at the video opens the file sheet with the
// player playing (1); Done stops it, and so does a swipe down (2); the player's full-screen button shows the
// system's full-screen player, the one place the app turns to landscape, and back from it the sheet is still
// there, upright (3).
// The players are read through the control directory (YAHUI_CTL, the debug build's bridge): a new word in
// `media.req`, answered in `media.out` (each viewer's player, whether the full-screen player is up, the
// orientations the app allows, the key window's size).

final class PhoneMediaTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        try XCTSkipIf(env["YAHUI_CTL"] == nil, "no control directory (YAHUI_CTL)")
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
        app = XCUIApplication()
        app.launchEnvironment["YAHUI_CTL"] = env["YAHUI_CTL"]
        app.launch()
    }

    override func tearDown() {
        XCUIDevice.shared.orientation = .portrait
        super.tearDown()
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    func waitFor(_ t: TimeInterval = 15, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }

    func at(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }

    func ctl(_ name: String, _ content: String) {
        guard let dir = env["YAHUI_CTL"] else { return }
        FileManager.default.createFile(atPath: dir + "/" + name, contents: Data(content.utf8))
    }

    /// A file's identity and time (a file replaced has another; none: "-").
    func stamp(_ path: String) -> String {
        guard let a = try? FileManager.default.attributesOfItem(atPath: path) else { return "-" }
        return "\(a[.systemFileNumber] ?? "") \((a[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0)"
    }

    /// A script in the shown chat page; its result as text (the bridge's answer replaces `eval.out`).
    func page(_ js: String, _ t: TimeInterval = 10) -> String? {
        guard let dir = env["YAHUI_CTL"] else { return nil }
        let out = dir + "/eval.out"
        let before = stamp(out)
        ctl("eval.js", js)
        guard waitFor(t, { let s = self.stamp(out); return s != before && s != "-" }) else { return nil }
        return try? String(contentsOfFile: out, encoding: .utf8)
    }

    /// The players as the app has them (`media.out` for a new word in `media.req`).
    func media() -> [String: Any] {
        guard let dir = env["YAHUI_CTL"] else { return [:] }
        let word = UUID().uuidString
        ctl("media.req", word)
        var out: [String: Any] = [:]
        _ = waitFor(5) {
            guard let d = FileManager.default.contents(atPath: dir + "/media.out"),
                  let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any], o["asked"] as? String == word else { return false }
            out = o
            return true
        }
        return out
    }

    /// The viewer that shows a player, and its player's frame on the screen (points from the window's top left).
    func player() -> (info: [String: Any], frame: CGRect)? {
        guard let v = (media()["viewers"] as? [[String: Any]])?.first(where: { $0["shown"] is String }) else { return nil }
        let o = ((v["host"] as? [String: Any])?["overlay"] as? [Double]) ?? []
        return (v, o.count == 4 ? CGRect(x: o[0], y: o[1], width: o[2], height: o[3]) : .null)
    }

    func playing() -> Bool {
        guard let p = player()?.info else { return false }
        return (p["rate"] as? Double ?? 0) > 0 && (p["time"] as? Double ?? 0) > 0.3
    }

    /// The rich tab of chat-agents with its chat shown (as PhoneFlowTests: openChatWorkspace, select(tab:)).
    func openRichChat() throws -> XCUIElement {
        XCTAssertFalse(el("home.pair").waitForExistence(timeout: 3), "the app paired with the stack first (PhoneFlowTests/test1Pair)")
        let capsule = el("pane.tabCapsule")
        if capsule.exists, !["rich", "long", "empty"].contains(capsule.value as? String ?? "") { el("pane.back").tap() }
        if !capsule.waitForExistence(timeout: 2) {
            let row = el("home.row.chat-agents")
            app.showHomeTab("Machines")
            var swipes = 0
            XCTAssertTrue(waitFor(40) {
                if row.exists { return true }
                if swipes < 6, self.app.onHome { self.app.swipeUp(); swipes += 1 }
                return false
            }, "the chat-agents workspace on Home")
            row.tap()
            XCTAssertTrue(capsule.waitForExistence(timeout: 10), "the tab capsule")
        }
        if capsule.value as? String != "rich" {
            capsule.tap()
            let item = el("tablist.rich")
            XCTAssertTrue(item.waitForExistence(timeout: 5), "the rich tab in the tab list")
            item.tap()
            XCTAssertTrue(waitFor { capsule.value as? String == "rich" }, "the rich tab shown")
        }
        let web = app.webViews.firstMatch
        // A test that left the rich tab on its shell: its Claude pane through the pane switcher.
        if !web.waitForExistence(timeout: 3), el("terminal.surface").exists {
            if !el("pane.menu.switchPane").exists { el("pane.map").tap() }
            let item = el("pane.menu.switchPane")
            XCTAssertTrue(item.waitForExistence(timeout: 5), "Switch Pane… in the pane menu")
            item.tap()
            let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
            try XCTUnwrap(tiles.allElementsBoundByIndex.first(where: { $0.label.contains("Claude") }), "the Claude pane in the switcher").tap()
        }
        XCTAssertTrue(web.waitForExistence(timeout: 15), "the rich tab's chat")
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 }, "the chat's messages")
        return web
    }

    /// Native points per unit of the page's boxes in `web` (PhoneFlowTests.pagePoints).
    func pagePoints(_ web: XCUIElement) -> Double {
        guard let s = page("(()=>{const p=document.createElement('div');p.style.cssText='position:absolute;visibility:hidden;left:0;top:0;width:100px;height:100px';"
                           + "document.body.appendChild(p);const m=p.getBoundingClientRect().height/100;p.remove();"
                           + "return JSON.stringify({zf:(parseFloat(document.documentElement.style.zoom)||1)/(m||1),iw:innerWidth})})()"),
              let o = try? JSONSerialization.jsonObject(with: Data(s.utf8)) as? [String: Any],
              let zf = o["zf"] as? Double, let iw = o["iw"] as? Double, iw > 0 else { return 1 }
        return Double(web.frame.width) / iw * zf
    }

    /// The rich answer's link to src/main.rs, copied beside it pointing at `path`, tapped where the page draws it.
    /// Returns where it tapped, for the messages of the steps after it.
    @discardableResult
    func tapLink(to path: String, in web: XCUIElement) -> String {
        let link = "a[data-link=\"src/main.rs#L12\"]"
        let found = "document.querySelector('a[data-link=\"src/main.rs#L12\"]') ? 'y' : 'n'"
        if page(found) != "y", let s = page("yahuiChat.rowKeys('answer')"), let keys = try? JSONSerialization.jsonObject(with: Data(s.utf8)) as? [String] {
            for k in keys {
                _ = page("yahuiChat.reveal(\(String(data: try! JSONEncoder().encode(k), encoding: .utf8)!)); 'ok'")
                RunLoop.current.run(until: Date().addingTimeInterval(0.4))
                if page(found) == "y" { break }
            }
        }
        let p = String(data: try! JSONEncoder().encode(path), encoding: .utf8)!
        let made = page("(()=>{const a=document.querySelector('\(link.replacingOccurrences(of: "\"", with: "\\\""))');if(!a)return 'n';"
                        + "let o=document.getElementById('media-link');if(!o){o=a.cloneNode(true);o.id='media-link';a.after(o);}"
                        + "o.textContent=' '+\(p)+' ';o.dataset.link=\(p);o.dataset.path=\(p);o.scrollIntoView({block:'center'});return 'y'})()")
        XCTAssertEqual(made, "y", "the link copied on the page")
        RunLoop.current.run(until: Date().addingTimeInterval(0.5))
        // Where the copy's text is drawn: its widest line box. A link the line wraps has a box per line, and the middle
        // of the one box around them all (`yahuiChat.frames`) can lie between the lines, on neither. `on`: the page's
        // element at the box's middle is the copy.
        guard let s = page("(()=>{const o=document.getElementById('media-link');const rs=o?[...o.getClientRects()]:[];if(!rs.length)return '';"
                           + "const r=rs.reduce((a,b)=>b.width>a.width?b:a);const e=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);"
                           + "return JSON.stringify({x:r.x,y:r.y,w:r.width,h:r.height,lines:rs.length,on:!!(e&&e.closest('#media-link'))})})()"),
              let f = try? JSONSerialization.jsonObject(with: Data(s.utf8)) as? [String: Any],
              let x = f["x"] as? Double, let y = f["y"] as? Double, let w = f["w"] as? Double, let h = f["h"] as? Double, w > 0, h > 0 else {
            XCTFail("the copied link's box on the page")
            return "no box"
        }
        let k = pagePoints(web)
        let px = Double(web.frame.minX) + (x + w / 2) * k, py = Double(web.frame.minY) + (y + h / 2) * k
        at(CGFloat(px), CGFloat(py)).tap()
        return "tapped (\(px), \(py)) on the copy's line box \(f)"
    }

    /// The sheet with the video, its player playing.
    func openVideo() throws -> XCUIElement {
        let web = try openRichChat()
        let tapped = tapLink(to: "media/clip.mp4", in: web)
        let sheet = app.navigationBars["clip.mp4"]
        XCTAssertTrue(sheet.waitForExistence(timeout: 15), "the file sheet with the video's name (\(tapped))")
        XCTAssertTrue(waitFor(30) { self.playing() }, "the player playing: \(media())")
        return sheet
    }

    /// AVKit's button whose label has one of `words`, over `area` (a tap on the picture shows the controls).
    func playerButton(_ words: [String], over area: CGRect) -> XCUIElement? {
        for _ in 0..<4 {
            for w in words {
                let found = app.buttons.matching(NSPredicate(format: "label CONTAINS[c] %@", w)).allElementsBoundByIndex
                    .first(where: { $0.isHittable && area.insetBy(dx: -2, dy: -2).contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY)) })
                if let found { return found }
            }
            at(area.midX, area.minY + area.height * 0.3).tap()
            sleep(1)
        }
        return nil
    }

    // media-phone-1: a chat link to a video opens the sheet with the player playing, under the sheet's title bar,
    // inside the viewer.
    func test1VideoLinkOpensTheSheetPlaying() throws {
        let sheet = try openVideo()
        let viewer = app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch
        XCTAssertTrue(viewer.waitForExistence(timeout: 10), "the viewer in the sheet")
        let p = try XCTUnwrap(player(), "a player")
        XCTAssertFalse(p.frame.isNull || p.frame.isEmpty, "the player has a frame: \(p.info)")
        XCTAssertGreaterThanOrEqual(p.frame.minY, sheet.frame.maxY - 1, "under the title bar: \(p.frame) \(sheet.frame)")
        XCTAssertTrue(viewer.frame.insetBy(dx: -1, dy: -1).contains(p.frame), "over the viewer: \(p.frame) \(viewer.frame)")
        shot("media-phone-1-playing")
        el("fileSheet.close").tap()
    }

    // media-phone-2: Done closes the sheet and stops the player; the same video opened again plays; a swipe down
    // closes and stops it too.
    func test2DoneAndSwipeDownStopIt() throws {
        var sheet = try openVideo()
        el("fileSheet.close").tap()
        XCTAssertTrue(waitFor(5) { !sheet.exists }, "Done closes the sheet")
        XCTAssertTrue(waitFor(5) { self.player() == nil }, "no player after Done: \(media())")
        // The same file again: the viewer reads it anew and it plays.
        sheet = try openVideo()
        // A swipe down as a person makes it: from the sheet's title bar to the bottom of the screen.
        let bar = sheet.frame
        at(bar.midX, bar.midY).press(forDuration: 0.05, thenDragTo: at(bar.midX, app.windows.firstMatch.frame.maxY - 10),
                                     withVelocity: .fast, thenHoldForDuration: 0)
        XCTAssertTrue(waitFor(5) { !sheet.exists }, "a swipe down closes the sheet")
        XCTAssertTrue(waitFor(5) { self.player() == nil }, "no player after the swipe: \(media())")
        shot("media-phone-2-closed")
    }

    // media-phone-3: the full-screen button: the system's full-screen player, landscape allowed only while it is
    // up; back from it in landscape the app is upright again and the sheet still shows the player.
    func test3FullScreen() throws {
        let sheet = try openVideo()
        let inline = try XCTUnwrap(player()?.frame, "the inline player")
        XCTAssertEqual((media()["orientations"] as? Int) ?? -1, Int(UIInterfaceOrientationMask.portrait.rawValue), "portrait only before")
        try XCTUnwrap(playerButton(["full screen"], over: inline), "AVKit's full-screen button").tap()
        XCTAssertTrue(waitFor(10) { self.media()["full_screen_up"] as? Bool == true }, "the full-screen player is up")
        XCTAssertEqual((media()["orientations"] as? Int) ?? -1, Int(UIInterfaceOrientationMask.allButUpsideDown.rawValue),
                       "landscape allowed while it is up")
        XCUIDevice.shared.orientation = .landscapeLeft
        func size() -> [Double] { (media()["window"] as? [Double]) ?? [] }
        XCTAssertTrue(waitFor(10) { let s = size(); return s.count == 2 && s[0] > s[1] }, "the app turned to landscape: \(size())")
        shot("media-phone-3-full-screen")
        let screen = app.windows.firstMatch.frame
        if let exit = playerButton(["exit full screen", "done", "close"], over: screen) { exit.tap() } else { app.swipeDown(velocity: .fast) }
        XCTAssertTrue(waitFor(10) { self.media()["full_screen_up"] as? Bool == false }, "the full-screen player is gone")
        XCTAssertTrue(waitFor(10) { let s = size(); return s.count == 2 && s[0] < s[1] }, "upright again: \(size())")
        XCTAssertEqual((media()["orientations"] as? Int) ?? -1, Int(UIInterfaceOrientationMask.portrait.rawValue), "portrait only again")
        XCTAssertTrue(sheet.waitForExistence(timeout: 5), "the sheet is still there")
        XCTAssertNotNil(player(), "with its player: \(media())")
        shot("media-phone-3-back")
        XCUIDevice.shared.orientation = .portrait
        el("fileSheet.close").tap()
    }
}
