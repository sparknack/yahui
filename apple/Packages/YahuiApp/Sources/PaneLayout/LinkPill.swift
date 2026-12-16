import AppState
import DesignSystem
import SwiftUI
import TerminalKit

/// The capsule a plate shows over its content: a held gap's cells or Folds (`BadgeView`), the
/// target of the link under the pointer (`LinkPill`). It takes no clicks.
struct PlateCapsule: ViewModifier {
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        content
            .foregroundStyle(theme.color(.nativeCanvas))
            .padding(.horizontal, 10)
            .padding(.vertical, 4)
            .background(Capsule().fill(theme.color(.nativeText).opacity(0.75)))
            .allowsHitTesting(false)
    }
}

extension View {
    func plateCapsule() -> some View { modifier(PlateCapsule()) }
}

/// What the link pill shows for a link: its target as text (hidden characters spelled out), after
/// ⇄ when it opens through a forward, dimmed when Yahui does not open it. `head` is its scheme and
/// host (`LinkRules.split`), never cut; `rest` follows it.
struct LinkPillContent {
    var head: String
    var rest: String
    var text: String { head + rest }
    var forwarded: Bool
    var refused: Bool

    init(_ raw: String, target: LinkTarget) {
        let parts = LinkRules.split(raw)
        head = LinkRules.display(String(parts.head))
        rest = LinkRules.display(String(parts.rest))
        if case .forwarded = target { forwarded = true } else { forwarded = false }
        if case .refused = target { refused = true } else { refused = false }
    }
}

/// The target of the link under the pointer while ⌘ is held, at the bottom left of a terminal's
/// plate (Mac, iPad): what a ⌘-click opens is seen before it opens. Over the content, never part
/// of the terminal's size.
struct LinkPill: View {
    let hover: TerminalLinkHover
    let model: AppModel
    let machineId: String
    /// At most this wide; a longer target loses the middle of what follows its scheme and host, which
    /// are drawn whole (on more lines when they alone are wider).
    let maxWidth: Double
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let text = hover.text
        ZStack(alignment: .bottomLeading) {
            if let text {
                let content = LinkPillContent(text, target: LinkRules.classify(text) { model.forwards.plan($0, machineId: machineId) != nil })
                HStack(spacing: 4) {
                    if content.forwarded { Image(systemName: "arrow.left.arrow.right") }
                    HStack(spacing: 0) {
                        Text(content.head)
                            .layoutPriority(1)
                        Text(content.rest)
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                    .foregroundStyle(theme.color(.nativeCanvas).opacity(content.refused ? 0.6 : 1))
                }
                .font(.yahui(.macCaptionMono))
                .plateCapsule()
                .frame(maxWidth: maxWidth, alignment: .leading)
                .transition(.opacity)
            }
        }
        .animation(reduceMotion ? nil : .easeOut(duration: DesignTokens.Motion.hoverFade), value: text)
        .padding(6)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
        .allowsHitTesting(false)
    }
}
