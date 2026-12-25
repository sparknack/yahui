import Foundation
import Testing
@testable import AppState

// iPad: the keyboard follows the focused pane (a shortcut, a split, Back / Forward, a pane picked in a
// list), never raising the software keyboard by itself; the keyboard's form read from its frame; the
// plates over a docked keyboard: the focused one in view, the others' headers where there is room.
@MainActor @Suite(.serialized) struct KeyboardFollowTests {
    let t0 = Date(timeIntervalSince1970: 2_000_000)

    @Test func theFocusedPaneTakesItFromNothingOnlyWithAHardwareKeyboard() {
        // Another pane's view holds it: the keyboard is in use and goes with the focus, software or hardware.
        #expect(KeyboardHandoff.focusedPaneTakes(from: .otherPane, hardwareKeyboard: false))
        #expect(KeyboardHandoff.focusedPaneTakes(from: .otherPane, hardwareKeyboard: true))
        // Nothing holds it: taking it would raise the software keyboard by itself.
        #expect(!KeyboardHandoff.focusedPaneTakes(from: .nothing, hardwareKeyboard: false))
        #expect(!KeyboardHandoff.focusedPaneTakes(from: .nothing, hardwareKeyboard: false, explicit: true))
        #expect(KeyboardHandoff.focusedPaneTakes(from: .nothing, hardwareKeyboard: true))
        // A text field or the sidebar: only when the user moved the focus there on purpose.
        #expect(!KeyboardHandoff.focusedPaneTakes(from: .elsewhere, hardwareKeyboard: true))
        #expect(KeyboardHandoff.focusedPaneTakes(from: .elsewhere, hardwareKeyboard: false, explicit: true))
        #expect(!KeyboardHandoff.focusedPaneTakes(from: .thisPane, hardwareKeyboard: true, explicit: true))
        // The Mac's rule is unchanged (a hardware keyboard always).
        #expect(KeyboardHandoff.focusedPaneTakes(from: .nothing))
        #expect(!KeyboardHandoff.focusedPaneTakes(from: .elsewhere))
    }

    @Test func aBoxThatLetsTheKeyboardGoLeavesTheChatThatTookIt() {
        KeyboardHandoff.reset()
        // Two chat plates' boxes: the second takes the keyboard, and the first one's letting go is seen after it.
        KeyboardHandoff.chatFocus("m/a", true, now: t0)
        KeyboardHandoff.chatFocus("m/b", true, now: t0)
        KeyboardHandoff.chatFocus("m/a", false, now: t0)
        #expect(KeyboardHandoff.chat?.id == "m/b" && KeyboardHandoff.chat?.held == true)
        // Its own letting go clears it.
        KeyboardHandoff.chatFocus("m/b", false, now: t0)
        #expect(KeyboardHandoff.chat?.held == false)
        KeyboardHandoff.reset()
    }

    @Test func aPaneViewThatLeftHoldingTheKeyboardCountsForAMoment() {
        KeyboardHandoff.reset()
        #expect(KeyboardHandoff.holderOfNothing(left: KeyboardHandoff.paneViewLeft, now: t0) == .nothing)
        // The tab switched away with the keyboard in its terminal: the new tab's focused pane takes it up again.
        KeyboardHandoff.paneViewLeftHolding(now: t0)
        #expect(KeyboardHandoff.holderOfNothing(left: KeyboardHandoff.paneViewLeft, now: t0.addingTimeInterval(0.3)) == .otherPane)
        #expect(KeyboardHandoff.focusedPaneTakes(from: .otherPane, hardwareKeyboard: false))
        // Long after, nothing: the software keyboard stays down.
        #expect(KeyboardHandoff.holderOfNothing(left: KeyboardHandoff.paneViewLeft, now: t0.addingTimeInterval(5)) == .nothing)
        KeyboardHandoff.reset()
    }

    @Test func aPassingPanelPassesAPanesKeyboardOnToTheFocusedPane() {
        KeyboardHandoff.reset()
        #expect(!KeyboardHandoff.paneHolds)
        KeyboardHandoff.terminalFocus("t1", true, now: t0)
        #expect(KeyboardHandoff.paneHolds, "a terminal holds it")
        KeyboardHandoff.chatFocus("machine-a/p2", true, now: t0)
        #expect(KeyboardHandoff.paneHolds, "a chat page holds it")
        // The tab overview took it: no pane's view holds it while the overview is up.
        KeyboardHandoff.chatFocus("machine-a/p2", false, now: t0)
        #expect(!KeyboardHandoff.paneHolds)
        // The overview lets it go (a pane picked there or not): the focused pane's view takes it, and is told to.
        final class Count: @unchecked Sendable { var n = 0 }
        let told = Count()
        let o = NotificationCenter.default.addObserver(forName: KeyboardHandoff.passedOn, object: nil, queue: nil) { _ in told.n += 1 }
        defer { NotificationCenter.default.removeObserver(o) }
        KeyboardHandoff.passOn(now: t0.addingTimeInterval(8))
        #expect(told.n == 1)
        #expect(KeyboardHandoff.holderOfNothing(left: KeyboardHandoff.paneViewLeft, now: t0.addingTimeInterval(8.2)) == .otherPane)
        #expect(KeyboardHandoff.focusedPaneTakes(from: .otherPane, hardwareKeyboard: false))
        KeyboardHandoff.reset()
    }

    /// A focus moved by a tap in the pane's own content is told apart from any other move: the view under the tap
    /// took the keyboard or put it away, and the keyboard does not follow that move (a tap on the other chat plate's
    /// conversation put the keyboard away, and the focus that came with it gave the keyboard to that plate's box).
    @Test func aFocusMovedByATapInThePaneIsToldApart() {
        let w = WindowState(id: "focus-moves", storage: MemoryStorage())
        let start = w.lastFocusMove.number
        w.focusPane("a", in: "t1")
        #expect(w.lastFocusMove == .init(number: start + 1, inPane: false), "moved by a key, a header or a list")
        w.focusPane("b", in: "t1", inPane: true)
        #expect(w.lastFocusMove == .init(number: start + 2, inPane: true), "moved by a tap in the pane")
        w.focusPane("b", in: "t1")
        #expect(w.lastFocusMove.number == start + 2, "the focused pane again: no move")
        w.focusPane("a", in: "t1")
        #expect(w.lastFocusMove == .init(number: start + 3, inPane: false), "each move says how it came")
    }

    // MARK: - The keyboard's form

    /// An 11-inch iPad in landscape.
    let w = 1210.0, h = 834.0
    func form(_ x: Double, _ y: Double, _ width: Double, _ height: Double) -> KeyboardForm {
        KeyboardForm.of(frame: PaneGeometry.Rect(x: x, y: y, width: width, height: height), screenWidth: w, screenHeight: h, accessory: 48)
    }

    @Test func theFormComesFromTheFrame() {
        #expect(KeyboardForm.of(frame: nil, screenWidth: w, screenHeight: h, accessory: 48) == .hidden)
        #expect(form(0, h, w, 400) == .hidden, "below the screen: going away")
        #expect(form(0, 0, 0, 0) == .hidden)
        #expect(form(0, h - 476, w, 476) == .docked)
        #expect(form(0, h - 48, w, 48) == .hardware, "the key bar alone")
        #expect(form(0, h - 100, w, 100) == .hardware, "the key bar and the system's bar")
        #expect(form(420, 380, 320, 260) == .floating)
        #expect(form(0, 200, w, 300) == .split, "across the screen, above its bottom edge")
        #expect(form(0, h - 476, w, 476).atBottom && form(0, h - 48, w, 48).atBottom)
        #expect(!form(420, 380, 320, 260).atBottom && form(420, 380, 320, 260).up)
    }

    @Test func aHardwareKeyboardIsKnownFromTheKeyBarAlone() {
        #expect(KeyboardForm.hardware.hardwareKeyboard(was: false))
        #expect(!KeyboardForm.docked.hardwareKeyboard(was: true))
        #expect(!KeyboardForm.floating.hardwareKeyboard(was: true))
        // A keyboard going away says nothing new.
        #expect(KeyboardForm.hidden.hardwareKeyboard(was: true))
        #expect(!KeyboardForm.hidden.hardwareKeyboard(was: false))
    }

    // MARK: - The plates over a docked keyboard

    /// Two plates stacked in a 727 pt grid, the keyboard's top at 266 (gap 8: room down to 258, header 44):
    /// the focused plate in view above the keyboard, the other one's header too, whichever is focused, and
    /// nothing above the grid's top. (Before: the plates moved up together, the upper one out of the grid,
    /// or the lower one left under the keyboard.)
    @Test func stackedPlatesKeepTheOthersHeaderAboveTheKeyboard() {
        let plates = [PaneGeometry.Plate(id: "top", rect: .init(x: 0, y: 0, width: 1194, height: 359)),
                      PaneGeometry.Plate(id: "bottom", rect: .init(x: 0, y: 367, width: 1194, height: 360))]
        let lower = TouchLayout.keyboardPlates(plates, focused: "bottom", keyboardTop: 266, gap: 8, header: 44)
        #expect(lower["top"] == .init(y: 0, height: 44, clipTop: 315, hidden: false), "the upper plate's header at the grid's top")
        #expect(lower["bottom"] == .init(y: 52, height: 206, clipTop: 154, hidden: false), "the focused plate under it, down to the room's foot")
        let upper = TouchLayout.keyboardPlates(plates, focused: "top", keyboardTop: 266, gap: 8, header: 44)
        #expect(upper["top"] == .init(y: 0, height: 206, clipTop: 153, hidden: false))
        #expect(upper["bottom"] == .init(y: 214, height: 44, clipTop: 316, hidden: false), "the lower plate's header above the keyboard")
        // A short focused plate keeps its height; the other takes what is left.
        let short = [PaneGeometry.Plate(id: "a", rect: .init(x: 0, y: 0, width: 600, height: 500)),
                     PaneGeometry.Plate(id: "b", rect: .init(x: 0, y: 508, width: 600, height: 150))]
        let s = TouchLayout.keyboardPlates(short, focused: "b", keyboardTop: 400, gap: 8, header: 44)
        #expect(s["b"] == .init(y: 242, height: 150, clipTop: 0, hidden: false))
        #expect(s["a"] == .init(y: 0, height: 234, clipTop: 266, hidden: false))
        // No keyboard, or one below every plate: as they are.
        for k in [nil, 800.0] {
            let same = TouchLayout.keyboardPlates(plates, focused: "bottom", keyboardTop: k, gap: 8, header: 44)
            #expect(same["bottom"] == .init(y: 367, height: 360, clipTop: 0, hidden: false))
            #expect(same["top"] == .init(y: 0, height: 359, clipTop: 0, hidden: false))
        }
        // A plate's content keeps its size: what is not drawn is clipped off its top.
        let heights = Dictionary(uniqueKeysWithValues: plates.map { ($0.id, $0.rect.height) })
        for (id, d) in lower { #expect(d.height + d.clipTop == heights[id]) }
    }

    /// Side by side the columns share the room's height: the focused plate's column fitted, the other column
    /// keeping its proportions with each header in view. With too little room the focused plate keeps at least
    /// half of it, the plates nearest it keep their headers, the rest are hidden; nothing is above the top.
    @Test func columnsShareTheRoomAndPlatesWithoutRoomAreHidden() {
        let plates = [PaneGeometry.Plate(id: "f", rect: .init(x: 0, y: 0, width: 600, height: 727)),
                      PaneGeometry.Plate(id: "a", rect: .init(x: 608, y: 0, width: 586, height: 359)),
                      PaneGeometry.Plate(id: "c", rect: .init(x: 608, y: 367, width: 586, height: 360))]
        let d = TouchLayout.keyboardPlates(plates, focused: "f", keyboardTop: 266, gap: 8, header: 44)
        #expect(d["f"] == .init(y: 0, height: 258, clipTop: 469, hidden: false))
        let a = d["a"]!, c = d["c"]!
        #expect(a.y == 0 && !a.hidden && !c.hidden)
        #expect(abs(a.height - 250 * 359 / 719) < 0.001, "the other column in its proportions: \(a)")
        #expect(abs(c.y - (a.height + 8)) < 0.001 && abs(c.y + c.height - 258) < 0.001, "its lower plate's header above the keyboard: \(c)")
        // Five plates stacked, 100 high, the lowest focused, room for one more header only.
        let five = (0..<5).map { PaneGeometry.Plate(id: "p\($0)", rect: .init(x: 0, y: Double($0) * 108, width: 600, height: 100)) }
        let e = TouchLayout.keyboardPlates(five, focused: "p4", keyboardTop: 200, gap: 8, header: 44)
        #expect(e["p0"]!.hidden && e["p1"]!.hidden && e["p2"]!.hidden)
        #expect(e["p3"] == .init(y: 0, height: 84, clipTop: 16, hidden: false))
        #expect(e["p4"] == .init(y: 92, height: 100, clipTop: 0, hidden: false))
        let above = e.values.filter { !$0.hidden && $0.y < 0 }.count
        #expect(above == 0, "nothing above the grid's top")
    }

    /// A plate whose content insets itself for the keyboard (a chat drawn on a canvas) keeps its height where it
    /// reaches the room's foot: drawn from the same top, the keyboard over its bottom. With a plate under it in the
    /// room it is shortened as any other; the plates beside it are fitted as before.
    @Test func aCanvasPlateKeepsItsHeightAndTheKeyboardLiesOverItsBottom() {
        let one = [PaneGeometry.Plate(id: "c", rect: .init(x: 0, y: 0, width: 1194, height: 727))]
        let a = TouchLayout.keyboardPlates(one, focused: "c", keyboardTop: 400, gap: 8, header: 44, overlaid: ["c"])
        #expect(a["c"] == .init(y: 0, height: 727, clipTop: 0, hidden: false, under: 327))
        let two = [PaneGeometry.Plate(id: "c", rect: .init(x: 0, y: 0, width: 593, height: 727)),
                   PaneGeometry.Plate(id: "t", rect: .init(x: 601, y: 0, width: 593, height: 727))]
        let b = TouchLayout.keyboardPlates(two, focused: "t", keyboardTop: 400, gap: 8, header: 44, overlaid: ["c"])
        #expect(b["c"] == .init(y: 0, height: 727, clipTop: 0, hidden: false, under: 327), "the chat beside the focused terminal")
        #expect(b["t"] == .init(y: 0, height: 392, clipTop: 335, hidden: false), "the terminal fitted above the keyboard")
        let stacked = [PaneGeometry.Plate(id: "top", rect: .init(x: 0, y: 0, width: 1194, height: 359)),
                       PaneGeometry.Plate(id: "bottom", rect: .init(x: 0, y: 367, width: 1194, height: 360))]
        let lower = TouchLayout.keyboardPlates(stacked, focused: "bottom", keyboardTop: 266, gap: 8, header: 44, overlaid: ["top", "bottom"])
        #expect(lower["bottom"] == .init(y: 52, height: 360, clipTop: 0, hidden: false, under: 146), "lifted, its height kept")
        #expect(lower["top"] == .init(y: 0, height: 44, clipTop: 315, hidden: false), "the header above it shortened: a plate is under it")
        let upper = TouchLayout.keyboardPlates(stacked, focused: "top", keyboardTop: 266, gap: 8, header: 44, overlaid: ["top"])
        #expect(upper["top"] == .init(y: 0, height: 206, clipTop: 153, hidden: false), "the other plate's header under it: shortened")
        #expect(TouchLayout.keyboardPlates(one, focused: "c", keyboardTop: nil, gap: 8, header: 44, overlaid: ["c"])["c"]
                == .init(y: 0, height: 727, clipTop: 0, hidden: false))
    }
}
