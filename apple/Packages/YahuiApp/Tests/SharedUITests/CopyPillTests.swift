import Foundation
import SwiftUI
import Testing
@testable import SharedUI

/// The copy pill's text for a terminal's copy counts what the user sees as characters, with the locale's grouping;
/// its model fades in, holds after the last copy and fades out, a copy while it is up changes the text in place and
/// starts its time again, and Reduce Motion shows and hides it at once.
@Suite("Copy pill")
struct CopyPillTests {
    @Test func theCountTextCountsUserPerceivedCharactersWithTheLocalesGrouping() {
        let us = Locale(identifier: "en_US"), de = Locale(identifier: "de_DE")
        #expect(CopyPill.charactersText("x", locale: us) == "Copied 1 character")
        #expect(CopyPill.charactersText("ab", locale: us) == "Copied 2 characters")
        // e and a combining acute, a family of three joined, a flag, a CRLF: one character each.
        #expect(CopyPill.charactersText("e\u{301}\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{1F1F8}\u{1F1EC}\r\n", locale: us)
            == "Copied 4 characters")
        let many = String(repeating: "a", count: 12345)
        #expect(CopyPill.charactersText(many, locale: us) == "Copied 12,345 characters")
        #expect(CopyPill.charactersText(many, locale: de) == "Copied 12.345 characters")
    }

    @Test func itFadesInHoldsAndFadesOut() {
        let p = CopyPill(id: 1, text: "a", at: 10, reducesMotion: false)
        #expect(p.opacity(at: 10) == 0)
        #expect(abs(p.opacity(at: 10 + CopyPill.fade / 2) - 0.5) < 0.001)
        #expect(p.opacity(at: 10 + CopyPill.fade) == 1)
        #expect(p.isFading(at: 10.05) && !p.isFading(at: 11))
        #expect(p.fadeOutStart == 10 + CopyPill.hold)
        #expect(p.isFading(at: p.fadeOutStart) && p.opacity(at: p.fadeOutStart) == 1)
        #expect(abs(p.opacity(at: p.fadeOutStart + CopyPill.fade / 2) - 0.5) < 0.001)
        #expect(!p.isGone(at: p.fadeOutStart + CopyPill.fade - 0.001) && p.isGone(at: p.fadeOutStart + CopyPill.fade))
    }

    @Test func aCopyWhileItIsUpChangesTheTextInPlaceAndStartsItsTimeAgain() {
        let first = CopyPill.announce(nil, text: "Copied 3 characters", at: 10, reducesMotion: false)
        let second = CopyPill.announce(first, text: "Copied 5 characters", at: 11, reducesMotion: false)
        #expect(second.id == first.id && second.text == "Copied 5 characters")
        #expect(second.opacity(at: 11) == 1, "fully shown, it stays so")
        #expect(second.fadeOutStart == 11 + CopyPill.hold)
        // Fading out: it comes back from where it is.
        let t = second.fadeOutStart + CopyPill.fade / 2
        let third = CopyPill.announce(second, text: "Copied 1 character", at: t, reducesMotion: false)
        #expect(third.id == first.id)
        #expect(abs(third.opacity(at: t) - 0.5) < 0.001)
        #expect(abs(third.opacity(at: t + CopyPill.fade / 2) - 0.75) < 0.001)
        #expect(third.opacity(at: t + CopyPill.fade) == 1)
        // Gone: the next copy brings a new pill.
        let gone = third.fadeOutStart + CopyPill.fade
        let fresh = CopyPill.announce(third, text: "Copied 2 characters", at: gone, reducesMotion: false)
        #expect(fresh.id == first.id + 1 && fresh.opacity(at: gone) == 0)
    }

    @Test func reduceMotionShowsAndHidesItAtOnce() {
        let p = CopyPill(id: 1, text: "a", at: 10, reducesMotion: true)
        #expect(p.opacity(at: 10) == 1 && !p.isFading(at: 10))
        #expect(p.opacity(at: p.fadeOutStart - 0.001) == 1)
        #expect(p.opacity(at: p.fadeOutStart) == 0 && p.isGone(at: p.fadeOutStart))
    }

    /// Frames run only while it fades: after its fade in the next one is its fade out's start, none after it is gone.
    @Test func itsScheduleAsksFramesOnlyWhileItFades() {
        let p = CopyPill(id: 1, text: "a", at: 10, reducesMotion: false)
        let dates = Array(CopyPillSchedule(pill: p).entries(from: Date(timeIntervalSinceReferenceDate: 10), mode: .normal)
            .prefix(200)).map(\.timeIntervalSinceReferenceDate)
        let shown = dates.filter { $0 > 10 + CopyPill.fade && $0 < p.fadeOutStart }
        #expect(shown.count <= 1, "while it is fully shown, only the frame that finds its fade in ended")
        #expect(dates.contains(p.fadeOutStart))
        #expect(dates.last.map { p.isGone(at: $0) } == true, "the last frame finds it gone")
        #expect(dates.count < 40)
    }

    @Test func itsWidthIsItsWidestTextAndThePadding() {
        let w: [String: CGFloat] = ["a": 120, "b": 131.5]
        #expect(CopyPill.width(["a", "b"]) { w[$0] ?? 0 } == 156)
        #expect(CopyPill.width(["a"]) { w[$0] ?? 0 } == 144)
    }
}
