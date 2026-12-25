import AppState
import DesignSystem
import SwiftUI

/// Shortcut hints as small keycaps (`ShortcutHints`): each the user's chord in its menu glyphs, on a quiet rounded
/// ground that hides what it lies over. They take no room (callers lay them over their row), take no clicks, and
/// fade in and out (no fade with Reduce Motion). `id`: the debug frame's name while one is drawn.
public struct KeyHintCaps: View {
    let hints: [ShortcutHint]
    let id: String
    /// One keycap in a place this wide (the sidebar's gutter): a wider chord is drawn smaller (down to `smallest`),
    /// then shortened (`KeyChord.compactDisplays`), the first form that fits.
    let maxWidth: CGFloat?
    /// The smallest text a narrow keycap is drawn with.
    static let smallest: CGFloat = 9
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(hints: [ShortcutHint], id: String, maxWidth: CGFloat? = nil) {
        self.hints = hints
        self.id = id
        self.maxWidth = maxWidth
    }

    public var body: some View {
        ZStack {
            if let maxWidth, hints.count == 1, let h = hints.first {
                let forms = h.chord.compactDisplays
                let fits: [(String, Font)] = [(forms[0], .yahui(.macCaption))] + forms.map { ($0, .system(size: Self.smallest)) }
                ViewThatFits(in: .horizontal) {
                    ForEach(fits.indices, id: \.self) { i in cap(fits[i].0, fits[i].1) }
                }
                .debugFrame(id)
                .frame(width: maxWidth, alignment: .leading)
                .transition(.opacity)
            } else if !hints.isEmpty {
                HStack(spacing: 3) {
                    ForEach(hints, id: \.command) { h in cap(h.text, .yahui(.macCaption)) }
                }
                .transition(.opacity)
                .debugFrame(id)
            }
        }
        .animation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durFast),
                   value: hints)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private func cap(_ text: String, _ font: Font) -> some View {
        Text(text)
            .font(font).monospacedDigit()
            .foregroundStyle(theme.color(.nativeSecondary))
            .lineLimit(1)
            .padding(.horizontal, 3)
            .frame(minHeight: 16)
            .background {
                RoundedRectangle(cornerRadius: DesignTokens.Radius.inlineCode, style: .continuous)
                    .fill(theme.color(.nativeCanvas))
                    .overlay {
                        RoundedRectangle(cornerRadius: DesignTokens.Radius.inlineCode, style: .continuous)
                            .strokeBorder(theme.color(.nativeSeparator), lineWidth: DesignTokens.Layout.macSeparator)
                    }
            }
            .fixedSize()
    }
}

extension View {
    /// `hints` drawn directly after this text, over what follows it (nothing moves); when the text is cut off, over
    /// its own trailing part instead, so they stay inside the room the text has.
    public func keyHints(after hints: [ShortcutHint], id: String) -> some View {
        modifier(KeyHintsAfterText(hints: hints, id: id))
    }
}

private struct KeyHintsAfterText: ViewModifier {
    let hints: [ShortcutHint]
    let id: String
    @State private var cut = false
    /// The keycaps' width: a cut text ends before them.
    @State private var capsWidth: CGFloat = 0

    func body(content: Content) -> some View {
        // One structure with or without hints: the text keeps its identity as they come and go. A text that is cut
        // already gets the keycaps' room taken from its own end, so it truncates before them (its frame is the room it
        // was given either way: nothing around it moves).
        content
            .padding(.trailing, cut && !hints.isEmpty ? capsWidth + 2 : 0)
            .overlayPreferenceValue(Text.LayoutKey.self) { layouts in
                Color.clear.preference(key: KeyHintTextCutKey.self, value: !hints.isEmpty && layouts.contains { $0.layout.isTruncated })
            }
            .onPreferenceChange(KeyHintTextCutKey.self) { truncated in
                if cut != truncated { cut = truncated }
            }
            .overlay(alignment: .trailing) {
                KeyHintCaps(hints: hints, id: id)
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { w in
                        if w > 0, capsWidth != w { capsWidth = w }
                    }
                    .padding(.leading, cut ? 0 : 4)
                    .alignmentGuide(.trailing) { cut ? $0[.trailing] : $0[.leading] }
            }
    }
}

private struct KeyHintTextCutKey: SwiftUI.PreferenceKey {
    static let defaultValue = false
    static func reduce(value: inout Bool, nextValue: () -> Bool) { value = value || nextValue() }
}
