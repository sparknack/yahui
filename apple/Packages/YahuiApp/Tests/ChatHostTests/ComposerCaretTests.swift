#if os(macOS)
import Foundation
import Testing
@testable import ChatHost

/// The caret of the chat's box after its text was set from outside (`ZeroKitComposerTextView.selection`).
@Suite struct ComposerCaretTests {
    /// A pane's draft arrives in the empty box when its tab is shown again: the caret is at the draft's end.
    /// Before: it stayed at the start, so typing went in front of the draft.
    @Test func aDraftArrivingInAnEmptyBoxHasTheCaretAtItsEnd() {
        let at = ZeroKitComposerTextView.selection(afterSetting: "fix the parser", over: "", selection: [NSRange(location: 0, length: 0)])
        #expect(at == [NSRange(location: 14, length: 0)])
        // Counted in UTF-16 units, as the text view counts.
        #expect(ZeroKitComposerTextView.selection(afterSetting: "好👍", over: "", selection: []) == [NSRange(location: 3, length: 0)])
        #expect(ZeroKitComposerTextView.selection(afterSetting: "", over: "", selection: []) == [NSRange(location: 0, length: 0)])
    }

    /// Over text that was there, the selection stays, cut to the new length.
    @Test func overTextThatWasThereTheSelectionStays() {
        let s = ZeroKitComposerTextView.selection
        #expect(s("hello world", "hello", [NSRange(location: 2, length: 0)]) == [NSRange(location: 2, length: 0)])
        #expect(s("he", "hello", [NSRange(location: 1, length: 4)]) == [NSRange(location: 1, length: 1)])
        #expect(s("he", "hello", [NSRange(location: 4, length: 0)]) == [])
    }
}
#endif
