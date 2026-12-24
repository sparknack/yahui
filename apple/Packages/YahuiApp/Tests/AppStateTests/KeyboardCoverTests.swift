import Testing
@testable import AppState

/// What of the layout the keyboard covers (`KeyboardForm.covering`): a touch chat insets its bottom by a keyboard at
/// the bottom edge only; a floating or split one covers nothing of a plate under it.
@Suite struct KeyboardCoverTests {
    let w = 1180.0, h = 820.0

    func rect(_ x: Double, _ y: Double, _ width: Double, _ height: Double) -> PaneGeometry.Rect {
        PaneGeometry.Rect(x: x, y: y, width: width, height: height)
    }

    @Test func aKeyboardAtTheBottomEdgeCoversWhatLiesBelowItsTop() {
        let docked = rect(0, h - 380, w, 380)
        #expect(KeyboardForm.covering(docked, screenWidth: w, screenHeight: h) == docked)
        let bar = rect(0, h - 55, w, 55)
        #expect(KeyboardForm.covering(bar, screenWidth: w, screenHeight: h) == bar, "the key bar alone (a hardware keyboard)")
    }

    @Test func aFloatingOrSplitKeyboardCoversNothing() {
        #expect(KeyboardForm.covering(rect(400, 300, 320, 250), screenWidth: w, screenHeight: h) == nil, "floating")
        #expect(KeyboardForm.covering(rect(0, 260, w, 300), screenWidth: w, screenHeight: h) == nil, "split or undocked")
        #expect(KeyboardForm.covering(rect(0, h, w, 380), screenWidth: w, screenHeight: h) == nil, "gone below the screen")
        #expect(KeyboardForm.covering(nil, screenWidth: w, screenHeight: h) == nil, "none")
    }
}
