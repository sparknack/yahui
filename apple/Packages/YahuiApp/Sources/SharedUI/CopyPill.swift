import AppState
import DesignSystem
import Foundation
import SwiftUI

/// The pill that says what a copy put on the pasteboard: the chat's "Copied as Markdown" and a terminal's "Copied 12
/// characters". It fades in, stays `hold` after the last copy and fades out; a copy while it is up changes its text in
/// place and starts its time again. Times are seconds since the reference date. The chat draws it in its canvas, a
/// terminal's plate natively (`CopyPillView`), both with the metrics below.
public struct CopyPill: Equatable {
    public static let hold: TimeInterval = 1.6
    public static let fade: TimeInterval = 0.12

    // The metrics both drawings read.
    public static let height: CGFloat = 28
    public static let radius: CGFloat = 14
    public static let fontSize: CGFloat = 12
    /// Between the text and each side.
    public static let padding: CGFloat = 12
    public static let borderWidth: CGFloat = 0.75
    /// Its text's top inside it (the canvas places text by its top).
    public static let textTop: CGFloat = 6.5
    /// Between its bottom and the bottom of what it floats over.
    public static let edgeGap: CGFloat = 10
    /// Between it and the chat's Latest pill under it.
    public static let stackGap: CGFloat = 8
    /// Its shadow: a Gaussian blur of `shadowSigma`, `shadowOffsetY` down, at this opacity in a light and a dark
    /// appearance.
    public static let shadowSigma: CGFloat = 6
    public static let shadowOffsetY: CGFloat = 2
    public static func shadowOpacity(light: Bool) -> Double { light ? 0.12 : 0.30 }
    /// Its fill (the pane's own surface, opaque), border and text.
    public static let surface = ColorToken.nativeCanvas
    public static let border = ColorToken.line
    public static let ink = ColorToken.text

    /// The same pill across copies while it is up.
    public let id: Int
    public var text: String
    public var lastPress: TimeInterval
    /// Its fade in: from `fadeFrom` (the opacity it had at the copy that started it) at `fadeStart`.
    var fadeFrom: Float
    var fadeStart: TimeInterval
    public var reducesMotion: Bool

    public init(id: Int, text: String, at t: TimeInterval, reducesMotion: Bool) {
        self.id = id
        self.text = text
        lastPress = t
        fadeFrom = 0
        fadeStart = reducesMotion ? -.infinity : t
        self.reducesMotion = reducesMotion
    }

    /// A copy at `t` that `text` says: the pill that is up takes it, else a new one comes.
    public static func announce(_ pill: CopyPill?, text: String, at t: TimeInterval, reducesMotion: Bool) -> CopyPill {
        if var pill, !pill.isGone(at: t) {
            pill.press(text: text, at: t)
            return pill
        }
        return CopyPill(id: (pill?.id ?? 0) &+ 1, text: text, at: t, reducesMotion: reducesMotion)
    }

    /// Another copy: the new text; a pill fading out comes back from where it is.
    public mutating func press(text: String, at t: TimeInterval) {
        let shown = opacity(at: t)
        self.text = text
        lastPress = t
        if shown < 1 {
            fadeFrom = shown
            fadeStart = reducesMotion ? -.infinity : t
        }
    }

    public var fadeOutStart: TimeInterval { lastPress + Self.hold }

    private func fadeIn(at t: TimeInterval) -> Float {
        let p = Float(min(1, max(0, (t - fadeStart) / Self.fade)))
        return fadeFrom + (1 - fadeFrom) * p
    }

    public func opacity(at t: TimeInterval) -> Float {
        let out: Float
        if t < fadeOutStart { out = 1 } else if reducesMotion { out = 0 } else {
            out = 1 - Float(min(1, (t - fadeOutStart) / Self.fade))
        }
        return fadeIn(at: t) * out
    }

    public func isGone(at t: TimeInterval) -> Bool { t >= fadeOutStart + (reducesMotion ? 0 : Self.fade) }

    /// A fade runs: frames are wanted. Fully shown it asks none; a wake at `fadeOutStart` starts the fade out.
    public func isFading(at t: TimeInterval) -> Bool {
        t - fadeStart < Self.fade || (t >= fadeOutStart && !isGone(at: t))
    }

    /// Its width for `texts`: the widest, so a pill that may show any of them keeps its size when the text changes.
    public static func width(_ texts: [String], measure: (String) -> CGFloat) -> CGFloat {
        (texts.map(measure).max() ?? 0).rounded(.up) + 2 * padding
    }

    /// "Copied 1 character", "Copied 1,234 characters": the user-perceived characters of `copied`, the number grouped
    /// as `locale` groups it.
    public static func charactersText(_ copied: String, locale: Locale = .current) -> String {
        let n = copied.count
        return n == 1 ? L10n.t("terminal.copied.characters.one") : L10n.t("terminal.copied.characters.other", n.formatted(.number.locale(locale)))
    }
}

/// The copy pill drawn natively: the chat's pill with its metrics, opacity and times, for a terminal's plate. It
/// takes no hits; frames run only while it fades.
public struct CopyPillView: View {
    let pill: CopyPill

    public init(pill: CopyPill) { self.pill = pill }

    public var body: some View {
        TimelineView(CopyPillSchedule(pill: pill)) { context in
            let t = context.date.timeIntervalSinceReferenceDate
            if !pill.isGone(at: t) {
                CopyPillLabel(text: pill.text).opacity(Double(pill.opacity(at: t)))
            }
        }
        .allowsHitTesting(false)
    }
}

/// The copy pill fully shown: its text on the floating surface, with its border and shadow.
public struct CopyPillLabel: View {
    let text: String
    @Environment(\.theme) private var theme

    public init(text: String) { self.text = text }

    public var body: some View {
        let shape = RoundedRectangle(cornerRadius: CopyPill.radius, style: .continuous)
        Text(text)
            .font(.system(size: CopyPill.fontSize, weight: .semibold))
            .foregroundStyle(theme.color(CopyPill.ink))
            .lineLimit(1)
            .fixedSize()
            .padding(.horizontal, CopyPill.padding)
            .frame(height: CopyPill.height)
            .background {
                shape.fill(theme.color(CopyPill.surface))
                    .shadow(color: .black.opacity(CopyPill.shadowOpacity(light: theme.appearance == .light)),
                            radius: CopyPill.shadowSigma, y: CopyPill.shadowOffsetY)
                    .overlay(shape.strokeBorder(theme.color(CopyPill.border), lineWidth: CopyPill.borderWidth))
            }
    }
}

/// The frames of a copy pill: every display frame while it fades, one at the start of its fade out, none once gone.
struct CopyPillSchedule: TimelineSchedule {
    let pill: CopyPill

    func entries(from start: Date, mode: TimelineScheduleMode) -> AnyIterator<Date> {
        var next: TimeInterval? = start.timeIntervalSinceReferenceDate
        let frame = 1.0 / 60
        return AnyIterator {
            guard let t = next else { return nil }
            if pill.isGone(at: t) {
                next = nil
            } else if pill.isFading(at: t) {
                next = t + frame
            } else {
                next = max(t + frame, pill.fadeOutStart)
            }
            return Date(timeIntervalSinceReferenceDate: t)
        }
    }
}
