#if os(iOS)
import AppState
import DesignSystem
import ChatHost
import PaneLayout
import PhoneState
import SharedUI
import SwiftUI
import UIKit

// The pane screen's popups: the tab list, the pane switcher and
// the pane menu are presented the same way: a glass panel, while the content
// behind steps back a little (`Recede`, PaneScreen); behind the tab list and
// the pane switcher it is also dimmed a little (the `native-popup-dim` token,
// the layer beside the panel); a tap beside the panel closes it. Pulled out by
// a finger (`PopupPull`), the tab list and the pane switcher, the dim and the
// step back follow the finger both ways (`PopupProgress`). Reduce Motion: they fade.

/// The scale a popup grows from, at its corner.
private let popupStartScale: CGFloat = 0.85

/// A popup's way in and out: from the corner it belongs to, or a fade. `drop`: it grows from that far under the
/// corner (the pane button's height, where it stands beside the content: `PopupStage.buttonDrop`).
@MainActor func popupTransition(_ anchor: UnitPoint, reduceMotion: Bool, drop: CGFloat = 0) -> AnyTransition {
    if reduceMotion { return .opacity }
    return .modifier(active: PopupGrowth(scale: popupStartScale, anchor: anchor, drop: drop),
                     identity: PopupGrowth(scale: 1, anchor: anchor, drop: drop)).combined(with: .opacity)
}

/// A popup drawn at `scale` about the point `drop` under its `anchor` corner.
private struct PopupGrowth: ViewModifier {
    let scale: CGFloat
    let anchor: UnitPoint
    let drop: CGFloat

    func body(content: Content) -> some View {
        content.scaleEffect(scale, anchor: anchor).offset(y: (1 - scale) * drop)
    }
}

/// A popup at the pull's progress (`PopupPull`; 1 while no finger pulls it): grown from its corner and faded in,
/// as `popupTransition` brings it, by the finger's position (`motion`: `PopupMotion`). Reduce Motion: faded only.
struct PopupProgress: ViewModifier {
    let progress: CGFloat
    let anchor: UnitPoint
    let reduceMotion: Bool
    let motion: Animation?
    /// It grows from that far under its corner (`popupTransition`).
    var drop: CGFloat = 0

    func body(content: Content) -> some View {
        let p = min(max(progress, 0), 1)
        content
            .modifier(PopupGrowth(scale: reduceMotion ? 1 : popupStartScale + (1 - popupStartScale) * p, anchor: anchor, drop: drop))
            .opacity(Double(p))
            .animation(motion, value: p)
            .allowsHitTesting(p > 0)
    }
}

/// Pull down on (or tap) the tab capsule (design: Tabs › iPhone 3/3): one
/// row per tab in Herdr's order, then a "+" capsule for a new tab; tap to
/// switch. With more tabs than it shows, it opens with the current tab's row
/// in view (`TabListOpening`). Under them, past a hairline, the pane
/// switcher's Recent Workspaces (`RecentSection`), which take no part in the
/// tabs' order. During a drag down from the capsule the list follows the
/// finger both ways, the row or recent capsule under the finger is marked, and
/// letting go there picks it (TabCapsule). In the list at rest a long press
/// lifts a tab row (drawn opaque, with a shadow) and a drag carries it to
/// another place, the rows making room as it goes (`TabListReorder`); the
/// release moves the tab there (`tab.move`), the new order shown until the
/// catalog brings it (`TabOrderHold`). Where the runtime cannot move it, the
/// row lifts a little and settles back, the reason in the notice. VoiceOver:
/// Move Up and Move Down on each row.
struct TabList: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    let tabs: [TabInfo]
    let current: String
    let stage: PopupStage
    let reduceMotion: Bool
    /// How far in front it is (`PopupProgress`), and how that moves.
    let progress: CGFloat
    let motion: Animation?
    /// The tab row the finger carries, and the order a release committed until the catalog brings it.
    @State private var carry: TabListReorder?
    @State private var hold = TabOrderHold()
    /// The rows' scroll: where it is, and what moves it under a row held near the list's top or bottom.
    @State private var scroll = ScrollPosition(edge: .top)
    @State private var scrolled = ListScroll()
    @State private var edge = ListEdge()
    /// The rows were laid out once and scrolled to the current tab's row (`showCurrent`).
    @State private var opened = false
    @Environment(\.theme) private var theme

    /// A tab row's height, the room between two rows, and the room around them all.
    static let rowHeight: CGFloat = 52
    static let spacing: CGFloat = 6
    static let padding: CGFloat = 8
    /// How long a finger rests on a row before it lifts.
    static let liftAfter = 0.4
    /// How much a lifted row grows, and one the runtime cannot move.
    static let liftScale: CGFloat = 1.04
    static let refusedLiftScale: CGFloat = 1.015

    var body: some View {
        let model = env.model
        let newTab = model.canNewTab(ref)
        let rows = tabs.count + (newTab.isHidden ? 0 : 1)
        let recents = env.recents.columns(current: ref, model: model, chosenGroup: env.nav.group)
        VStack(spacing: 0) {
            // The tabs scroll; on a short screen they give up height first (the recent capsules keep theirs).
            ScrollView {
                VStack(spacing: Self.spacing) {
                    ForEach(shown) { t in row(t) }
                    if !newTab.isHidden { add(newTab) }
                }
                .padding(Self.padding)
            }
            .scrollPosition($scroll)
            .onScrollGeometryChange(for: ListScroll.self) { g in
                ListScroll(offset: g.contentOffset.y + g.contentInsets.top, content: g.contentSize.height, height: g.containerSize.height)
            } action: { _, s in
                scrolled = s
                if !opened, s.height > 0, s.content > 0 {
                    opened = true
                    showCurrent(in: s)
                }
            }
            // A carried row moves the rows itself (near an edge).
            .scrollDisabled(carry != nil)
            .scrollBounceBehavior(.basedOnSize)
            .frame(maxHeight: min(CGFloat(rows) * (Self.rowHeight + Self.spacing) + 2 * Self.padding, 460))
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PopupStage.space)) } action: { stage.list = $0 }
            if !recents.isEmpty {
                Divider().padding(.horizontal, 16)
                RecentSection(env: env, columns: recents, place: .tabList, stage: stage, reduceMotion: reduceMotion)
                    .padding(.horizontal, 8)
                    .padding(.top, 10)
                    .padding(.bottom, 8)
            }
        }
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 26, style: .continuous))
        .padding(.horizontal, 12)
        .padding(.top, 52)
        .gesture(DragGesture(minimumDistance: 20).onEnded { v in if carry == nil, v.translation.height < -40 { close() } })
        .modifier(PopupProgress(progress: progress, anchor: .top, reduceMotion: reduceMotion, motion: motion))
        .transition(popupTransition(.top, reduceMotion: reduceMotion))
        .accessibilityAddTraits(.isModal)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tablist")
        .onChange(of: tabs.map(\.id)) { _, ids in
            // The catalog brought the committed order (or other tabs): it is drawn as it is.
            hold.catalog(ids)
            // Tabs added or closed under a carried row: it settles back, nothing is sent.
            if let c = carry, Set(ids) != Set(c.ids) { drop(commit: false) }
        }
        .onDisappear { stage.rows = [:]; stage.list = .null; edge.link.stop() }
    }

    /// The tabs in the order drawn: the catalog's, or the order a release committed while its `tab.move` is on
    /// its way.
    private var shown: [TabInfo] {
        let ids = hold.shown(tabs.map(\.id))
        guard ids != tabs.map(\.id) else { return tabs }
        let byId = Dictionary(tabs.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        return ids.compactMap { byId[$0] }
    }

    /// The rows making room for a carried row, and a dropped row going to its place: the tab strip's spring.
    private var slide: Animation? { reduceMotion ? nil : .spring(duration: 0.25) }

    /// The list opened (by a tap, or pulled out of the tab capsule) with more rows than it shows: the rows scrolled
    /// at once, without animation, by the least that shows the current tab's row whole (`TabListOpening`). The
    /// rows' frames follow, so a finger pulling the list out lets go on the row it is over.
    private func showCurrent(in s: ListScroll) {
        let y = TabListOpening.scroll(index: shown.firstIndex { $0.id == current }, rowHeight: Double(Self.rowHeight),
                                      spacing: Double(Self.spacing), padding: Double(Self.padding),
                                      content: Double(s.content), height: Double(s.height))
        guard y > 0 else { return }
        var t = Transaction(animation: nil)
        t.disablesAnimations = true
        withTransaction(t) { scroll.scrollTo(y: CGFloat(y)) }
    }

    /// A tab's row: a tap switches to it; a long press lifts it to be carried (not while a finger pulls the list
    /// out of the tab capsule: that finger picks a row by letting go on it).
    private func row(_ t: TabInfo) -> some View {
        let model = env.model, mid = ref.machineId
        let carried = carry?.tab == t.id
        let lift: CGFloat = carried && !reduceMotion ? (carry?.movable == true ? Self.liftScale : Self.refusedLiftScale) : 1
        return bar(t, lifted: carried)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PopupStage.space)) } action: { stage.rows[t.id] = $0 }
            .scaleEffect(lift)
            .offset(y: shift(t.id))
            .zIndex(carried ? 1 : 0)
            // The rows making room move with a spring as the carried row's place changes; the carried row follows
            // the finger, and lifts and settles with a spring of its own.
            .animation(slide, value: carried ? -1 : carry?.slide.to ?? -1)
            .animation(reduceMotion ? nil : .spring(duration: 0.2), value: carried)
            // The tap ahead of the long press: behind it (exclusively after it, or as the outer gesture) a quick
            // tap never reached it. The long press is UIKit's (`RowLift`): a SwiftUI long press followed by a drag
            // held the list still under a finger that moved before the row lifted.
            .onTapGesture { pick(t) }
            .gesture(RowLift(after: Self.liftAfter, enabled: stage.pull == nil, began: { self.lift(t) },
                             moved: { dy, at in self.carried(dy: dy, at: at) }, ended: { commit in drop(commit: commit) }))
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { pick(t) }
            .accessibilityActions {
                if model.canMoveTab(mid, t.id, left: true).isEnabled {
                    Button(PL10n.t("tab.moveUp")) { move(t, up: true) }
                }
                if model.canMoveTab(mid, t.id, left: false).isEnabled {
                    Button(PL10n.t("tab.moveDown")) { move(t, up: false) }
                }
            }
            .accessibilityIdentifier("tablist.\(t.label)")
            .accessibilityValue(stage.hover == t.id ? "target" : "")
    }

    /// How far the row of `id` is drawn from its place: the carried row and the rows making room for it.
    private func shift(_ id: String) -> CGFloat {
        guard let c = carry, let i = c.ids.firstIndex(of: id) else { return 0 }
        return CGFloat(c.shift(i))
    }

    private func pick(_ t: TabInfo) {
        env.model.window.selectTab(t.id, in: t.workspaceId)
        close()
    }

    /// The finger rested on the row: it lifts. Where the runtime cannot move the tab it lifts only a little and
    /// the notice says why.
    private func lift(_ t: TabInfo) {
        let m = env.model
        let ids = shown.map(\.id)
        let heights = ids.map { Double(stage.rows[$0]?.height ?? Self.rowHeight) }
        guard let c = TabListReorder(tab: t.id, ids: ids, heights: heights, spacing: Double(Self.spacing),
                                     scroll: Double(scrolled.offset), availability: m.canSlideTab(ref.machineId, t.id))
        else { return }
        carry = c
        stage.ticker.begin(on: c.place)
        if let why = c.refusal { m.commands.toasts.show(.info, why, key: "tablist.move") }
    }

    /// The carried row under the finger, the list's scroll since the lift taken into account: a selection tick
    /// each time it takes another place; near the list's top or bottom the list scrolls under it.
    private func carried(dy: CGFloat, at p: CGPoint) {
        guard var c = carry else { return }
        edge.last = (dy, p)
        c.move(dy: Double(dy), scroll: Double(scrolled.offset))
        if c != carry { carry = c }
        stage.ticker.over(c.place)
        if c.movable { scrollAtEdge() }
    }

    /// How fast the rows scroll under a carried row the finger holds at `p` (`TabListReorder.scrollSpeed`).
    private func edgeSpeed(at p: CGPoint) -> Double {
        TabListReorder.scrollSpeed(y: Double(p.y - stage.list.minY), height: Double(stage.list.height),
                                   content: Double(scrolled.content), scroll: Double(scrolled.offset))
    }

    /// Held near the list's top or bottom, with rows past it: the list scrolls a frame at a time while the
    /// finger is there, the row staying under it.
    private func scrollAtEdge() {
        guard !edge.scrolling, let last = edge.last, edgeSpeed(at: last.at) != 0 else { return }
        edge.scrolling = true
        edge.link.start { dt in
            guard carry?.movable == true, let last = edge.last else { edge.scrolling = false; return true }
            let speed = edgeSpeed(at: last.at)
            let y = TabListReorder.scrolled(Double(scrolled.offset), speed: speed, dt: dt,
                                            height: Double(scrolled.height), content: Double(scrolled.content))
            guard speed != 0, y != Double(scrolled.offset) else { edge.scrolling = false; return true }
            scroll.scrollTo(y: CGFloat(y))
            scrolled.offset = CGFloat(y)
            carried(dy: last.dy, at: last.at)
            return false
        }
    }

    /// The carried row let go (`commit`) or its touch taken away: it goes to the place it is over. Let go over
    /// another place than its own: one `tab.move`, the new order drawn until the catalog brings it.
    private func drop(commit: Bool) {
        edge.link.stop()
        edge.scrolling = false
        stage.ticker.end()
        guard let c = carry else { return }
        let move = commit ? c.commit : nil
        var number = 0
        withAnimation(slide) {
            if move != nil { number = hold.hold(c.order) }
            carry = nil
        }
        if let move { send(move, hold: number) }
    }

    /// Sends `tab.move` for a committed order (hold `number`): a failed or refused move lets the hold go (the
    /// notice says why) and the runtime's order is drawn again; so does `TabOrderHold.settle` without the
    /// catalog bringing it.
    private func send(_ move: TabSlide.Move, hold number: Int) {
        let m = env.model, mid = ref.machineId
        Task {
            let sent = await m.moveTab(mid, move.tab, before: move.before)
            if sent { try? await Task.sleep(for: TabOrderHold.settle) }
            withAnimation(slide) { hold.release(number) }
        }
    }

    /// VoiceOver's Move Up and Move Down: the tab past the row above or below it (the Mac's Move Left and Move Right).
    private func move(_ t: TabInfo, up: Bool) {
        let m = env.model, mid = ref.machineId
        Task { await m.moveTab(mid, t.id, left: up) }
    }

    /// The "+" at the foot: a capsule like a tab's, for a new tab in this workspace.
    private func add(_ availability: Availability) -> some View {
        let m = env.model, ws = ref
        let hover = stage.hover == PopupStage.newTabRow
        return Button {
            close()
            Task { await m.newTab(in: ws) }
        } label: {
            Image(systemName: "plus").font(.system(size: 17, weight: .semibold)).foregroundStyle(theme.color(.link))
                .frame(maxWidth: .infinity)
                .frame(height: 52)
                .background(Capsule().fill(theme.color(.text).opacity(hover ? 0.12 : 0.05)))
                .contentShape(Capsule())
                .overlay(Capsule().strokeBorder(theme.color(.link), lineWidth: hover ? 2 : 0).allowsHitTesting(false))
        }
        .buttonStyle(.plain)
        .disabled(!availability.isEnabled)
        .opacity(availability.isEnabled ? 1 : 0.45)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PopupStage.space)) } action: { f in
            if availability.isEnabled { stage.rows[PopupStage.newTabRow] = f } else { stage.rows[PopupStage.newTabRow] = nil }
        }
        .accessibilityLabel(PL10n.t("tab.newTab"))
        .accessibilityHint(availability.reason ?? "")
        .accessibilityIdentifier("tablist.add")
    }

    /// A tab's row. `lifted`: carried; its fill is drawn over the canvas, so the row it passes over does not show
    /// through it, with the lifted shadow under it (also with Reduce Motion: a shadow does not move).
    private func bar(_ t: TabInfo, lifted: Bool) -> some View {
        let model = env.model
        let facts = t.paneIds.map { PaneFacts(model: model, machineId: ref.machineId, paneId: $0) }
        let attention = facts.contains(where: \.attention)
        let lead = facts.first(where: \.attention) ?? facts.first(where: { $0.agentKind != nil }) ?? facts.first
        var line = lead?.status ?? ""
        if t.paneIds.count > 1 { line = PL10n.count("tab.panes", t.paneIds.count) + (line.isEmpty ? "" : " · \(line)") }
        let on = t.id == current
        let hover = stage.hover == t.id
        return HStack(spacing: 10) {
            if attention { Circle().fill(theme.color(.attention)).frame(width: 8, height: 8) }
            else if t.muted { MutedMark() }
            VStack(alignment: .leading, spacing: 2) {
                Text(t.label).font(.system(size: 15, weight: .semibold)).foregroundStyle(theme.color(.text))
                Text(line).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer()
            if t.paneIds.count > 1 {
                MiniMap(rects: PaneMap.rects(t.layout, paneIds: t.paneIds, gap: 0.08),
                        current: model.window.focusedPane(in: t) ?? "")
                    .frame(width: 22, height: 22)
                    .padding(4)
                    .background(RoundedRectangle(cornerRadius: 7).fill(theme.color(.nativeCanvas)))
            }
        }
        .padding(.horizontal, 16)
        .frame(height: 52)
        .background(Capsule().fill(on ? theme.color(.link).opacity(0.14) : theme.color(.text).opacity(hover ? 0.12 : 0.05)))
        .background {
            if lifted { Capsule().fill(theme.color(.nativeCanvas)).yahuiShadow(.sidebarSelectionLifted) }
        }
        .contentShape(Capsule())
        .overlay(Capsule().strokeBorder(theme.color(.link), lineWidth: on || hover ? 2 : 0).allowsHitTesting(false))
        .scaleEffect(hover && !reduceMotion ? 1.02 : 1)
        .animation(.spring(duration: 0.2), value: hover)
    }

    private func close() { withAnimation(.spring(duration: 0.3)) { env.nav.tabListOpen = false } }
}

/// The tab list's rows scrolled: how far (0 at their top), how tall they are, and how tall the list is on screen.
private struct ListScroll: Equatable {
    var offset: CGFloat = 0
    var content: CGFloat = 0
    var height: CGFloat = 0
}

/// Where the finger carrying a tab row is, and the frames that scroll the list under it (read and written by the
/// gesture; a write redraws nothing).
@MainActor private final class ListEdge {
    let link = FrameLink()
    /// How far the finger went down since the row lifted, and where it is.
    var last: (dy: CGFloat, at: CGPoint)?
    var scrolling = false
}

/// A finger resting on a tab row (UIKit's long press): once it has rested `after` seconds the row lifts (`began`);
/// then it follows the finger (`moved`: how far down since the lift, and where the finger is in the pane screen's
/// space), and the release (`ended(true)`) or the touch taken away (`ended(false)`) ends it. A finger that moves
/// before that is the list's scroll.
private struct RowLift: UIGestureRecognizerRepresentable {
    let after: TimeInterval
    /// Off while a finger pulls the list out of the tab capsule (that finger picks a row by letting go on it).
    let enabled: Bool
    let began: () -> Void
    let moved: (_ dy: CGFloat, _ at: CGPoint) -> Void
    let ended: (_ commit: Bool) -> Void

    func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator { Coordinator() }

    func makeUIGestureRecognizer(context: Context) -> UILongPressGestureRecognizer {
        let r = UILongPressGestureRecognizer()
        r.minimumPressDuration = after
        r.isEnabled = enabled
        return r
    }

    func updateUIGestureRecognizer(_ r: UILongPressGestureRecognizer, context: Context) {
        r.minimumPressDuration = after
        if r.isEnabled != enabled { r.isEnabled = enabled }
    }

    func handleUIGestureRecognizerAction(_ r: UILongPressGestureRecognizer, context: Context) {
        let p = context.converter.location(in: .named(PopupStage.space))
        switch r.state {
        case .began:
            context.coordinator.start = p
            began()
        case .changed: moved(p.y - context.coordinator.start.y, p)
        case .ended: ended(true)
        case .cancelled: ended(false)
        default: break
        }
    }

    final class Coordinator { var start = CGPoint.zero }
}

/// The pane switcher (design: Pane plates › iPhone 1/3): the map grown into
/// a panel, one tile per pane in the tab's layout; tap a tile to switch, long
/// press for Show Chat / Show Terminal and the pane's Split Right, Split Down,
/// Rename Pane…, Mute Pane and Close Pane. Under the layout, the Recent Workspaces
/// (`RecentSection`, the tab list's too). During a drag from the pane button
/// the switcher follows the finger both ways, the tile or capsule under the
/// finger is marked, and letting go there switches.
struct PaneSwitcher: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    let tab: TabInfo
    let current: String
    let stage: PopupStage
    let reduceMotion: Bool
    /// How far in front it is (`PopupProgress`), and how that moves.
    let progress: CGFloat
    let motion: Animation?
    @Environment(\.theme) private var theme

    private var machineId: String { ref.machineId }

    /// The panel's top: under the top row.
    static let top: CGFloat = 52

    var body: some View {
        let model = env.model
        let rects = PaneMap.rects(tab.layout, paneIds: tab.paneIds, gap: 0.035)
        let columns = env.recents.columns(current: ref, model: model, chosenGroup: env.nav.group)
        let hasRecents = !columns.isEmpty
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text(tab.label).font(.subheadline.weight(.semibold))
                Text("· " + PL10n.count("tab.panes", tab.paneIds.count)).font(.subheadline).foregroundStyle(.secondary)
                Spacer()
                Button(PL10n.t("pane.done")) { close() }.font(.subheadline).accessibilityIdentifier("switcher.done")
            }
            GeometryReader { g in
                ForEach(rects, id: \.0) { id, r in
                    tile(id).frame(width: r.w * g.size.width, height: r.h * g.size.height)
                        .position(x: r.midX * g.size.width, y: r.midY * g.size.height)
                }
            }
            // A little shorter with the recent capsules under it, so the panel fits a small phone.
            .frame(height: hasRecents ? 250 : 300)
            if hasRecents {
                RecentSection(env: env, columns: columns, place: .paneSwitcher, stage: stage, reduceMotion: reduceMotion)
                    .padding(.top, 2)
            }
            Text(PL10n.t("pane.switch.hint")).font(.caption).foregroundStyle(.secondary).frame(maxWidth: .infinity)
        }
        .padding(14)
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 26, style: .continuous))
        .padding(.horizontal, 12)
        .padding(.top, Self.top)
        .gesture(DragGesture(minimumDistance: 20).onEnded { v in if v.translation.height < -40 { close() } })
        .modifier(PopupProgress(progress: progress, anchor: stage.buttonCorner, reduceMotion: reduceMotion, motion: motion,
                                drop: stage.buttonDrop(below: Self.top)))
        .transition(popupTransition(stage.buttonCorner, reduceMotion: reduceMotion, drop: stage.buttonDrop(below: Self.top)))
        .accessibilityAddTraits(.isModal)
        .onChange(of: model.refreshCount) { _, _ in if tab.paneIds.isEmpty { close() } }
        .onDisappear { stage.tiles = [:] }
    }

    private func tile(_ id: String) -> some View {
        let model = env.model
        let f = PaneFacts(model: model, machineId: machineId, paneId: id)
        let on = id == current
        let hover = stage.hover == id
        let toggle = model.canToggleChat(machineId, id)
        return Button {
            model.window.focusPane(id, in: tab.id)
            close()
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                HStack {
                    Spacer()
                    if f.attention { Circle().fill(theme.color(.attention)).frame(width: 8, height: 8) }
                    else if f.muted { MutedMark() }
                }
                Spacer(minLength: 0)
                Text(f.title).font(.subheadline.weight(.semibold)).lineLimit(2)
                    .foregroundStyle(on ? theme.color(.nativeCanvas) : theme.color(.text))
                HStack(spacing: 4) {
                    if f.agentKind != nil { AgentMark(kind: f.agentKind, size: 11) }
                    Text(f.status).font(.caption2).lineLimit(1)
                }
                .foregroundStyle(on ? theme.color(.nativeCanvas).opacity(0.85) : theme.color(.secondary))
            }
            .padding(10)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 14).fill(on ? theme.color(.link) : theme.color(.text).opacity(hover ? 0.16 : 0.06)))
            .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(hover ? theme.color(.link) : theme.color(.neutralBorder), lineWidth: hover ? 2.5 : (on ? 0 : 1)))
            .scaleEffect(hover && !reduceMotion ? 1.03 : 1)
            .animation(.spring(duration: 0.2), value: hover)
        }
        .buttonStyle(.plain)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PopupStage.space)) } action: { stage.tiles[id] = $0 }
        .contextMenu {
            if toggle.isEnabled {
                let mode = model.paneMode(machineId, id)
                Button(mode == .chat ? PL10n.t("pane.showTerminal") : PL10n.t("pane.showChat"),
                       systemImage: mode == .chat ? MenuSymbol.showTerminal : MenuSymbol.showChat) {
                    env.setMode(mode == .chat ? .terminal : .chat, machineId, id)
                    model.window.focusPane(id, in: tab.id)
                    close()
                }
            } else if let why = toggle.reason {
                Text(why)
            }
            // The pane menu's own commands, on this pane (the long-pressed one, shown or not).
            let commands = PaneCommands.switcherMenu(model, machineId, id)
            if !commands.isEmpty { Divider() }
            ForEach(commands) { c in
                Button(role: c.destructive ? .destructive : nil) {
                    close()
                    c.run()
                } label: {
                    Label {
                        Text(c.title)
                        if let why = c.availability.reason { Text(why) }
                    } icon: {
                        Image(systemName: c.icon)
                    }
                }
                .disabled(!c.availability.isEnabled)
                .accessibilityIdentifier("switcher.menu.\(c.id)")
            }
        }
        .accessibilityIdentifier("switcher.tile.\(f.title)")
        .accessibilityValue(hover ? "target" : "")
    }

    private func close() { withAnimation(.spring(duration: 0.3)) { env.nav.paneSwitcherOpen = false } }
}

/// The workspaces shown last on this device (RecentWorkspaces), under the pane
/// switcher's layout and the tab list's tabs: "Recent Workspaces" (one column),
/// or, when this workspace is in a Workspace Group with recent workspaces to
/// show (`RecentWorkspaces.Columns.group`), the group's beside it. A
/// capsule opens its workspace on the pane it showed last; the popup it is in
/// (`place`) lets a drag from its button or capsule end on it (`PopupStage`).
struct RecentSection: View {
    let env: PhoneEnvironment
    let columns: RecentWorkspaces.Columns
    let place: PopupStage.Place
    let stage: PopupStage
    let reduceMotion: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            column("all", title: PL10n.t("pane.recent"), columns.all)
            if let g = columns.group { column("group", title: g.name, columns.inGroup) }
        }
        .onDisappear { stage.forgetCapsules(in: place) }
    }

    /// A column of recent capsules under its title ("Recent Workspaces", or the group's name).
    private func column(_ key: String, title: String, _ entries: [RecentWorkspaces.Entry]) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary).lineLimit(1)
                .padding(.leading, 6)
                .accessibilityAddTraits(.isHeader)
            ForEach(entries, id: \.workspace) { e in capsule(key, e) }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("\(place.rawValue).recent.\(key)")
    }

    /// A recent workspace: its name and its machine's (and runtime's, when the machine runs more than
    /// one) and, when the pane it opens on runs an agent, that
    /// agent's mark and state (the tiles' own facts).
    private func capsule(_ column: String, _ entry: RecentWorkspaces.Entry) -> some View {
        let model = env.model
        let ws = entry.workspace
        let key = PopupStage.capsuleKey(place, column, ws)
        let facts = env.recents.paneToOpen(ws, model: model).map { PaneFacts(model: model, machineId: ws.machineId, paneId: $0) }
        let agent = facts?.agentKind != nil ? facts : nil
        let hover = stage.hover == key
        return Button {
            withAnimation(.spring(duration: 0.3)) { env.recents.open(ws, model: model, nav: env.nav) }
        } label: {
            HStack(spacing: 8) {
                if let agent { AgentMark(kind: agent.agentKind, size: 14) }
                VStack(alignment: .leading, spacing: 1) {
                    // The name keeps its room; the machine's is cut first, the runtime stays whole.
                    HStack(alignment: .firstTextBaseline, spacing: 5) {
                        Text(entry.name).font(.subheadline.weight(.semibold)).foregroundStyle(theme.color(.text)).lineLimit(1)
                            .layoutPriority(1)
                        RuntimeLabelText(entry.label).font(.subheadline).foregroundStyle(theme.color(.secondary))
                    }
                    if let agent { Text(agent.status).font(.caption2).foregroundStyle(.secondary).lineLimit(1) }
                }
                Spacer(minLength: 0)
                if facts?.attention == true { Circle().fill(theme.color(.attention)).frame(width: 7, height: 7) }
            }
            .padding(.horizontal, 14)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .background(Capsule().fill(theme.color(.text).opacity(hover ? 0.12 : 0.05)))
            .contentShape(Capsule())
            .overlay(Capsule().strokeBorder(theme.color(.link), lineWidth: hover ? 2 : 0).allowsHitTesting(false))
            .scaleEffect(hover && !reduceMotion ? 1.02 : 1)
            .animation(.spring(duration: 0.2), value: hover)
        }
        .buttonStyle(.plain)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PopupStage.space)) } action: { stage.capsules[key] = ($0, ws) }
        .accessibilityIdentifier("\(place.rawValue).recent.\(column).\(entry.name)")
        .accessibilityValue(hover ? "target" : "")
    }
}

extension PaneMenu.Item {
    /// A command the pane switcher's long-press menu shares (PaneCommands).
    init(_ c: PaneCommand, group: Int = 0) {
        self.init(id: c.id, title: c.title, icon: c.icon, availability: c.availability, destructive: c.destructive, group: group, run: c.run)
    }

    /// An action entry of the shared pane menu (`PaneMenuContent`), its action run as the iPad's ••• runs it
    /// (`AppModel.run`); nil for a submenu or an entry without a symbol.
    @MainActor init?(_ e: PaneMenuEntry, group: Int, run: @escaping @MainActor (PaneMenuAction) -> Void) {
        guard case .action(let action) = e.kind, let icon = e.symbol else { return nil }
        self.init(id: e.id, title: e.title, icon: icon, availability: e.availability, destructive: e.destructive, group: group) {
            run(action)
        }
    }
}

/// The pane button's menu: the tab's and the pane's commands,
/// the same the Mac offers (its availability: a command the source does not
/// have is left out; one it cannot run now is shown dimmed with the reason).
struct PaneMenu: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    let tab: TabInfo
    let pane: String
    let stage: PopupStage
    let reduceMotion: Bool
    @Environment(\.theme) private var theme

    /// The menu's top: under the top row.
    static let top: CGFloat = 52

    struct Item: Identifiable {
        let id: String
        let title: String
        let icon: String
        let availability: Availability
        var destructive = false
        /// Items of one group sit together; a divider between groups.
        var group = 0
        let run: @MainActor () -> Void
    }

    var items: [Item] {
        let m = env.model, mid = ref.machineId
        // After a jump to a Herdr address in a message: back to the pane the user was on (PaneJump.swift), first.
        let back: [Item] = env.nav.offersJumpBack(model: m) ? [
            Item(id: "returnFromJump", title: PL10n.t("pane.menu.returnFromJump"), icon: "arrow.uturn.backward", availability: .enabled,
                 group: -1) { [env] in
                env.nav.returnFromJump(model: m)
            }
        ] : []
        var out: [Item] = back + [
            Item(id: "newTab", title: PL10n.t("pane.menu.newTab"), icon: ShortcutCommand.newTab.symbol, availability: m.canNewTab(ref)) {
                Task { await m.newTab(in: ref) }
            },
            Item(PaneCommands.splitRight(m, mid, pane)),
            Item(PaneCommands.splitDown(m, mid, pane)),
            // An idle shell pane: start an agent in it (the agent choice without Shell).
            Item(id: "startAgent", title: L10n.t("menu.startAgent"), icon: MenuSymbol.startAgent, availability: m.canStartAgent(mid, pane)) {
                m.openStartAgent(mid, pane)
            },
        ]
        let toggle = m.canToggleChat(mid, pane)
        let chat = m.paneMode(mid, pane) == .chat
        out.append(Item(id: chat ? "toTUI" : "toGUI", title: PL10n.t(chat ? "pane.menu.toTUI" : "pane.menu.toGUI"),
                        icon: chat ? MenuSymbol.showTerminal : MenuSymbol.showChat, availability: toggle, group: 1) { [env] in
            env.setMode(chat ? .terminal : .chat, mid, pane)
        })
        // A chat drawn by ZeroKit: find in it (its bar takes the message box's place).
        if chat, m.chatRenderer(mid, pane) == .zerokit {
            out.append(Item(id: "find", title: PL10n.t("pane.menu.find"), icon: "magnifyingglass", availability: .enabled, group: 1) {
                ZeroKitChatRegistry.shared.controller(machineId: mid, paneId: pane, model: m).touchFind.open()
            })
        }
        // Changes…: when the workspace is a repository with changes (uncommitted or on the branch).
        if let c = m.changesModel(machineId: mid, workspaceId: ref.workspaceId), let s = c.status,
           s.counts.uncommitted > 0 || (s.counts.branch ?? 0) > 0 {
            let n = Int(s.counts.uncommitted)
            out.append(Item(id: "changes", title: n > 0 ? L10n.t("changes.menuCount", n) : L10n.t("changes.menu"), icon: "plusminus",
                            availability: .enabled, group: 1) { [env, ref] in
                env.changesSheet = ref
            })
        }
        out.append(Item(id: "switchPane", title: PL10n.t("pane.menu.switchPane"), icon: "square.grid.2x2", availability: .enabled,
                        group: 2) { [env] in
            env.nav.paneSwitcherOpen = true
        })
        // The names (Herdr's pane.rename and tab.rename): the new one in an alert (PaneScreen).
        out.append(Item(PaneCommands.renamePane(m, mid, pane), group: 3))
        out.append(Item(id: "renameTab", title: PL10n.t("pane.menu.renameTab"), icon: "character.cursor.ibeam",
                        availability: m.canRenameTab(mid, tab.id), group: 3) { [tab] in
            m.beginRename(.tab, machineId: mid, id: tab.id)
        })
        // The status alerts of the pane's terminal and of the whole tab (each names what it does now).
        out.append(Item(PaneCommands.mutePane(m, mid, pane), group: 4))
        out.append(Item(PaneCommands.muteTab(m, mid, tab.id), group: 4))
        // Where the pane has a Herdr address: after Mute Pane and before Close Pane, as in the Mac's and the iPad's menu.
        if let e = PaneCommands.copyHerdrAddress(m, mid, pane),
           let copy = Item(e, group: 4, run: { [tab, pane] action in m.run(action, machineId: mid, tab: tab, paneId: pane) }) {
            out.append(copy)
        }
        out.append(Item(PaneCommands.closePane(m, mid, pane), group: 5))
        out.append(Item(id: "closeTab", title: PL10n.t("pane.menu.closeTab"), icon: "xmark.rectangle", availability: m.canCloseTab(mid, tab.id),
                        destructive: true, group: 5) {
            Task { await m.requestCloseTab(mid, tab.id) }
        })
        return out.filter { !$0.availability.isHidden }
    }

    var body: some View {
        let list = self.items
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(list.enumerated()), id: \.element.id) { i, item in
                if i > 0, list[i - 1].group != item.group {
                    Divider().padding(.horizontal, 10)
                }
                row(item)
            }
        }
        .padding(.vertical, 6)
        .frame(width: 250)
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
        .frame(maxWidth: .infinity, alignment: stage.buttonEdge)
        .padding(.horizontal, 12)
        .padding(.top, Self.top)
        .transition(popupTransition(stage.buttonCorner, reduceMotion: reduceMotion, drop: stage.buttonDrop(below: Self.top)))
        .accessibilityAddTraits(.isModal)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("pane.menu")
    }

    private func row(_ item: Item) -> some View {
        let enabled = item.availability.isEnabled
        return Button {
            withAnimation(.spring(duration: 0.3)) {
                env.nav.paneMenuOpen = false
                item.run()
            }
        } label: {
            HStack(spacing: 12) {
                Image(systemName: item.icon).frame(width: 22)
                    .foregroundStyle(item.destructive ? theme.color(.danger) : theme.color(.link))
                VStack(alignment: .leading, spacing: 1) {
                    Text(item.title).foregroundStyle(item.destructive ? theme.color(.danger) : theme.color(.text))
                    if let why = item.availability.reason {
                        Text(why).font(.caption2).foregroundStyle(.secondary).lineLimit(2)
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 16)
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.45)
        .accessibilityIdentifier("pane.menu.\(item.id)")
    }
}
#endif
