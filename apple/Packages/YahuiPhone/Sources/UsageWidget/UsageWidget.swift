import AppState
import CoreText
import DesignSystem
import ProviderMarks
import SwiftUI
import WidgetKit

// The Home Screen widget of usage limits (small size only): up to three providers (`UsageWidgetChoice`), each its
// figure (the share used of the window nearest its limit) and its two windows as bars, in the bars' meaning and
// colours of the app's meters (`UsageBarTrack`). The extension target (apple/YahuiPhone/Widget) only names it.

/// One moment of the widget.
public struct UsageWidgetEntry: TimelineEntry, Equatable {
    public var date: Date
    /// The shown providers; empty: no reading yet.
    public var faces: [UsageWidgetFace]
    /// The time of the widget's one age label (`UsageWidgetTimeline.readAt`); nil: no reading time, no label.
    public var readAt: Date?
    /// The reading is old at `date` (`UsageWidgetTimeline.stale`): the label is drawn stronger.
    public var stale: Bool

    public init(date: Date, faces: [UsageWidgetFace], readAt: Date? = nil, stale: Bool = false) {
        self.date = date; self.faces = faces; self.readAt = readAt; self.stale = stale
    }

    public static func at(_ date: Date, snapshot: UsageSnapshot?, choice: UsageWidgetChoice) -> UsageWidgetEntry {
        let shown = choice.shown(snapshot?.providers ?? [])
        return UsageWidgetEntry(date: date, faces: shown.map { .of($0, at: date) }, readAt: UsageWidgetTimeline.readAt(shown),
                                stale: UsageWidgetTimeline.stale(shown, at: date))
    }

    /// One entry per date of `UsageWidgetTimeline.dates`: right without the app until the next reading, or, when the
    /// dates were cut short (`cut`), until the last entry, where the widget asks for a new timeline.
    public static func timeline(snapshot: UsageSnapshot?, choice: UsageWidgetChoice, now: Date) -> (entries: [UsageWidgetEntry], cut: Bool) {
        let d = UsageWidgetTimeline.dates(choice.shown(snapshot?.providers ?? []), now: now)
        return (d.dates.map { at($0, snapshot: snapshot, choice: choice) }, d.cut)
    }
}

struct UsageWidgetProvider: TimelineProvider {
    private func read() -> UsageSnapshot? { UsageSnapshotFile.url.flatMap(UsageSnapshotFile.read) }

    func placeholder(in context: Context) -> UsageWidgetEntry {
        .at(Date(), snapshot: .sample(Date()), choice: UsageWidgetChoice())
    }

    func getSnapshot(in context: Context, completion: @escaping (UsageWidgetEntry) -> Void) {
        let now = Date()
        completion(.at(now, snapshot: read() ?? (context.isPreview ? .sample(now) : nil), choice: .load(UsageWidgetChoice.defaults)))
    }

    /// No reload policy of its own (the app reloads the widget with every reading and choice), except when the entries
    /// were cut short: then a new timeline at the last one.
    func getTimeline(in context: Context, completion: @escaping (Timeline<UsageWidgetEntry>) -> Void) {
        let t = UsageWidgetEntry.timeline(snapshot: read(), choice: .load(UsageWidgetChoice.defaults), now: Date())
        completion(Timeline(entries: t.entries, policy: t.cut ? .atEnd : .never))
    }
}

/// The widget: static (no configuration of its own; the choice is the app's Settings).
public struct UsageLimitsWidget: Widget {
    public static let kind = "dev.yahui.usage-limits"
    /// Where a tap opens the app: its usage view.
    public static let url = URL(string: "yahui://usage")!

    public init() {}

    public var body: some WidgetConfiguration {
        StaticConfiguration(kind: Self.kind, provider: UsageWidgetProvider()) { UsageWidgetView(entry: $0) }
            .configurationDisplayName(L10n.t("usageWidget.name"))
            .description(L10n.t("usageWidget.description"))
            .supportedFamilies([.systemSmall])
    }

    /// The app, after writing the file or a new choice.
    public static func reload() { WidgetCenter.shared.reloadTimelines(ofKind: kind) }
}

/// The widget's view on the Home Screen: the content on the canvas colour, inside the system's content margins.
public struct UsageWidgetView: View {
    let entry: UsageWidgetEntry
    @Environment(\.colorScheme) private var scheme
    @Environment(\.widgetContentMargins) private var margins

    public init(entry: UsageWidgetEntry) { self.entry = entry }

    public var body: some View {
        UsageWidgetContent(entry: entry, margin: margins.top)
            .containerBackground(for: .widget) { Theme.system(for: scheme).color(.nativeCanvas) }
            .widgetURL(UsageLimitsWidget.url)
    }
}

/// The widget's content inside the system's content margins, one composition by the number of providers. In the
/// accented and clear rendering modes the marks and bars are the accented group; nothing relies on colour alone (the
/// figure says the level).
public struct UsageWidgetContent: View {
    let entry: UsageWidgetEntry
    /// The system's content margin above and below the content (`widgetContentMargins`): two or three providers are
    /// spaced evenly from the widget's edges (`EvenColumn`).
    let margin: CGFloat
    @Environment(\.colorScheme) private var scheme

    public init(entry: UsageWidgetEntry, margin: CGFloat) { self.entry = entry; self.margin = margin }

    public var body: some View {
        let faces = Array(entry.faces.prefix(UsageWidgetChoice.limit))
        VStack(alignment: .leading, spacing: 0) {
            switch faces.count {
            case 0: Empty()
            case 1: One(face: faces[0], readAt: entry.readAt, stale: entry.stale)
            default:
                // The age line takes the bottom: the column ends at it, without the margin's share.
                EvenColumn(top: margin, bottom: entry.readAt == nil ? margin : 0) {
                    ForEach(faces) { f in
                        if faces.count == 2 { Block(face: f) } else { Row(face: f) }
                    }
                }
            }
            if faces.count > 1, let r = entry.readAt {
                Age(date: r, stale: entry.stale).padding(.top, 4)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .environment(\.theme, Theme.system(for: scheme))
    }
}

/// Two or three providers one above the other with one gap: the space above the first (from the widget's edge, the
/// system's margin `top` included), between each two and below the last (`bottom` included) is the same, so no
/// provider sits against an edge with the space gathered elsewhere.
struct EvenColumn: Layout {
    let top: CGFloat
    let bottom: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? subviews.map { $0.sizeThatFits(.unspecified).width }.max() ?? 0
        let height = proposal.height ?? subviews.reduce(0) { $0 + $1.sizeThatFits(ProposedViewSize(width: width, height: nil)).height }
        return CGSize(width: width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let heights = subviews.map { $0.sizeThatFits(ProposedViewSize(width: bounds.width, height: nil)).height }
        for (s, (y, h)) in zip(subviews, zip(Self.offsets(heights, height: bounds.height, top: top, bottom: bottom), heights)) {
            s.place(at: CGPoint(x: bounds.minX, y: bounds.minY + y), proposal: ProposedViewSize(width: bounds.width, height: h))
        }
    }

    /// Each block's top from the content's top. One gap above, between and below, the margins counted in; when that
    /// gap would be smaller than a margin (no room), the first block starts at the content's top and the space left is
    /// shared between the blocks.
    static func offsets(_ heights: [CGFloat], height: CGFloat, top: CGFloat, bottom: CGFloat) -> [CGFloat] {
        let n = CGFloat(heights.count)
        let free = max(height - heights.reduce(0, +), 0)
        var gap = (free + top + bottom) / (n + 1)
        var y = gap - top
        if gap < max(top, bottom) {
            y = 0
            gap = n > 1 ? free / (n - 1) : 0
        }
        return heights.map { h in
            defer { y += h + gap }
            return y
        }
    }
}

// MARK: - Compositions

/// No reading yet: the usage symbol and Open Yahui.
private struct Empty: View {
    var body: some View {
        VStack(spacing: 8) {
            Image(systemName: "gauge.with.dots.needle.50percent")
                .font(.system(size: 30, weight: .regular))
                .foregroundStyle(.secondary)
                .widgetAccentable()
            Text(L10n.t("usageWidget.open")).font(.subheadline.weight(.medium)).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// One provider: the mark and the name small at the top, the figure large, the two windows as labelled bars, then
/// when the nearest one resets (ticking) and, under it, how old the reading is.
private struct One: View {
    let face: UsageWidgetFace
    let readAt: Date?
    let stale: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                Mark(kind: face.kind, size: 16)
                Text(face.name).font(.caption.weight(.medium)).foregroundStyle(.secondary).lineLimit(1)
            }
            .opacity(face.state == nil ? 1 : 0.5)
            if let s = face.state {
                Spacer(minLength: 0)
                Text(s).font(.title3.weight(.semibold)).foregroundStyle(.secondary)
                Spacer(minLength: 0)
            } else {
                Spacer(minLength: 2)
                if let f = face.figure { Figure(value: f, level: face.level, size: 46) }
                Spacer(minLength: 4)
                VStack(alignment: .leading, spacing: 9) {
                    ForEach(Array(face.bars.enumerated()), id: \.element.window) { i, b in
                        HStack(spacing: 6) {
                            Text(b.name).font(.caption2.weight(.medium)).foregroundStyle(.secondary)
                                .lineLimit(1).minimumScaleFactor(0.7)
                                .frame(width: 38, alignment: .leading)
                            Bar(face: face, index: i, height: 5)
                        }
                    }
                }
                Spacer(minLength: 6)
                if let r = face.resetsAt {
                    Text("\(L10n.t("usageWidget.resetsIn")) \(Text(r, style: .relative))")
                        .font(.caption2).foregroundStyle(.secondary).lineLimit(1).minimumScaleFactor(0.8)
                }
            }
            if let readAt { Age(date: readAt, stale: stale) }
        }
    }
}

/// One of two providers: the mark and the figure on one line (the mark centred on the digits), the two bars under
/// them across the whole width.
private struct Block: View {
    let face: UsageWidgetFace

    var body: some View {
        VStack(alignment: .leading, spacing: 11) {
            HStack(alignment: .center, spacing: 0) {
                Mark(kind: face.kind, size: 20)
                Spacer(minLength: 8)
                if let s = face.state {
                    Text(s).font(.footnote.weight(.medium)).foregroundStyle(.secondary).lineLimit(1)
                } else if let f = face.figure {
                    Figure(value: f, level: face.level, size: 36)
                }
            }
            if face.state == nil {
                VStack(spacing: 5) {
                    ForEach(face.bars.indices, id: \.self) { Bar(face: face, index: $0, height: 5) }
                }
            }
        }
        .opacity(face.state == nil ? 1 : 0.5)
    }
}

/// One of three providers: the mark, the two bars stacked, and the figure in a right-aligned column as wide as
/// "100%", so every row's bars end at the same place, one gap before the column.
private struct Row: View {
    let face: UsageWidgetFace

    var body: some View {
        HStack(spacing: 8) {
            Mark(kind: face.kind, size: 20)
            if let s = face.state {
                Text(s).font(.caption.weight(.medium)).foregroundStyle(.secondary).lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            } else {
                VStack(spacing: 4) {
                    ForEach(face.bars.indices, id: \.self) { Bar(face: face, index: $0, height: 4) }
                }
                ZStack(alignment: .trailing) {
                    Figure(value: 100, level: .normal, size: 18).hidden()
                    Figure(value: face.figure ?? 0, level: face.level, size: 18)
                }
            }
        }
        .opacity(face.state == nil ? 1 : 0.5)
    }
}

// MARK: - Pieces

/// The provider's mark as the app draws it (`AgentBrandIcon.image`): a template mark (Pi, Grok) in the text colour,
/// tinted in the accented mode; a mark in its own colours (Codex's icon in the appearance's version, Claude, …) as
/// its picture, desaturated in the accented mode. An agent without a mark: its monogram, tinted in the accented mode.
private struct Mark: View {
    let kind: String
    let size: CGFloat
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        Group {
            if let mark = AgentBrandIcon.image(kind, dark: scheme == .dark) {
                if mark.monochrome {
                    mark.image.resizable().interpolation(.high).scaledToFit().foregroundStyle(.primary).widgetAccentable()
                } else {
                    mark.image.resizable().interpolation(.high).widgetAccentedRenderingMode(.desaturated).scaledToFit()
                }
            } else {
                AgentMark(kind: kind, size: size).widgetAccentable()
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

/// The figure: the percent as the app writes it (`UsageMeters.percentText`, rounded down), in the rounded design with
/// tabular digits, the sign half the size and one weight heavier, so its strokes do not look thin beside the digits;
/// from 80 % in the warning colour and at 100 % in the exhausted one (`UsageBarTrack.fill`), else in the text colour.
/// Its box is the digits' own height (cap height to baseline), so the mark beside it centres on the digits and the
/// space above it is the space the eye sees.
private struct Figure: View {
    let value: Double
    let level: UsageLevel
    let size: CGFloat
    @Environment(\.theme) private var theme

    var body: some View {
        let digits = String(UsageMeters.percentText(value).dropLast())
        let font = CTFontCreateUIFontForLanguage(.system, size, nil)
        let ascent = font.map(CTFontGetAscent) ?? size * 0.95
        let descent = font.map(CTFontGetDescent) ?? size * 0.24
        let cap = font.map(CTFontGetCapHeight) ?? size * 0.7
        Text("\(Text(verbatim: digits).font(.system(size: size, weight: .semibold, design: .rounded)))\(Text(verbatim: "%").font(.system(size: size * 0.5, weight: .bold, design: .rounded)))")
            .monospacedDigit()
            .foregroundStyle(level == .normal ? Color.primary : theme.color(UsageBarTrack.fill(level)))
            .lineLimit(1)
            .fixedSize()
            .padding(.top, cap - ascent)
            .padding(.bottom, -descent)
    }
}

/// A window's slim bar: the app's bar (`UsageBarTrack`) and its period mark. A provider's bars are equally high; the
/// window that gives the figure (`UsageWidgetFace.lead`) is the only one in its level's colour, the other a quiet track.
private struct Bar: View {
    let face: UsageWidgetFace
    let index: Int
    let height: CGFloat

    var body: some View {
        let bar = face.bars[index]
        UsageBarTrack(percent: bar.percent, level: face.level(ofBar: index), elapsed: nil)
            .frame(height: height)
            .mask { PeriodMark.Notch(elapsed: bar.elapsed, height: height) }
            .widgetAccentable()
            .overlay { if let e = bar.elapsed { PeriodMark(elapsed: e, height: height) } }
    }
}

/// The period mark on a slim bar (`UsageMeters.elapsed`): a line in the text colour, longer than the bar is high and
/// with a clear gap cut into the bar on each side, so it reads by its shape over the fill and over the track, also in
/// the accented and clear modes, where the bar is the accented group and the mark is not. Its centre stays on the
/// bar's straight part, off the round ends. It moves with the timeline's entries (`UsageWidgetTimeline.step`).
private struct PeriodMark: View {
    static let width = DesignTokens.Layout.meterMark
    /// How far the line reaches above and below the bar.
    static let overhang: CGFloat = 1.5
    /// The clear gap on each side of the line.
    static let gap: CGFloat = 1

    let elapsed: Double
    let height: CGFloat

    static func center(_ width: CGFloat, _ elapsed: Double, _ height: CGFloat) -> CGFloat {
        UsageBarTrack.markCenter(width: width, elapsed: elapsed, mark: height)
    }

    var body: some View {
        GeometryReader { g in
            Capsule()
                .fill(.primary)
                .frame(width: Self.width, height: height + 2 * Self.overhang)
                .position(x: Self.center(g.size.width, elapsed, height), y: g.size.height / 2)
        }
        .accessibilityHidden(true)
    }

    /// The bar's mask: the whole bar but the gap around the line.
    struct Notch: View {
        let elapsed: Double?
        let height: CGFloat

        var body: some View {
            GeometryReader { g in
                Path { p in
                    guard let elapsed else { return p.addRect(CGRect(origin: .zero, size: g.size)) }
                    let c = PeriodMark.center(g.size.width, elapsed, height), half = PeriodMark.width / 2 + PeriodMark.gap
                    p.addRect(CGRect(x: 0, y: 0, width: max(c - half, 0), height: g.size.height))
                    p.addRect(CGRect(x: c + half, y: 0, width: max(g.size.width - c - half, 0), height: g.size.height))
                }
                .fill(.black)
            }
        }
    }
}

/// The widget's one age label, how old the reading is ("Updated now", "Updated 5 minutes ago", "Updated 3 hours ago"),
/// ticked by the system between entries; quiet, a little stronger once the reading is old.
private struct Age: View {
    let date: Date
    let stale: Bool

    var body: some View {
        // The app's "Updated %@" around the ticking part.
        let parts = L10n.t("usage.updated", "\u{0}").components(separatedBy: "\u{0}")
        let ago = Text(.currentDate, format: SystemFormatStyle.DateReference(to: date, allowedFields: [.minute, .hour, .day], maxFieldCount: 1))
        Text("\(parts[0])\(ago)\(parts.count > 1 ? parts[1] : "")")
            .font(.caption2).foregroundStyle(stale ? .secondary : .tertiary).lineLimit(1).minimumScaleFactor(0.8)
    }
}
