import XCTest

// The software keyboard put away by what it offers, shared by the iPad flows. Docked, it has its own dismiss key (on
// the iPad the keyboard glyph at its bottom right; its label says hide or dismiss, or names the keyboard). Floating,
// it has none: a spread docks it again first (or, if that leaves it floating, its handle dragged to the screen's
// bottom edge), which also leaves the device's keyboard docked for the runs after. The key's label and type, or the
// keyboard's tree when it has no such key, go to the log.
extension XCUIApplication {
    /// A keyboard is up: its element drawn with some height (one put away can leave a zero-height element at the
    /// screen's foot).
    var keyboardShown: Bool {
        let kb = keyboards.firstMatch
        return kb.exists && kb.frame.height >= 1
    }

    /// The software keyboard is floating: drawn narrower than the window.
    var keyboardFloats: Bool {
        let kb = keyboards.firstMatch
        return kb.exists && kb.frame.height > 150 && kb.frame.width < windows.firstMatch.frame.width - 100
    }

    /// Docks a floating keyboard: its handle (under the keys, at the bottom of the keyboard's `inputView`) dragged to
    /// the screen's bottom edge, then a spread on it if it still floats.
    func dockKeyboard() {
        guard keyboardFloats else { return }
        let kb = keyboards.firstMatch.frame
        let holder = otherElements.matching(identifier: "inputView").firstMatch
        let bottom = holder.exists && holder.frame.maxY > kb.maxY + 20 ? holder.frame.maxY : kb.maxY + 40
        // The screen as laid out (the window's own frame is the portrait one).
        let screen = windows.firstMatch.children(matching: .other).firstMatch.frame
        let origin = windows.firstMatch.coordinate(withNormalizedOffset: .zero)
        let at = { (p: CGPoint) in origin.withOffset(CGVector(dx: p.x - self.windows.firstMatch.frame.minX, dy: p.y - self.windows.firstMatch.frame.minY)) }
        let handle = at(CGPoint(x: kb.midX, y: bottom - 12))
        handle.press(forDuration: 0.4, thenDragTo: at(CGPoint(x: screen.midX, y: screen.maxY - 4)), withVelocity: 800, thenHoldForDuration: 0.2)
        sleep(2)
        if keyboardFloats {
            print("KeyboardAway: still floating after the handle's drag: \(keyboards.firstMatch.frame) in \(screen)")
            keyboards.firstMatch.pinch(withScale: 3, velocity: 2)
            sleep(2)
        }
    }

    /// The docked keyboard's dismiss key: a key or button whose label says hide or dismiss, else the one furthest to
    /// the bottom right whose label names the keyboard (not the next keyboard's key).
    var keyboardDismissKey: XCUIElement? {
        let keys = keyboards.firstMatch.descendants(matching: .any)
            .matching(NSPredicate(format: "elementType == %@ OR elementType == %@", NSNumber(value: XCUIElement.ElementType.key.rawValue),
                                  NSNumber(value: XCUIElement.ElementType.button.rawValue)))
        let says = keys.matching(NSPredicate(format: "label CONTAINS[c] 'hide' OR label CONTAINS[c] 'dismiss'")).firstMatch
        if says.exists { return says }
        let named = keys.matching(NSPredicate(format: "label CONTAINS[c] 'keyboard' AND NOT (label CONTAINS[c] 'next')"))
            .allElementsBoundByIndex.filter { !$0.frame.isEmpty }
        return named.max { a, b in a.frame.maxY + a.frame.maxX < b.frame.maxY + b.frame.maxX }
    }

    /// Puts the keyboard away by its dismiss key, docking it first if it floats. False when no keyboard went: what
    /// it showed is in the log.
    @discardableResult
    func putKeyboardAway() -> Bool {
        guard keyboardShown else { return true }
        dockKeyboard()
        guard let key = keyboardDismissKey else {
            print("KeyboardAway: no dismiss key in \(keyboards.firstMatch.frame): \(keyboards.firstMatch.debugDescription)")
            return false
        }
        print("KeyboardAway: tapped '\(key.label)' (\(key.elementType.rawValue)) at \(key.frame) of \(keyboards.firstMatch.frame)")
        key.tap()
        let end = Date().addingTimeInterval(5)
        while Date() < end {
            if !keyboardShown { return true }
            RunLoop.current.run(until: Date().addingTimeInterval(0.2))
        }
        print("KeyboardAway: still up after the key: \(keyboards.firstMatch.debugDescription)")
        return false
    }
}
