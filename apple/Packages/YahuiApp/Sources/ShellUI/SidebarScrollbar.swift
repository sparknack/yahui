import DesignSystem
import Observation
import SwiftUI

/// The sidebar list's scroll bar on the Mac: a thumb only, no track, shown while the list scrolls
/// and fading out about 0.75 s after it stops, whatever System Settings › Appearance › Show scroll
/// bars says (as the chat page's). The list's own scroller is off (`.scrollIndicators(.never)`).
///
/// A reference owned by `SidebarView`: the scroll position goes here and only the thumb reads it,
/// so scrolling draws the thumb again, not the list.
@MainActor @Observable final class SidebarScrollbar {
    /// The scroll position, from the list's scroll geometry.
    struct Metrics: Equatable {
        /// How far the content is scrolled from its top.
        var offset: CGFloat
        /// The content's height.
        var content: CGFloat
        /// The height the content shows through (the list less its insets) and where it starts.
        var visible: CGFloat
        var top: CGFloat

        init(offset: CGFloat, content: CGFloat, visible: CGFloat, top: CGFloat = 0) {
            self.offset = offset; self.content = content; self.visible = visible; self.top = top
        }

        init(_ g: ScrollGeometry) {
            self.init(offset: g.contentOffset.y + g.contentInsets.top, content: g.contentSize.height,
                      visible: g.containerSize.height - g.contentInsets.top - g.contentInsets.bottom, top: g.contentInsets.top)
        }
    }

    /// The thumb's top and height in the list.
    struct Thumb: Equatable {
        var y: CGFloat
        var height: CGFloat
    }

    /// The thumb's inset from the list's edges, its width and its shortest height.
    static let inset: CGFloat = 3
    static let width: CGFloat = 5
    static let minHeight: CGFloat = 22
    /// How long the thumb stays after the last movement before it fades.
    static let linger: Duration = .milliseconds(500)

    /// Nil while every row fits.
    private(set) var thumb: Thumb?
    private(set) var shown = false
    @ObservationIgnored private var last: Metrics?
    @ObservationIgnored private var hide: Task<Void, Never>?

    /// The list's scroll geometry changed: the thumb follows. A scroll shows it (the list's first
    /// geometry and a change of its rows alone do not); it hides `linger` after the last one.
    func update(_ m: Metrics) {
        let t = Self.thumb(m)
        if t != thumb { thumb = t }
        defer { last = m }
        guard let last, abs(last.offset - m.offset) > 0.5, t != nil else { return }
        if !shown { shown = true }
        hide?.cancel()
        hide = Task { [weak self] in
            try? await Task.sleep(for: Self.linger)
            guard !Task.isCancelled else { return }
            self?.shown = false
        }
    }

    static func thumb(_ m: Metrics) -> Thumb? {
        let track = m.visible - 2 * inset
        guard m.content > m.visible + 0.5, track > minHeight else { return nil }
        let height = max(minHeight, track * m.visible / m.content)
        let fraction = min(max(m.offset / (m.content - m.visible), 0), 1)
        return Thumb(y: m.top + inset + (track - height) * fraction, height: height)
    }
}

/// The thumb over the list's trailing edge; it takes no clicks.
struct SidebarScrollThumb: View {
    let scrollbar: SidebarScrollbar
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if let t = scrollbar.thumb {
            let shown = scrollbar.shown
            Capsule()
                .fill(theme.color(.nativeText).opacity(0.38))
                .frame(width: SidebarScrollbar.width, height: t.height)
                .offset(x: -SidebarScrollbar.inset, y: t.y)
                // In at once, out after a short wait (the chat page's thumb).
                .opacity(shown ? 1 : 0)
                .animation(reduceMotion ? nil : shown ? .linear(duration: 0.08) : .easeIn(duration: 0.45).delay(0.25), value: shown)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }
}
