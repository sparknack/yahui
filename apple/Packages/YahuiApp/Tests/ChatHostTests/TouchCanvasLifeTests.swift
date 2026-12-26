@testable import ChatHost
import Testing

/// A chat canvas on touch draws only in the foreground, drawn on screen and not taken down; once taken down it never
/// draws again, whatever comes after (the app back in the foreground, the plate drawn again).
struct TouchCanvasLifeTests {
    @Test func drawsOnlyWhileShownInTheForeground() {
        #expect(!TouchCanvasLife.suspended(inBackground: false, drawn: true, takenDown: false))
        #expect(TouchCanvasLife.suspended(inBackground: true, drawn: true, takenDown: false))
        #expect(TouchCanvasLife.suspended(inBackground: false, drawn: false, takenDown: false))
    }

    @Test func aViewTakenDownNeverDrawsAgain() {
        for background in [false, true] {
            for drawn in [false, true] {
                #expect(TouchCanvasLife.suspended(inBackground: background, drawn: drawn, takenDown: true))
            }
        }
    }
}
