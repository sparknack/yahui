import XCTest

// Settings › Appearance › Show input only in focused pane on the iPad's ZeroKit chat plates.

extension PadZeroKitChatTests {
    /// Settings › Appearance › Show input only in focused pane switched on.
    func showInputOnlyInFocusedPane() {
        wait(el("sidebar.settings"), 10, "the sidebar's Settings").tap()
        wait(el("settings.appearance"), 10, "Settings › Appearance").tap()
        let toggle = el("settings.showInputOnlyInFocusedPane")
        for _ in 0..<6 where !(toggle.exists && toggle.isHittable) {
            app.swipeUp()
            RunLoop.current.run(until: Date().addingTimeInterval(0.5))
        }
        XCTAssertTrue(toggle.exists && toggle.isHittable, "the setting in Appearance")
        let control = toggle.switches.firstMatch.exists ? toggle.switches.firstMatch : toggle
        control.tap()
        XCTAssertTrue(waitFor(5) { (toggle.value as? String) == "1" }, "the setting on: \(String(describing: toggle.value))")
        el("settings.done").tap()
        XCTAssertTrue(waitFor(5) { !self.el("settings.done").exists }, "Settings closed")
    }

    /// No message box over the chat, where it rests or lifted by the keyboard.
    func noBox(_ chat: XCUIElement) -> Bool { box(chat) == nil && liftedBox(chat) == nil }

    /// A tap on a chat's conversation: midway between its top and its box's top, or its bottom without a box; a
    /// docked keyboard lies over the chat's bottom (the chat keeps its frame), so no lower than the keyboard's top.
    func tapConversation(_ chat: XCUIElement) {
        var bottom = (box(chat) ?? liftedBox(chat))?.frame.minY ?? chat.frame.maxY
        let kb = app.keyboards.firstMatch
        if kb.exists, kb.frame.height > 150 { bottom = min(bottom, kb.frame.minY) }
        chat.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: chat.frame.width / 2, dy: (bottom - chat.frame.minY) / 2)).tap()
    }

    /// Two plates side by side with the setting on: only the focused plate has its box, the other's conversation
    /// takes the room; a tap in the other plate's conversation moves the box there at once, the keyboard not raised
    /// in it; a draft typed in a box is there again when its plate is focused again; a plate maximized has its box.
    func testOnlyTheFocusedPlateShowsItsBox() throws {
        open(dark: false, plates: 2)
        XCTAssertTrue(chats().count == 2 && chats().allSatisfy { box($0) != nil }, "the setting off: a box on each plate")
        showInputOnlyInFocusedPane()
        if app.buttons["Hide Sidebar"].exists { app.buttons["Hide Sidebar"].tap(); sleep(2) }
        let two = chats()
        XCTAssertTrue(two.count == 2 && abs(two[0].frame.minY - two[1].frame.minY) < 4, "side by side: \(two.map { $0.frame })")
        guard let a = names.prefix(2).first(where: { isFocused($0) }), let b = names.prefix(2).first(where: { !isFocused($0) }),
              let ca = chat(a), let cb = chat(b) else {
            return XCTFail("one focused plate of two: \(names.prefix(2).map { isFocused($0) })")
        }
        let shown = waitFor(5) { self.box(ca) != nil && self.noBox(cb) }
        shot("zk-focused-input-two-plates-light")
        XCTAssertTrue(shown, "\(a) focused: its box only: \(a) \(box(ca)?.frame ?? .null), \(b) \(box(cb)?.frame ?? .null)")
        XCTAssertTrue(waitFor(5) { (self.number(ca, "insetBottom") ?? 0) - (self.number(cb, "insetBottom") ?? 999) > 60 },
                      "\(b)'s conversation takes the box's room: insets \(b) \(reading(cb, "insetBottom") ?? "-"), \(a) \(reading(ca, "insetBottom") ?? "-")")

        // A tap in the other plate's conversation: the box moves there, the keyboard stays down.
        tapConversation(cb)
        XCTAssertTrue(waitFor(5) { self.isFocused(b) && self.box(cb) != nil && self.noBox(ca) }, "the box moves to \(b)")
        XCTAssertFalse(keyboardUp, "the tap raised no keyboard")
        shot("zk-focused-input-moved-light")

        // A draft typed in b's box is kept while it is hidden.
        guard let fb = field(cb) else { return XCTFail("\(b)'s field") }
        fb.tap()
        XCTAssertTrue(waitFor(5) { self.hasFocus(fb) }, "\(b)'s box takes the keyboard")
        fb.typeText("Keep this draft")
        XCTAssertTrue(waitFor(3) { (self.field(cb)?.value as? String) == "Keep this draft" }, "typed")
        // A tap in a's conversation with the keyboard in b's box: a's box comes, the keyboard does not go into it.
        tapConversation(ca)
        let back = waitFor(5) { self.isFocused(a) && (self.box(ca) ?? self.liftedBox(ca)) != nil && self.noBox(cb) }
        if !back { shot("zk-focused-input-back-failed") }
        let boxes = app.descendants(matching: .any).matching(identifier: "composer.box").allElementsBoundByIndex.map { $0.frame }
        XCTAssertTrue(back, "the box moves back to \(a): \(a) focused \(isFocused(a)), chats \(chats().map { $0.frame }), boxes \(boxes), keyboard \(app.keyboards.firstMatch.frame)")
        XCTAssertFalse(waitFor(2) { self.boxHasKeyboard(ca) }, "the keyboard does not jump into \(a)'s box")
        print("PadZeroKitChatTests focused-input keyboard after the tap: up=\(keyboardUp) a=\(boxHasKeyboard(ca))")
        shot("zk-focused-input-back-light")
        tapConversation(cb)
        XCTAssertTrue(waitFor(5) { self.isFocused(b) && self.box(cb) != nil && self.noBox(ca) }, "the box at \(b) again")
        XCTAssertEqual(field(cb)?.value as? String, "Keep this draft", "the draft kept while the box was hidden")

        // b maximized: one plate shown, its box there.
        title(b)?.doubleTap()
        XCTAssertTrue(waitFor(5) { self.chats().count == 1 }, "\(b) maximized: \(chats().map { $0.frame })")
        XCTAssertTrue(waitFor(5) { self.chats().first.map { self.box($0) != nil } ?? false }, "the maximized plate's box")
        shot("zk-focused-input-maximized-light")
    }
}
