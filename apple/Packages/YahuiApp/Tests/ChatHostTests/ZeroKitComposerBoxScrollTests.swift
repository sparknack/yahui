#if os(macOS)
import AppKit
import Testing
@testable import ChatHost

/// The Mac message box while its text grows a line: the text is laid out before the box takes its new height.
@MainActor
struct ZeroKitComposerBoxScrollTests {
    /// A box one line shorter than its text, as in the frame between the text's layout and the box's growth, with the
    /// caret at the end brought into view.
    private func box(words: Int) -> (ZeroKitComposerTextView.ComposerScrollView, ZeroKitComposerTextView.ZeroKitInputTextView) {
        let scroll = ZeroKitComposerTextView.ComposerScrollView(frame: NSRect(x: 0, y: 0, width: 200, height: 38))
        scroll.hasVerticalScroller = false
        let tv = ZeroKitComposerTextView.ZeroKitInputTextView(frame: NSRect(x: 0, y: 0, width: 200, height: 38))
        tv.font = .systemFont(ofSize: 13.5)
        tv.textContainerInset = NSSize(width: 4, height: 2)
        tv.isVerticallyResizable = true
        tv.isHorizontallyResizable = false
        tv.textContainer?.widthTracksTextView = true
        tv.minSize = NSSize(width: 0, height: 20)
        tv.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        scroll.documentView = tv
        tv.string = Array(repeating: "word", count: words).joined(separator: " ")
        tv.sizeToFit()
        tv.scrollRangeToVisible(NSRange(location: (tv.string as NSString).length, length: 0))
        return (scroll, tv)
    }

    @Test func aTextThatFitsTheBoxNeverScrollsItsLines() {
        let (scroll, tv) = box(words: 16)
        #expect(tv.frame.height > 38 && tv.frame.height <= 168, "the text is a line taller than the box")
        #expect(scroll.contentView.bounds.origin.y == 0)
    }

    @Test func aTextTallerThanTheBoxsMaximumScrollsToItsCaret() {
        let (scroll, tv) = box(words: 200)
        #expect(tv.frame.height > 168)
        #expect(scroll.contentView.bounds.origin.y > 0)
    }
}
#endif
