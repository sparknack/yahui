import DesignSystem
import SwiftUI

/// Why a control cannot be used, shown the moment the pointer enters it and gone when it leaves
/// (the system tooltip waits a second or more). The control publishes its bounds and text
/// (`hoverTip`); a host high in the window draws the tip (`hoverTipHost`), so the tip is drawn above
/// neighbouring panes and is not cut by a clipped header. It takes no clicks and no focus.
struct HoverTipItem {
    let text: String
    let anchor: Anchor<CGRect>
}

struct HoverTipKey: PreferenceKey {
    static var defaultValue: [HoverTipItem] { [] }
    static func reduce(value: inout [HoverTipItem], nextValue: () -> [HoverTipItem]) {
        value += nextValue()
    }
}

/// Where the tip goes in the host's coordinates (y down): `gap` below the control, centred on it,
/// kept `margin` inside the host's sides; above the control when it does not fit below and does
/// above.
public enum HoverTipPlacement {
    public static let gap: CGFloat = 6
    public static let margin: CGFloat = 8
    /// The widest a tip is; longer text wraps.
    public static let maxWidth: CGFloat = 280

    public static func origin(anchor: CGRect, tip: CGSize, container: CGSize) -> CGPoint {
        let x = max(margin, min(anchor.midX - tip.width / 2, container.width - margin - tip.width))
        let below = anchor.maxY + gap
        let above = anchor.minY - gap - tip.height
        let y = below + tip.height > container.height - margin && above >= margin ? above : below
        return CGPoint(x: x, y: y)
    }
}

/// Publishes `text` with the view's bounds while the pointer is over it. The hover is tracked on a
/// wrapper with its own hit shape: a disabled control inside still shows its reason.
struct HoverTip: ViewModifier {
    let text: String?
    @State private var inside = false

    func body(content: Content) -> some View {
        ZStack { content }
            .contentShape(Rectangle())
            .onHover { inside = $0 }
            .anchorPreference(key: HoverTipKey.self, value: .bounds) { a in
                guard inside, let text, !text.isEmpty else { return [] }
                return [HoverTipItem(text: text, anchor: a)]
            }
            .accessibilityHint(text ?? "")
    }
}

/// Publishes `text` with the view's bounds while `shown`: the caller tracks the pointer (a tip that follows it
/// over parts of one view).
struct ShownTip: ViewModifier {
    let text: String?
    let shown: Bool

    func body(content: Content) -> some View {
        content.anchorPreference(key: HoverTipKey.self, value: .bounds) { a in
            guard shown, let text, !text.isEmpty else { return [] }
            return [HoverTipItem(text: text, anchor: a)]
        }
    }
}

/// Draws the tip of the hovered control (`HoverTip`) over everything under it.
struct HoverTipHost: ViewModifier {
    func body(content: Content) -> some View {
        content.overlayPreferenceValue(HoverTipKey.self) { items in
            GeometryReader { g in
                if let item = items.last {
                    HoverTipLayout(anchor: g[item.anchor]) { HoverTipBubble(text: item.text) }
                }
            }
            .allowsHitTesting(false)
            .accessibilityHidden(true)
        }
    }
}

/// Places its one subview at `HoverTipPlacement`, at most `HoverTipPlacement.maxWidth` wide.
private struct HoverTipLayout: Layout {
    let anchor: CGRect

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        proposal.replacingUnspecifiedDimensions()
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard let tip = subviews.first else { return }
        let room = max(0, min(HoverTipPlacement.maxWidth, bounds.width - 2 * HoverTipPlacement.margin))
        let size = tip.sizeThatFits(ProposedViewSize(width: room, height: nil))
        let o = HoverTipPlacement.origin(anchor: anchor, tip: size, container: bounds.size)
        tip.place(at: CGPoint(x: bounds.minX + o.x, y: bounds.minY + o.y), proposal: ProposedViewSize(size))
    }
}

/// The tip: the app's hover card surface (the usage card's), caption text.
private struct HoverTipBubble: View {
    let text: String
    @Environment(\.theme) private var theme

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.toast)
        Text(text)
            .font(.yahui(.macCaption))
            .foregroundStyle(theme.color(.nativeText))
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .yahuiSurface(.toast, in: shape)
            .overlay(shape.strokeBorder(theme.color(.nativeToastBorder), lineWidth: DesignTokens.Layout.macToastBorder))
            .clipShape(shape)
            .yahuiShadow(.toast)
            .debugFrame("hover-tip")
    }
}

extension View {
    /// Shows `text` (nil or empty: nothing) at once while the pointer is over this view. For the reason a
    /// control is unavailable; a control's name and shortcut stay `.help`. Needs `hoverTipHost()` above.
    public func hoverTip(_ text: String?) -> some View { modifier(HoverTip(text: text)) }

    /// Shows `text` (nil or empty: nothing) in the same tip while `shown`, which the caller sets from the pointer.
    public func hoverTip(_ text: String?, shown: Bool) -> some View { modifier(ShownTip(text: text, shown: shown)) }

    /// Draws the hover tips of the views inside. Apply once per window, around everything a tip may cover.
    public func hoverTipHost() -> some View { modifier(HoverTipHost()) }
}
