#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AppState
import DesignSystem
import SwiftUI

/// A hit drawn as its path (`SearchHit.segments`): machine › workspace › tab › pane, the item's own segment in the
/// primary colour, the ones above it in the secondary, the matched parts emphasised, a hidden field that matched dim
/// after its segment's text. Too long for the line, the segments share the width (`Breadcrumb.share`) and each cut
/// one keeps its match in view (`Breadcrumb.window`). The Mac's palette draws a hit on one line; the touch home's
/// lists on two (`SearchHitLines`: the item's own segment, then the path above it).
public enum Breadcrumb {
    /// Each segment's width: all of them while they fit; else an equal share each, a segment narrower than its share
    /// keeping its own width and leaving the rest to the others, so the cut ones end about the same length. None is
    /// narrower than `minimum` (or its own width, when that is less), even when that passes `available`.
    public static func share(_ natural: [CGFloat], available: CGFloat, minimum: CGFloat) -> [CGFloat] {
        guard !natural.isEmpty else { return [] }
        if natural.reduce(0, +) <= available { return natural }
        var widths = natural
        var open = Array(natural.indices)
        var left = max(0, available)
        while !open.isEmpty {
            let each = left / CGFloat(open.count)
            let fits = open.filter { natural[$0] <= each }
            if fits.isEmpty {
                for i in open { widths[i] = each }
                break
            }
            for i in fits { widths[i] = natural[i]; left -= natural[i] }
            open.removeAll { fits.contains($0) }
        }
        return widths.indices.map { max(widths[$0], min(natural[$0], minimum)) }
    }

    /// The part of a text `length` units long to show in `keep` units so that `match` stays in view: the start
    /// (cut at the end) while the match is in it, the end (cut at the start) while the match is there, else the
    /// match in the middle (cut at both ends). `head`, `tail`: an ellipsis before, after it.
    public static func window(length: Int, keep: Int, match: Range<Int>?) -> (range: Range<Int>, head: Bool, tail: Bool) {
        guard keep < length else { return (0..<length, false, false) }
        let keep = max(1, keep)
        guard let m = match, m.upperBound > keep else { return (0..<keep, false, true) }
        if m.lowerBound >= length - keep { return ((length - keep)..<length, true, false) }
        let start = m.count >= keep ? m.lowerBound : max(0, min(length - keep, m.lowerBound - (keep - m.count) / 2))
        return (start..<(start + keep), start > 0, start + keep < length)
    }

    /// Each segment's whole width in the system font at `size`, measured semibold (a match may be anywhere).
    public static func widths(_ segments: [SearchSegment], size: CGFloat) -> [CGFloat] {
        #if os(macOS)
        let bold = NSFont.systemFont(ofSize: size, weight: .semibold)
        #else
        let bold = UIFont.systemFont(ofSize: size, weight: .semibold)
        #endif
        return segments.map { ceil((BreadcrumbText($0).text as NSString).size(withAttributes: [.font: bold]).width) + 1 }
    }

    /// The narrowest a segment is cut to: an ellipsis and a few letters.
    public static let minimum: CGFloat = 36
    public static let separatorWidth: CGFloat = 14
}

/// One segment as text: its text and its extra joined, with the parts' roles in UTF-16 units.
public struct BreadcrumbText: Equatable {
    public var text: String
    /// Where the extra starts (nil: none).
    public var extraStart: Int?
    public var matched: [Range<Int>]

    public init(_ s: SearchSegment) {
        let base = (s.text as NSString).length
        var t = s.text
        var m = s.matched.map { $0.start..<($0.start + $0.length) }
        if let e = s.extra {
            t += "  " + e.text
            extraStart = base + 2
            m += e.matched.map { ($0.start + base + 2)..<($0.start + base + 2 + $0.length) }
        }
        text = t
        matched = m
    }

    /// The text shown in `keep` UTF-16 units (all of it when nil), with an ellipsis where it is cut, each part styled.
    public func attributed(keep: Int?, own: Bool, theme: Theme, emphasis: Font, plain: Font) -> AttributedString {
        let ns = text as NSString
        let w = keep.map { Breadcrumb.window(length: ns.length, keep: $0, match: matched.first) } ?? (range: 0..<ns.length, head: false, tail: false)
        // Whole characters only.
        let r = ns.rangeOfComposedCharacterSequences(for: NSRange(location: w.range.lowerBound, length: w.range.count))
        var out = AttributedString()
        if w.head { out += styled("…", extra: false, hit: false, own: own, theme: theme, emphasis: emphasis, plain: plain) }
        var i = r.location
        while i < r.location + r.length {
            let c = ns.rangeOfComposedCharacterSequence(at: i)
            let hit = matched.contains { $0.contains(i) }
            let extra = extraStart.map { i >= $0 } ?? false
            out += styled(ns.substring(with: c), extra: extra, hit: hit, own: own, theme: theme, emphasis: emphasis, plain: plain)
            i = c.location + c.length
        }
        if w.tail { out += styled("…", extra: extraStart.map { r.location + r.length > $0 } ?? false, hit: false, own: own, theme: theme,
                                   emphasis: emphasis, plain: plain) }
        return out
    }

    private func styled(_ s: String, extra: Bool, hit: Bool, own: Bool, theme: Theme, emphasis: Font, plain: Font) -> AttributedString {
        var a = AttributedString(s)
        a.font = hit ? emphasis : plain
        a.foregroundColor = extra ? theme.color(.nativeTertiary) : theme.color(own ? .nativeText : .nativeSecondary)
        return a
    }
}

/// The path of one hit on one line, in the system font at `size` (its matched parts semibold). `ownLast`: the last
/// segment is the item's own (primary colour); off, every segment is drawn as one above an item (a second line).
public struct BreadcrumbLine: View {
    let segments: [SearchSegment]
    let width: CGFloat
    let size: CGFloat
    let ownLast: Bool
    @Environment(\.theme) private var theme

    public init(segments: [SearchSegment], width: CGFloat, size: CGFloat = 13, ownLast: Bool = true) {
        self.segments = segments; self.width = width; self.size = size; self.ownLast = ownLast
    }

    public var body: some View {
        let texts = segments.map(BreadcrumbText.init)
        let natural = Breadcrumb.widths(segments, size: size)
        let room = width - Breadcrumb.separatorWidth * CGFloat(max(0, segments.count - 1))
        let widths = Breadcrumb.share(natural, available: room, minimum: Breadcrumb.minimum)
        HStack(spacing: 0) {
            ForEach(Array(texts.enumerated()), id: \.offset) { i, t in
                if i > 0 {
                    Image(systemName: "chevron.right")
                        .font(.system(size: size * 9 / 13, weight: .semibold))
                        .foregroundStyle(theme.color(.nativeTertiary))
                        .frame(width: Breadcrumb.separatorWidth)
                        .accessibilityHidden(true)
                }
                let cut = widths[i] < natural[i]
                // Units that fit: the share of the text, less an ellipsis at each cut end.
                let keep = cut ? max(1, Int(CGFloat((t.text as NSString).length) * (widths[i] - 16) / natural[i])) : nil
                Text(t.attributed(keep: keep, own: ownLast && i == texts.count - 1, theme: theme, emphasis: .system(size: size, weight: .semibold),
                                  plain: .system(size: size)))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    // A whole segment at its own drawn width (the share is measured semibold), so the gaps on both
                    // sides of a chevron are equal.
                    .fixedSize(horizontal: !cut, vertical: false)
                    .frame(width: cut ? widths[i] : nil, alignment: .leading)
            }
        }
        .frame(width: width, alignment: .leading)
    }
}
