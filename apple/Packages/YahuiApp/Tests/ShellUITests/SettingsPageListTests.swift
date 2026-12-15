#if os(macOS)
import AppKit
import SwiftUI
import Testing
@testable import ShellUI

/// Settings' page list on the Mac: ↑ / ↓ step through the pages once a click on a page gave the list the
/// keyboard, in the first opening of Settings and in every one after (its window and views are kept between
/// openings; there SwiftUI's focus never reached the list and ↓ did nothing). The list's keys are an AppKit
/// key view behind it (`SettingsPageListKeys`), which each click on a page makes the first responder.
@Suite("Settings page list") @MainActor
struct SettingsPageListTests {
    typealias Page = SettingsView.Page

    @Test func arrowsStepThroughThePagesAndStopAtTheEnds() {
        let all = Page.shown
        #expect(SettingsView.page(nil, steppedBy: 1) == all[1], "nothing chosen yet: from the first page")
        #expect(SettingsView.page(.appearance, steppedBy: -1) == .appearance)
        #expect(SettingsView.page(.machines, steppedBy: 1) == .devices)
        #expect(SettingsView.page(.devices, steppedBy: -1) == .machines)
        #expect(SettingsView.page(all.last, steppedBy: 1) == all.last)
    }

    /// What comes after the key view: the keys it does not take.
    final class Sink: NSResponder {
        var keys: [UInt16] = []
        override func keyDown(with event: NSEvent) { keys.append(event.keyCode) }
    }

    private func arrow(_ up: Bool, _ modifiers: NSEvent.ModifierFlags = []) -> NSEvent {
        let c = String(UnicodeScalar(UInt32(up ? NSUpArrowFunctionKey : NSDownArrowFunctionKey))!)
        // A keyboard's arrow key carries the function and numeric pad flags.
        return NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: modifiers.union([.function, .numericPad]),
                                timestamp: 0, windowNumber: 0, context: nil, characters: c, charactersIgnoringModifiers: c,
                                isARepeat: false, keyCode: up ? 126 : 125)!
    }

    @Test func plainArrowsStepModifiedArrowsAndOtherKeysGoOn() {
        let view = SettingsPageListKeys.KeyView()
        let sink = Sink()
        view.nextResponder = sink
        var steps: [Int] = []
        view.step = { steps.append($0) }
        view.keyDown(with: arrow(false))
        view.keyDown(with: arrow(true))
        #expect(steps == [1, -1])
        for m: NSEvent.ModifierFlags in [.command, .option, .control, .shift] {
            view.keyDown(with: arrow(false, m))
            view.keyDown(with: arrow(true, m))
        }
        let a = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil,
                                 characters: "a", charactersIgnoringModifiers: "a", isARepeat: false, keyCode: 0)!
        view.keyDown(with: a)
        #expect(steps == [1, -1], "⌘, ⌥, ⌃ or ⇧ with an arrow, or another key: no step")
        #expect(sink.keys.count == 9, "and the key goes on")
        #expect(view.hitTest(.zero) == nil, "clicks reach the rows")
    }

    /// The window in front (a test process has no key window of its own).
    final class KeyWindow: NSWindow { override var isKeyWindow: Bool { true } }

    private func keys(_ claims: Int) -> SettingsPageListKeys { SettingsPageListKeys(claims: claims) { _ in } }

    /// A click on a page (one more claim) makes the key view the first responder, also in a window closed and
    /// shown again with its views kept.
    @Test func eachClaimGivesTheKeyViewTheKeyboardAlsoInAWindowShownAgain() async {
        let w = KeyWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 200), styleMask: [.titled, .closable], backing: .buffered, defer: false)
        w.isReleasedWhenClosed = false
        let host = NSHostingView(rootView: keys(0))
        w.contentView = host
        w.orderFront(nil)
        try? await Task.sleep(for: .milliseconds(200))
        #expect(!(w.firstResponder is SettingsPageListKeys.KeyView), "no claim yet: the list does not take the keyboard")

        host.rootView = keys(1)
        try? await Task.sleep(for: .milliseconds(200))
        #expect(w.firstResponder is SettingsPageListKeys.KeyView)

        w.close()
        w.makeFirstResponder(nil)
        w.orderFront(nil)
        try? await Task.sleep(for: .milliseconds(200))
        host.rootView = keys(2)
        try? await Task.sleep(for: .milliseconds(200))
        #expect(w.firstResponder is SettingsPageListKeys.KeyView, "the window shown again")
        w.close()
    }
}
#endif
