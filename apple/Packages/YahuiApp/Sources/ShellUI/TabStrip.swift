import AppState
import DesignSystem
import PaneLayout
import SharedUI
import SwiftUI

// Ported from the old app's MacUI/TabStrip.swift, TabCapsule.swift and
// TabWidth.swift: the model is now AppModel's tabs (TabInfo) and the product
// actions; rename is inline on double-click; reordering is a drag in which the
// other tabs make room live and the release submits `tab.move` (the strip holds
// the new order until the catalog brings it).

/// The tab bar: Toggle Sidebar while the sidebar is hidden (always by touch), the selected
/// workspace's tabs in one Liquid Glass capsule, then round glass New Tab
/// and, while the inspector is hidden, Show Inspector buttons, all in one glass container.
///
/// Where the system keeps its bar on the window's side beside this row (a foldable iPhone's inner screen held
/// wide), New Tab and Show Inspector stand in that bar's room, one under the other from its top, and the capsule
/// has their place in the row (`sideBar`).
struct TabStrip: View {
    let shell: Shell
    @Binding var sidebarVisibility: NavigationSplitViewVisibility
    @Binding var inspectorPresented: Bool
    /// Touch: the window's tab overview (`TabMotion`).
    var motion: TabMotion? = nil
    #if os(iOS)
    @Environment(\.screenPlaces) private var places
    #endif

    private typealias Layout = DesignTokens.Layout
    private var model: AppModel { shell.model }

    /// The system's bar on the side this row ends at, when it lies beside the row (past the end of `row`, the
    /// row's own space) and has the room for the row's `count` end buttons: their middles there, in the window's
    /// coordinates.
    private func sideBar(row: GeometryProxy, count: Int) -> [CGPoint]? {
        #if os(iOS)
        guard let bar = places.sideBar, bar.onRight, bar.frame.minX >= row.frame(in: .global).maxX - 1 else { return nil }
        return bar.middles(count)
        #else
        return nil
        #endif
    }

    /// New Tab, where the workspace takes one.
    @ViewBuilder private var newTab: some View {
        if let ws = model.window.selectedWorkspace, !model.canNewTab(ws).isHidden {
            let a = model.canNewTab(ws)
            let busy = model.isBusy(.workspace, ws.workspaceId, machineId: ws.machineId)
            RoundGlassButton(systemImage: "plus", label: ShortcutCommand.newTab.title, busy: busy, id: "new-tab") {
                Task { await model.newTab(in: ws) }
            }
            .disabled(!a.isEnabled)
            .hoverTip(a.reason)
            .help(a.reason == nil ? [ShortcutCommand.newTab.title, model.shortcuts.chord(.newTab)?.display].compactMap { $0 }.joined(separator: " ") : "")
            // Touch: a pane dropped on ＋ moves to a new tab (its target lies over the container, `NewTabSpot`).
            .anchorPreference(key: NewTabSpot.self, value: .bounds) { $0 }
        }
    }

    /// Show Inspector: while the inspector shows, its toggle is in the inspector's own top strip.
    @ViewBuilder private var showInspector: some View {
        if !inspectorPresented {
            RoundGlassButton(systemImage: "sidebar.right", label: L10n.t("menu.showInspector"), id: "inspector-show") {
                inspectorPresented = true
            }
            .help([L10n.t("menu.showInspector"), model.shortcuts.chord(.toggleInspector)?.display].compactMap { $0 }.joined(separator: " "))
        }
    }

    var body: some View {
        let _ = PerfProbe.count("TabStrip")
        GeometryReader { geometry in
            let detailX = geometry.frame(in: .named(MainWindow.space)).minX
            // Touch: always (the sidebar has no button of its own; no navigation bar above the row).
            let toggleShown = !Platform.isMac || sidebarVisibility == .detailOnly
            // The traffic lights: in a window always, in full screen while the menu bar is revealed.
            let leading = TopRow.tabStripLeading(lightsShown: Platform.isMac && (!shell.windowFullScreen || shell.fullScreenLights != nil),
                                                 detailX: detailX, toggleShown: toggleShown)
            // The end buttons the row has now, and their places in the system's bar on the side, if it has one here.
            let ends = (model.window.selectedWorkspace.map { !model.canNewTab($0).isHidden } == true ? 1 : 0) + (inspectorPresented ? 0 : 1)
            let side = sideBar(row: geometry, count: ends)
            GlassEffectContainer(spacing: Layout.macTabbarSpacing) {
                HStack(spacing: Layout.macTabbarSpacing) {
                    if toggleShown {
                        SidebarToggle(placement: .tabBar, visibility: $sidebarVisibility,
                                      chord: model.shortcuts.chord(.toggleSidebar)?.display)
                    }
                    if model.tabs.isEmpty {
                        Spacer(minLength: 0)
                    } else {
                        // The capsule spans the bar and its tabs share it equally
                        // (design stylesheet: `.mac-tabstrip.capsule{flex:1}`, `.mac-tab{flex:1}`),
                        // so the round buttons follow its end with no gap.
                        TabCapsule(model: model, tabs: model.tabs, selectedID: model.displayedTab?.id, width: .fill, motion: motion)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    if side == nil {
                        newTab
                        showInspector
                    }
                }
                // In the system's bar on the side: down from its top, as the system stacks a bar's own buttons.
                .overlay(alignment: .topLeading) {
                    if let side, let top = side.first {
                        GeometryReader { g in
                            let o = g.frame(in: .global).origin
                            let size = ScreenPlaces.SideBar.buttonSize
                            VStack(spacing: ScreenPlaces.SideBar.pitch - size) {
                                newTab
                                showInspector
                            }
                            .frame(width: size)
                            .offset(x: top.x - size / 2 - o.x, y: top.y - size / 2 - o.y)
                        }
                    }
                }
            }
            // Touch: ＋'s drop target over its place, outside the button and the glass: the drag's hit-test does not
            // reach a target laid inside the round glass button.
            .overlayPreferenceValue(NewTabSpot.self) { spot in
                if let spot {
                    GeometryReader { g in
                        let r = g[spot]
                        Color.clear
                            .frame(width: r.width, height: r.height)
                            .modifier(NewTabDrop(model: model))
                            .offset(x: r.minX, y: r.minY)
                    }
                }
            }
            .padding(.leading, leading)
            #if os(iOS)
            // iPadOS's window controls (top leading): the row starts after them while it is in that corner
            // (the sidebar hidden or lying over it), narrower by as much.
            .containerCornerOffset(.leading, sizeToFit: true)
            #endif
            .padding([.top, .trailing], Layout.macSidebarInset)
            .animation(nil, value: leading)
        }
        .frame(height: Layout.macSidebarInset + Platform.touch(Layout.macTabCapsuleHeight))
        .background { Color.clear.windowDragArea(shell) }
        // Touch: a tab or pane is renamed in the iPhone's alert (with a pointer, in place).
        .modifier(RenameAlert(model: model, enabled: PlateMetrics.current.touch))
    }
}

/// Where ＋ is in the tab bar, for its drop target.
private struct NewTabSpot: SwiftUI.PreferenceKey {
    static var defaultValue: Anchor<CGRect>? { nil }
    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) {
        value = value ?? nextValue()
    }
}

/// A 40pt round glass button after the tab capsule; tinted `link` while active.
struct RoundGlassButton: View {
    let systemImage: String
    let label: String
    var active = false
    var busy = false
    var id: String
    let action: () -> Void
    @Environment(\.theme) private var theme
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        Button(action: action) {
            Group {
                if busy {
                    ProgressView().controlSize(.small)
                } else {
                    Image(systemName: systemImage)
                        .font(.yahui(.macRoundButtonGlyph))
                        .foregroundStyle(theme.color(isEnabled ? (active ? .link : .nativeText) : .nativeTertiary))
                }
            }
            .frame(width: Platform.touch(DesignTokens.Layout.macRoundButton), height: Platform.touch(DesignTokens.Layout.macRoundButton))
            .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .yahuiSurface(.roundButton, in: Circle())
        .pointerLift(in: Circle())
        .accessibilityLabel(label)
        .debugFrame(id)
    }
}

/// A fully rounded Liquid Glass capsule of 32pt tabs.
///
/// Touch (design: Touch › Tabs): 44 pt. A finger that moves sideways from
/// the selected tab carries it along the strip (`TabSlide`: the tabs it
/// passes make room, the release sends one `tab.move`); from another tab or
/// beside the tabs it scrolls the strip (when they all fit, the strip gives a
/// little). A pull down brings the tab overview with the finger (released
/// after it opened fully and moved on: the tile or card under the finger is
/// picked), a push up takes it away. A finger that rests brings the tab menu;
/// a tap selects, a double tap renames. The selected tab keeps
/// `TabWidth.touchMinimum`, the others `touchMinimumUnselected`; when they do
/// not fit the strip scrolls and keeps the selected tab in view.
struct TabCapsule: View {
    let model: AppModel
    let tabs: [TabInfo]
    let selectedID: String?
    let width: TabWidth
    /// Touch: the window's tab overview (nil: the Mac's capsule).
    var motion: TabMotion? = nil
    /// Each tab's frame as read back from the row (its width, height and y; see `frames` for x).
    @State private var measured: [String: CGRect] = [:]
    /// The pointer: the tab being dragged, how far it has moved, and where it would land (an index of `shown`).
    @State private var dragged: String?
    @State private var dragDX: CGFloat = 0
    @State private var dragFrom = 0
    @State private var dragTo = 0
    /// The row's size: with the capsule's padding around it, the area a pointer's release drops a tab in.
    @State private var rowSize: CGSize = .zero
    /// The order a release committed, shown until the catalog brings it (or the move fails).
    @State private var hold = TabOrderHold()
    /// Touch: the strip's visible width, how far it is scrolled (0 or less), and what the finger on it drives.
    @State private var room: CGFloat = 0
    @State private var stripX: CGFloat = 0
    @State private var drive: CapsuleDrive?
    /// Touch: the selected tab carried along the strip, the strip's scroll when it was picked up, and why
    /// it cannot move (under it while the finger is down).
    @State private var carry: TabSlide?
    @State private var carryFrom: CGFloat = 0
    @State private var refusal: String?
    @State private var origin = StripOrigin()
    @GestureState private var touching = false
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var machineId: String { model.window.selectedWorkspace?.machineId ?? "" }
    private func renaming(_ id: String) -> Bool { model.dialogs.rename.map { $0.object == .tab && $0.id == id } ?? false }

    private typealias Layout = DesignTokens.Layout
    static let space = "yahui-tab-capsule"

    /// The tabs in the order drawn: the catalog's, or the order a release committed while it is on its way.
    private var shown: [TabInfo] {
        let ids = hold.shown(tabs.map(\.id))
        guard ids != tabs.map(\.id) else { return tabs }
        let byId = Dictionary(tabs.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        return ids.compactMap { byId[$0] }
    }

    /// Each tab's place in the row: the measured widths laid end to end in the order drawn, as
    /// `TabRowLayout` places them. Not the x read back from geometry: inside the scrolled strip it
    /// moved with each scroll step, and a reveal answering it chased its own scroll without end.
    private var frames: [String: CGRect] { TabStripScroll.lay(shown.map(\.id), measured: measured) }

    /// Neighbours making room, and the dropped tab settling into its place.
    private var slide: Animation? { reduceMotion ? nil : .spring(duration: 0.25) }

    var body: some View {
        let _ = PerfProbe.count("TabCapsule")
        let shown = self.shown
        let touch = PlateMetrics.current.touch
        let strip = touch && motion != nil
        row(shown, touch: touch, strip: strip)
        .onChange(of: tabs.map(\.id)) { _, ids in
            // The catalog brought the committed order (or other tabs): it is shown as is; an older order is not.
            hold.catalog(ids)
            // Tabs added or closed under a carried tab: it springs back, nothing is sent.
            if let c = carry, Set(ids) != Set(c.ids) {
                drive = .ignored
                endCarry(commit: false)
            }
        }
        .onGeometryChange(for: CGSize.self) { $0.size } action: { rowSize = $0 }
        .coordinateSpace(name: Self.space)
        .offset(x: strip ? stripX : 0)
        // Where the row starts in the window when not scrolled (an offset moves only what is drawn).
        .onGeometryChange(for: CGPoint.self) { $0.frame(in: .global).origin } action: { origin.point = $0 }
        .modifier(TouchStrip(on: strip, fade: TabStripScroll.fade(scroll: stripX, room: room, content: contentWidth)) { room = $0 })
        .padding(Layout.macTabCapsulePadding)
        // iPad: the design's 44 pt capsule (touch).
        .frame(height: Platform.touch(Layout.macTabCapsuleHeight))
        .yahuiSurface(.tabCapsule, in: Capsule())
        .simultaneousGesture(touchDrag(shown), including: strip ? .all : .subviews)
        .onChange(of: touching) { _, t in if !t, drive != nil { touchCancelled() } }
        // Touch: the selected tab kept in view (a tap, a new tab, a tab carried along, a narrower window).
        .onChange(of: TabStripScroll.Place(selectedID.flatMap { frames[$0] })) { _, _ in reveal(animated: true) }
        .onChange(of: room) { _, _ in reveal(animated: false) }
        .debugFrame("tab-capsule")
    }

    /// The tabs at the widths `TabWidth` gives them.
    private func row(_ shown: [TabInfo], touch: Bool, strip: Bool) -> some View {
        let draggedWidth = dragged.flatMap { frames[$0]?.width } ?? 0
        let selected = shown.firstIndex { $0.id == selectedID }
        return TabRowLayout(width: width, touch: strip ? (room: room, selected: selected) : nil) {
            // Touch: the selection, drawn once and placed by the row at the selected tab, so a new selection
            // slides it there with the row's spring; it goes with a carried tab, above the tabs it passes.
            if strip, let s = selected {
                SelectionFill(lifted: carry?.tab == shown[s].id && carry?.movable == true)
                    .offset(x: shift(shown[s].id, index: s, draggedWidth: draggedWidth))
                    .zIndex(carry != nil || dragged != nil ? 0.5 : 0)
                    .layoutValue(key: SelectionFillKey.self, value: true)
            }
            ForEach(Array(shown.enumerated()), id: \.element.id) { index, tab in
                tabView(tab, index: index, shown: shown, touch: touch, strip: strip, draggedWidth: draggedWidth)
            }
        }
        // Touch: the selected tab is the wider; a new selection changes two widths with the strip's spring.
        .transaction(value: selectedID) { t in
            if strip, !reduceMotion, t.animation == nil { t.animation = .spring(duration: 0.35, bounce: 0) }
        }
    }

    /// How far the tab `id` (at `index` of the order drawn) is drawn from its place: a carried tab and the tabs
    /// making room for it, or the pointer's dragged tab and its neighbours.
    private func shift(_ id: String, index: Int, draggedWidth: CGFloat) -> CGFloat {
        if let carry {
            carry.ids.firstIndex(of: id).map { CGFloat(carry.shift($0)) } ?? 0
        } else if dragged == id {
            dragDX
        } else if dragged != nil {
            TabReorder.shift(index, from: dragFrom, to: dragTo, draggedWidth: draggedWidth)
        } else {
            0
        }
    }

    private func tabView(_ tab: TabInfo, index: Int, shown: [TabInfo], touch: Bool, strip: Bool, draggedWidth: CGFloat) -> some View {
        let carried = carry?.tab == tab.id
        let shift = self.shift(tab.id, index: index, draggedWidth: draggedWidth)
        let separator = dragged == nil && carry == nil && index > 0 && tab.id != selectedID && shown[index - 1].id != selectedID
        return CapsuleTab(model: model, tab: tab, selected: tab.id == selectedID, touch: touch, ownFill: !strip,
                          lifted: carried && carry?.movable == true) { select(tab) }
            .overlay(alignment: .leading) {
                if separator {
                    Rectangle()
                        .fill(theme.color(.nativeTabSeparator))
                        .frame(width: Layout.macTabSeparatorWidth, height: Layout.macTabSeparatorHeight)
                        .offset(x: -Layout.macTabSeparatorWidth / 2)
                        .allowsHitTesting(false)
                }
            }
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Self.space)) } action: { measured[tab.id] = $0 }
            .offset(x: shift)
            // The tabs making room move with a spring as the carried tab's slot changes; the carried tab
            // follows the finger (its value never changes, so its release keeps the release's spring).
            .animation(slide, value: carried ? -1 : carry?.to ?? -1)
            .zIndex(dragged == tab.id || carried ? 1 : 0)
            // Ahead of the tab's own clicks (select, double-click rename), which otherwise kept the drag
            // from starting; a click that does not move 8 pt is still a click. Touch: the capsule's own
            // gesture carries the selected tab instead (`TabSlide`).
            .highPriorityGesture(reorder(tab), including: touch || renaming(tab.id) ? .subviews : .all)
            .modifier(TouchTabTarget(model: model, tab: tab, ids: shown.map(\.id), touch: touch,
                                     refusal: carried ? refusal : nil))
    }

    /// A tab tapped: it is selected (its panes' looks kept first); with the overview open, it is picked there.
    private func select(_ tab: TabInfo) {
        if let motion, PlateMetrics.current.touch {
            if motion.overview.isOpen { motion.pick(.card(tab.id)); return }
            if tab.id != selectedID { motion.captureShown() }
        }
        model.selectTab(tab)
    }

    /// The strip's width taken by its tabs.
    private var contentWidth: CGFloat { frames.values.map(\.maxX).max() ?? 0 }

    /// Touch: scrolls the strip so the selected tab is whole in view.
    private func reveal(animated: Bool) {
        guard motion != nil, PlateMetrics.current.touch, let id = selectedID, let f = frames[id], room > 0 else { return }
        let x = TabStripScroll.reveal(x: f.minX, width: f.width, scroll: stripX, room: room, content: contentWidth)
        guard x != stripX else { return }
        withAnimation(animated && !reduceMotion ? .spring(duration: 0.35, bounce: 0) : nil) { stripX = x }
    }

    /// Touch: one gesture for the capsule, decided by where the finger came down and how it first moves:
    /// down (the overview shut) or up (open) is the overview's; sideways from the selected tab carries it
    /// along the strip, from anywhere else scrolls the strip. A finger that rested until the tab menu came
    /// moves nothing. A touch during the overview's spring catches it.
    private func touchDrag(_ shown: [TabInfo]) -> some Gesture {
        // In the window's global space, as the overview's targets: the tab row and the overview are in
        // the split view's detail column, where the window's named space does not reach on iPad.
        DragGesture(minimumDistance: 0, coordinateSpace: .global)
            .updating($touching) { _, t, _ in t = true }
            .onChanged { v in touchChanged(v, shown) }
            .onEnded { v in touchEnded(v, shown) }
    }

    private func touchChanged(_ v: DragGesture.Value, _ shown: [TabInfo]) {
        guard let motion, dragged == nil else { return }
        origin.last = v
        let dx = v.translation.width, dy = v.translation.height
        if drive == nil {
            if motion.overview.settling {
                drive = .pull
                motion.overview.begin(picks: !motion.overview.isOpen)
            } else {
                drive = .undecided(onSelected: onSelected(v.startLocation), since: v.time)
            }
        }
        if case let .undecided(onSelected, since)? = drive {
            let open = motion.overview.isOpen
            let lock = CapsuleSwipe.lock(dx: Double(dx), dy: Double(dy), after: v.time.timeIntervalSince(since))
            if lock == .menu {
                // The tab menu is up: nothing moves or scrolls.
                drive = .ignored
            } else if !open, dy >= 3, dy >= abs(dx) {
                drive = .pull
                motion.captureShown()
                motion.overview.begin(picks: true)
            } else if open, dy <= -3, -dy >= abs(dx) {
                drive = .pull
                motion.overview.begin()
            } else if let lock {
                if lock == .sideways, !open {
                    if onSelected { beginCarry(shown) } else { drive = .scroll(from: stripX) }
                } else {
                    drive = .ignored
                }
            }
        }
        switch drive {
        case .carry?:
            carryChanged(v)
        case .pull?:
            motion.overview.change(dx: dx, dy: dy)
            let hover = motion.overview.armed ? motion.target(at: v.location) : nil
            if motion.hover != hover { motion.hover = hover }
        case .scroll(let from)?:
            stripX = TabStripScroll.dragged(from + dx, room: room, content: contentWidth)
        default:
            break
        }
    }

    private func touchEnded(_ v: DragGesture.Value, _ shown: [TabInfo]) {
        guard let motion else { return }
        let d = drive
        drive = nil
        switch d {
        case .carry?:
            endCarry(commit: true)
        case .pull?:
            let release = motion.overview.end(velocity: v.velocity.height)
            if release == .pick, let target = motion.target(at: v.location) {
                motion.pick(target)
            } else if motion.hover != nil {
                motion.hover = nil
            }
        case .scroll(let from)?:
            let x = TabStripScroll.dragged(from + v.translation.width, room: room, content: contentWidth)
            let rest = TabStripScroll.fling(x, velocity: v.velocity.width, room: room, content: contentWidth)
            withAnimation(reduceMotion ? nil : .spring(duration: 0.5, bounce: 0)) { stripX = rest }
        default:
            break
        }
    }

    /// The touch went to something else (the tab menu, the system): what it moved settles where it is; a
    /// carried tab springs back, nothing is sent.
    private func touchCancelled() {
        guard let motion else { return }
        let d = drive
        drive = nil
        switch d {
        case .carry?: endCarry(commit: false)
        case .pull?:
            motion.overview.end(velocity: 0)
            motion.hover = nil
        case .scroll?:
            let rest = TabStripScroll.fling(stripX, velocity: 0, room: room, content: contentWidth)
            withAnimation(reduceMotion ? nil : .spring(duration: 0.4, bounce: 0)) { stripX = rest }
        default:
            break
        }
    }

    /// The finger went sideways from the selected tab: it is carried along the strip, at the widths the
    /// strip gives the tabs; one that cannot move gives a little, the reason under it.
    private func beginCarry(_ shown: [TabInfo]) {
        let ids = shown.map(\.id)
        let can = selectedID.map { model.canSlideTab(machineId, $0) } ?? .hidden
        guard let id = selectedID, !can.isHidden,
              let c = TabSlide(tab: id, ids: ids, widths: ids.map { Double(frames[$0]?.width ?? 0) }, movable: can.isEnabled)
        else { drive = .ignored; return }
        drive = .carry
        carry = c
        carryFrom = stripX
        refusal = can.reason
    }

    /// The carried tab under the finger: the strip's own scroll since it was picked up is taken off, so it
    /// stays under the finger; a selection tick each time its slot changes. Off the strip's visible part
    /// (with the capsule's padding), the other tabs go back: a release there leaves the order as it was.
    private func carryChanged(_ v: DragGesture.Value) {
        guard var c = carry else { return }
        let area = CGRect(origin: origin.point, size: CGSize(width: room, height: rowSize.height))
            .insetBy(dx: -Layout.macTabCapsulePadding, dy: -Layout.macTabCapsulePadding)
        if c.move(Double(v.translation.width - (stripX - carryFrom)), inside: area.contains(v.location)) { motion?.ticked() }
        carry = c
        if c.movable { scrollAtEdge() }
    }

    /// Held near an end of an overflowing strip, the carried tab scrolls the strip under it, a frame at a
    /// time, while the finger is there.
    private func scrollAtEdge() {
        guard !origin.scrolling, let v = origin.last,
              TabSlide.edgeSpeed(x: Double(v.location.x - origin.point.x), room: Double(room)) != 0 else { return }
        origin.scrolling = true
        origin.link.start { dt in
            guard case .carry? = drive, let v = origin.last else { origin.scrolling = false; return true }
            let speed = TabSlide.edgeSpeed(x: Double(v.location.x - origin.point.x), room: Double(room))
            let r = TabStripScroll.range(room: room, content: contentWidth)
            let x = min(max(stripX + CGFloat(speed * dt), r.lowerBound), r.upperBound)
            guard speed != 0, x != stripX else { origin.scrolling = false; return true }
            stripX = x
            carryChanged(v)
            return false
        }
    }

    /// The carried tab let go: it springs into the slot it is over. `commit` and that slot is not the one it
    /// started in: one `tab.move`, the new order held until the catalog brings it.
    private func endCarry(commit: Bool) {
        origin.link.stop()
        origin.scrolling = false
        guard let c = carry else { return }
        let move = commit ? c.commit : nil
        var number = 0
        withAnimation(slide) {
            if move != nil { number = hold.hold(c.order) }
            carry = nil
            refusal = nil
        }
        if let move { send(move.tab, before: move.before, hold: number) }
    }

    /// Sends `tab.move` for a committed order (hold `number`): a failed or refused move lets the hold go
    /// (its toast says why), and so does `TabOrderHold.settle` without the catalog bringing it.
    private func send(_ tab: String, before: String?, hold number: Int) {
        Task {
            let sent = await model.moveTab(machineId, tab, before: before)
            if sent { try? await Task.sleep(for: TabOrderHold.settle) }
            withAnimation(slide) { hold.release(number) }
        }
    }

    /// Whether a touch at `p` (the window's space) came down on the selected tab.
    private func onSelected(_ p: CGPoint) -> Bool {
        guard let id = selectedID, let f = frames[id] else { return false }
        return f.contains(CGPoint(x: p.x - origin.point.x - stripX, y: p.y - origin.point.y))
    }

    /// Drag a tab along the capsule: it follows the pointer, and a neighbour it covers by more than
    /// half slides into the place it left (back again when it is dragged back). The release commits
    /// the order shown (`tab.move`), held until the catalog brings it.
    private func reorder(_ tab: TabInfo) -> some Gesture {
        let movable = { model.canMoveTab(machineId, tab.id, left: true) != .hidden && !model.isBusy(.tab, tab.id, machineId: machineId) }
        return DragGesture(minimumDistance: 8, coordinateSpace: .named(Self.space))
            .onChanged { v in
                guard movable() || dragged == tab.id else { return }
                let ids = shown.map(\.id)
                guard let from = ids.firstIndex(of: tab.id) else { return }
                if dragged != tab.id {
                    dragged = tab.id
                    dragFrom = from
                    dragTo = from
                }
                dragDX = v.translation.width
                // Outside the capsule the neighbours go back: a release there leaves the order as it was.
                let to = landing(v, ids: ids) ?? dragFrom
                if to != dragTo { withAnimation(slide) { dragTo = to } }
            }
            .onEnded { v in
                guard dragged == tab.id else { return }
                let ids = shown.map(\.id)
                let to = landing(v, ids: ids) ?? dragFrom
                let move = TabReorder.move(ids, from: dragFrom, to: to)
                let order = TabReorder.order(ids, from: dragFrom, to: to)
                var number = 0
                withAnimation(slide) {
                    if move != nil { number = hold.hold(order) }
                    dragged = nil
                    dragDX = 0
                }
                if let move { send(move.tab, before: move.before, hold: number) }
            }
    }

    /// Where the pointer's dragged tab lands for the drag at `v`: nil while the pointer is outside the capsule.
    private func landing(_ v: DragGesture.Value, ids: [String]) -> Int? {
        let area = CGRect(origin: .zero, size: rowSize).insetBy(dx: -Layout.macTabCapsulePadding, dy: -Layout.macTabCapsulePadding)
        return TabReorder.target(from: dragFrom, dx: v.translation.width, widths: ids.map { frames[$0]?.width ?? 0 },
                                 location: v.location, area: area)
    }
}

/// What a finger on the touch capsule drives.
private enum CapsuleDrive: Equatable {
    /// Down (on the selected tab or not), not moved far enough to tell.
    case undecided(onSelected: Bool, since: Date)
    case pull
    /// The selected tab carried along the strip.
    case carry
    /// The strip's scroll, from where it was.
    case scroll(from: CGFloat)
    /// Something none of them takes (an up push with the overview shut, a move after the tab menu came).
    case ignored
}

/// Where the tab row starts in the window, not scrolled, the finger's last place, and the frames that
/// scroll the strip under a carried tab (read and written by the gesture; a write redraws nothing).
@MainActor private final class StripOrigin {
    var point: CGPoint = .zero
    var last: DragGesture.Value?
    let link = FrameLink()
    var scrolling = false
}

/// Touch: the tab row as wide as the capsule's inside, cut there (it scrolls under the capsule's
/// ends), its width told to `room`; touches reach its tabs only there; an edge with tabs past it
/// fades them out (`fade`, from the scroll offset: a mask, the capsule being glass). The Mac: as it was.
private struct TouchStrip: ViewModifier {
    let on: Bool
    let fade: (leading: CGFloat, trailing: CGFloat)
    let room: (CGFloat) -> Void

    func body(content: Content) -> some View {
        if on {
            content
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { room($0) }
                .clipShape(SidesCut())
                // The cut and the scroll offset move only what is drawn: without this, a tab scrolled past an
                // end still took the touches there, meant for the buttons beside the capsule.
                .contentShape(Rectangle())
                .mask {
                    HStack(spacing: 0) {
                        LinearGradient(colors: [.black.opacity(1 - fade.leading), .black], startPoint: .leading, endPoint: .trailing)
                            .frame(width: TabStripScroll.fadeWidth)
                        Color.black
                        LinearGradient(colors: [.black, .black.opacity(1 - fade.trailing)], startPoint: .leading, endPoint: .trailing)
                            .frame(width: TabStripScroll.fadeWidth)
                    }
                    // Above and below as the cut: the selected and the carried tab's shadow.
                    .padding(.vertical, -24)
                }
        } else {
            content
        }
    }
}

/// A rectangle cut at the left and right only (the selected and the carried tab's shadow may pass above and below).
private struct SidesCut: Shape {
    func path(in rect: CGRect) -> Path { Path(rect.insetBy(dx: 0, dy: -24)) }
}

/// Touch: the tab strip scrolled sideways when its tabs do not fit (pure; tested). Offsets are 0 at
/// the strip's start and negative toward its end.
enum TabStripScroll {
    /// Past an end the strip moves this share of the finger's way (a rubber band).
    static let rubber: CGFloat = 0.55
    /// Where the tabs fit, the farthest the strip gives however far the finger goes: a light bounce that
    /// says there is nothing to scroll.
    static let fitGive: CGFloat = 48
    /// A release at `v` points per second carries the strip about `v` × this, as a scroll view's deceleration.
    static let carry: CGFloat = 0.4
    /// An edge with tabs past it fades them out over this width.
    static let fadeWidth: CGFloat = 16

    /// The offsets the strip rests at: its start, to its end at the capsule's.
    static func range(room: CGFloat, content: CGFloat) -> ClosedRange<CGFloat> { min(0, room - content)...0 }

    /// The finger has taken it to `x`: past an end it follows at the rubber band's rate. Where the tabs fit it
    /// starts at that rate and slows toward `fitGive` (a scroll view's rubber band with that limit).
    static func dragged(_ x: CGFloat, room: CGFloat, content: CGFloat) -> CGFloat {
        let r = range(room: room, content: content)
        let end = min(max(x, r.lowerBound), r.upperBound), over = x - end
        guard over != 0 else { return x }
        guard content <= room else { return end + over * rubber }
        let give = (1 - 1 / (abs(over) * rubber / fitGive + 1)) * fitGive
        return end + (over > 0 ? give : -give)
    }

    /// How far each edge fades the tabs out, 0 to 1: how much of `fadeWidth` the tabs go on past that edge
    /// at `scroll`. None at an end the strip has reached, and none where the tabs fit.
    static func fade(scroll: CGFloat, room: CGFloat, content: CGFloat) -> (leading: CGFloat, trailing: CGFloat) {
        guard content > room, room > 0 else { return (0, 0) }
        let share = { (past: CGFloat) in min(max(past / fadeWidth, 0), 1) }
        return (share(-scroll), share(content + scroll - room))
    }

    /// Where a release at `x` with `velocity` comes to rest, inside the range.
    static func fling(_ x: CGFloat, velocity: CGFloat, room: CGFloat, content: CGFloat) -> CGFloat {
        let r = range(room: room, content: content)
        return min(max(x + velocity * carry, r.lowerBound), r.upperBound)
    }

    /// The offset that shows the tab at `x` (`width` wide) whole with `margin` beside it, moving the
    /// strip as little as it can; a tab wider than the room shows its start.
    static func reveal(x: CGFloat, width: CGFloat, scroll: CGFloat, room: CGFloat, content: CGFloat,
                       margin: CGFloat = 16) -> CGFloat {
        guard room > 0 else { return scroll }
        var s = scroll
        if x + width + s > room - margin { s = room - margin - x - width }
        if x + s < margin || width > room - 2 * margin { s = margin - x }
        let r = range(room: room, content: content)
        return min(max(s, r.lowerBound), r.upperBound)
    }

    /// What a reveal answers: the selected tab's place in the row, its x and width, the same to half
    /// a point. Widths read back while the strip moves differ in their last bits; a reveal answering
    /// that took back the scroll the finger had just made.
    struct Place: Equatable {
        var x: CGFloat
        var width: CGFloat

        init?(_ frame: CGRect?) {
            guard let frame else { return nil }
            x = frame.minX
            width = frame.width
        }

        static func == (a: Place, b: Place) -> Bool { abs(a.x - b.x) < 0.5 && abs(a.width - b.width) < 0.5 }
    }

    /// The tabs' frames in the row: the measured widths laid end to end in `ids` order from 0, as
    /// `TabRowLayout` places them; height and y as measured. A tab not measured yet has none and
    /// takes no room.
    static func lay(_ ids: [String], measured: [String: CGRect]) -> [String: CGRect] {
        var out: [String: CGRect] = [:]
        var x: CGFloat = 0
        for id in ids {
            guard let m = measured[id] else { continue }
            out[id] = CGRect(x: x, y: m.minY, width: m.width, height: m.height)
            x += m.width
        }
        return out
    }
}

/// Reordering tabs by a drag (pure; tested): where the dragged tab would land, how far each other
/// tab moves aside, and the `tab.move` that commits the order.
enum TabReorder {
    struct Move: Equatable {
        var tab: String
        /// The tab it goes before; nil: the end.
        var before: String?
    }

    /// The index the tab at `from` takes after moving `dx` points along tabs `widths` wide: it passes a
    /// neighbour once it covers more than half of it, one neighbour after another.
    static func target(from: Int, dx: CGFloat, widths: [CGFloat]) -> Int {
        guard widths.indices.contains(from) else { return from }
        var to = from
        var reach: CGFloat = 0
        if dx > 0 {
            while to + 1 < widths.count, dx > reach + widths[to + 1] / 2 {
                reach += widths[to + 1]
                to += 1
            }
        } else if dx < 0 {
            while to > 0, -dx > reach + widths[to - 1] / 2 {
                reach += widths[to - 1]
                to -= 1
            }
        }
        return to
    }

    /// The index the tab at `from` lands at when the pointer, `dx` from where it was picked up, is at
    /// `location`: as `target(from:dx:widths:)` while the pointer is inside the drop `area` (the capsule,
    /// in the same space); nil outside it, where a release puts the tab back and sends nothing.
    static func target(from: Int, dx: CGFloat, widths: [CGFloat], location: CGPoint, area: CGRect) -> Int? {
        guard area.contains(location) else { return nil }
        return target(from: from, dx: dx, widths: widths)
    }

    /// How far the tab at `index` moves aside while the tab at `from` would land at `to`: the tabs it
    /// passed take its place, each by the dragged tab's width; the others stay.
    static func shift(_ index: Int, from: Int, to: Int, draggedWidth: CGFloat) -> CGFloat {
        if from < to, index > from, index <= to { return -draggedWidth }
        if to < from, index >= to, index < from { return draggedWidth }
        return 0
    }

    /// `ids` with the tab at `from` at `to`.
    static func order(_ ids: [String], from: Int, to: Int) -> [String] {
        guard ids.indices.contains(from), ids.indices.contains(to) else { return ids }
        var out = ids
        out.insert(out.remove(at: from), at: to)
        return out
    }

    /// The `tab.move` for the tab at `from` landing at `to`: before the tab that follows it there
    /// (nil: the end); nil when the order does not change.
    static func move(_ ids: [String], from: Int, to: Int) -> Move? {
        guard from != to, ids.indices.contains(from), ids.indices.contains(to) else { return nil }
        let out = order(ids, from: from, to: to)
        return Move(tab: ids[from], before: to + 1 < out.count ? out[to + 1] : nil)
    }
}

/// A tab's status as its capsule and its overview card draw it (the app's test channel reads it too).
@MainActor public enum TabMark {
    /// The terminals `tab`'s panes show in `c`, with their pending requests, and the tab's mark from them
    /// (`StatusMark.tab`): a muted tab's muted glyph; otherwise the summed mark of its panes whose alerts are
    /// not muted (none of them: no mark).
    public static func of(_ tab: TabInfo, in c: CatalogSnapshot?, model: AppModel, machineId: String) -> (terminals: [TerminalInfo], mark: StatusMark?) {
        let terminals = StatusMark.terminals(panes: tab.paneIds, in: c).map { model.withRequests($0, machineId: machineId) }
        return (terminals, StatusMark.tab(tab, terminals: terminals))
    }
}

/// One tab: the provider tile (a spinner while a command on the tab is
/// pending), the label (an inline field while renaming), the aggregated
/// status mark (the muted glyph for a muted tab), and Close (on hover and the selected tab).
private struct CapsuleTab: View {
    let model: AppModel
    let tab: TabInfo
    let selected: Bool
    /// Worked by touch: renamed in the alert (`RenameAlert`), the folder or title dropped before the name is cut;
    /// Close only on the selected tab (a tab that is not selected has no room for it).
    var touch = false
    /// Draws its own selected fill (touch: the row's `SelectionFill` does).
    var ownFill = true
    /// Touch: carried along the strip (the selected tab): drawn lifted.
    var lifted = false
    var select: () -> Void = {}
    @State private var hovered = false
    @State private var shake: CGFloat = 0
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private typealias Layout = DesignTokens.Layout

    private var machineId: String { model.window.selectedWorkspace?.machineId ?? "" }
    private var renaming: Bool { model.dialogs.rename.map { $0.object == .tab && $0.id == tab.id } ?? false }

    var body: some View {
        let _ = PerfProbe.count("CapsuleTab")
        let (terminals, mark) = TabMark.of(tab, in: model.displayedCatalog, model: model, machineId: machineId)
        let busy = model.isBusy(.tab, tab.id, machineId: machineId)
        let close = model.canCloseTab(machineId, tab.id)
        // Its Tab N shortcut while modifiers are held (`ShortcutHints`), after its title and path.
        let hints = model.shortcutHintsHeld.map { held in
            model.shortcutHints(held: held) { model.entry($0, on: model.currentMenuTarget).availability.isEnabled }.tabs[tab.id] ?? []
        } ?? []
        HStack(spacing: 0) {
            HStack(spacing: Layout.macTabSpacing) {
                RoundedRectangle(cornerRadius: DesignTokens.Radius.tabTile)
                    .fill(theme.color(.nativeTabTileFill))
                    .frame(width: Layout.macTabTile, height: Layout.macTabTile)
                    .overlay {
                        if busy {
                            ProgressView().controlSize(.mini)
                        } else {
                            AgentMark(kind: terminals.lazy.compactMap { $0.agentKind ?? $0.launch?.agent }.first, size: Layout.macTabMark, tint: .nativeText)
                        }
                    }
                if renaming && !touch {
                    InlineRenameField(model: model, placeholder: L10n.t("rename.placeholder.tab"), font: .yahui(.macTabLabelSelected))
                        .debugFrame("tab-rename-field")
                } else if touch, let subtitle = model.tabSubtitle(tab) {
                    // A narrow tab drops the folder or title first, then cuts the name.
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: Layout.macTabSpacing) {
                            title
                            subtitleText(subtitle)
                        }
                        title
                    }
                } else {
                    let subtitle = model.tabSubtitle(tab)
                    title
                        .keyHints(after: subtitle == nil ? hints : [], id: "tab-hint:\(tab.id)")
                        .layoutPriority(2)
                    // The focused pane's title or folder; it truncates before the title.
                    if let subtitle {
                        subtitleText(subtitle)
                            .keyHints(after: hints, id: "tab-hint:\(tab.id)")
                    }
                }
                Spacer(minLength: 0)
                PendingMark(busy: false, unconfirmed: model.isUnconfirmed(.tab, tab.id, machineId: machineId))
                StatusMarkView(mark)
                    .debugFrame("tab-mark:\(tab.id)")
            }
            .lineLimit(1)
            // At the window's minimum the tab can be narrower than its tile and label need: the
            // content is cut at its right end, never drawn under the close button (the ×
            // sat over the provider mark).
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            .clipped()
            .frame(height: Platform.touch(Layout.macTabHeight, pad: 36))
            .contentShape(Capsule())
            .onTapGesture(count: 2) { model.beginRename(.tab, machineId: machineId, id: tab.id) }
            .simultaneousGesture(TapGesture().onEnded { select() })
            if !close.isHidden, !touch || selected {
                Button { Task { await model.requestCloseTab(machineId, tab.id) } } label: {
                    Image(systemName: "xmark").font(.caption2)
                        .frame(width: TabWidth.closeWidth, height: Layout.macTabHeight).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(!close.isEnabled)
                // Inside the hit-testing below: a hidden close button shows no reason.
                .hoverTip(close.reason)
                .opacity(hovered || selected ? 1 : 0)
                .allowsHitTesting(hovered || selected)
                .help(close.reason == nil ? [ShortcutCommand.closeTab.title, model.shortcuts.chord(.closeTab)?.display].compactMap { $0 }.joined(separator: " ") : "")
                .accessibilityLabel("\(ShortcutCommand.closeTab.title) \(tab.label)")
                .debugFrame("tab-close:\(tab.id)")
                .fixedSize()
                .layoutPriority(3)
            }
        }
        .padding(.horizontal, Layout.macTabPadding)
        .background { fill }
        .contentShape(Capsule())
        // Lifted as the sidebar's selection is while it moves to another row.
        .scaleEffect(lifted && !reduceMotion ? 1.03 : 1)
        .animation(reduceMotion ? nil : .spring(duration: 0.2), value: lifted)
        .offset(x: shake)
        .onHover { h in
            withAnimation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durInstant)) { hovered = h }
            // About to be clicked: its current pane is preloaded first.
            if h, !selected { model.hoverPreload(tab: tab) }
        }
        .onChange(of: model.commands.shake?.nonce) { _, _ in
            guard model.commands.shake?.target == CommandTarget(.tab, tab.id, machine: machineId), !reduceMotion else { return }
            withAnimation(.default.repeatCount(3, autoreverses: true).speed(4)) { shake = 4 }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { shake = 0 }
        }
        .contextMenu { TabMenu(model: model, machineId: machineId, tab: tab) }
        // "workspace · tab"; the status mark has its own help tag.
        .help([model.selectedWorkspace?.label, tab.label].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · "))
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(selected ? .isSelected : [])
        // The UI tests find a capsule by its tab.
        .accessibilityIdentifier("tab.capsule.\(tab.id)")
        .debugFrame("tab:\(tab.id)")
    }


    private var title: some View {
        Text(tab.label.isEmpty ? L10n.t("common.untitled") : tab.label)
            .font(.yahui(selected ? .macTabLabelSelected : .macTabLabel))
            .foregroundStyle(theme.color(.nativeText))
            .layoutPriority(2)
    }

    private func subtitleText(_ subtitle: String) -> some View {
        Text(subtitle)
            .font(.yahui(.macTabSubtitle))
            .foregroundStyle(theme.color(.nativeSecondary))
            .truncationMode(.middle)
            // Herdr zooms a pane this window does not show alone.
            .help(model.herdrZoomNote(tab) ?? "")
            .debugFrame("tab-subtitle:\(tab.id)")
    }

    @ViewBuilder private var fill: some View {
        if selected && ownFill {
            Color.clear.yahuiSurface(.tabSelected, in: Capsule()).yahuiShadow(.tabSelected)
        } else if hovered && !selected {
            Capsule().fill(theme.color(.nativeHoverFill))
        }
    }
}

/// How the tab capsule uses the tab bar (Settings › Appearance › Tab width
/// in the old app; Fill for now).
enum TabWidth: String, CaseIterable {
    case fixed, fill

    private typealias Layout = DesignTokens.Layout
    /// Touch: what a tab's room is counted in: a character of its name, its status mark, its close button.
    static let touchCharacter: CGFloat = 7
    static let touchMark: CGFloat = 8
    static let closeWidth: CGFloat = 20

    /// Touch: the narrowest the selected tab gets, its tile, about eight characters of its name and its
    /// close button readable (padding, tile, gap, the name, gap, status mark, close).
    static let touchMinimum: CGFloat = Layout.macTabPadding * 2 + Layout.macTabTile + Layout.macTabSpacing * 2
        + 8 * touchCharacter + touchMark + closeWidth
    /// Touch: the narrowest a tab that is not selected gets: its tile and about six characters of its name
    /// (padding, tile, gap, the name, gap, status mark); by touch it has no close button.
    static let touchMinimumUnselected: CGFloat = Layout.macTabPadding * 2 + Layout.macTabTile + Layout.macTabSpacing * 2
        + 6 * touchCharacter + touchMark

    /// The Mac (and a pointer): each tab's width.
    func widths(content: [CGFloat], available: CGFloat?, contentMax: CGFloat, fillMin: CGFloat) -> [CGFloat] {
        guard !content.isEmpty else { return [] }
        let fixed = content.map { min($0, contentMax) }
        guard let available, available.isFinite else { return fixed }
        let share = Array(repeating: available / CGFloat(content.count), count: content.count)
        // Fill: the tabs always share the capsule equally and truncate (the design
        // stylesheet's `flex:1; min-width:0`); a shorter capsule left a gap before
        // the round buttons.
        if self == .fill { return share }
        return fixed.reduce(0, +) <= available ? fixed : share
    }

    /// Touch: the widths of `count` tabs in a strip `room` wide, the one at `selected` selected. They share
    /// the room equally, none narrower than its minimum: the selected tab first keeps its own (the wider),
    /// the others share what is left. `scrolls`: at their minimums they do not fit, and the strip scrolls.
    static func touch(room: CGFloat, count: Int, selected: Int?) -> (widths: [CGFloat], scrolls: Bool) {
        guard count > 0 else { return ([], false) }
        let selected = selected.flatMap { (0..<count).contains($0) ? $0 : nil }
        let minimum = { (i: Int) in i == selected ? touchMinimum : touchMinimumUnselected }
        let share = room / CGFloat(count)
        let widths: [CGFloat]
        if let s = selected, count > 1, share < touchMinimum {
            let rest = max(touchMinimumUnselected, (room - touchMinimum) / CGFloat(count - 1))
            widths = (0..<count).map { $0 == s ? touchMinimum : rest }
        } else {
            widths = (0..<count).map { max(minimum($0), share) }
        }
        return (widths, widths.reduce(0, +) > room + 0.5)
    }

    /// Touch: where the selected tab lies in a strip `room` wide, as `touch` lays the tabs out: its x from the
    /// strip's start and its width. The selection's fill is drawn there. Nil without a selected tab.
    static func touchSelection(room: CGFloat, count: Int, selected: Int?) -> (x: CGFloat, width: CGFloat)? {
        guard let s = selected, (0..<count).contains(s) else { return nil }
        let widths = touch(room: room, count: count, selected: s).widths
        return (widths[..<s].reduce(0, +), widths[s])
    }
}

/// Lays tabs out in a row at the widths `TabWidth` gives them; by touch the selection's fill
/// (`SelectionFillKey`) at the selected tab's place (`TabWidth.touchSelection`).
private struct TabRowLayout: SwiftUI.Layout {
    let width: TabWidth
    /// Touch: the capsule's inside (the row may be wider: it scrolls) and the selected tab; nil: the Mac's
    /// widths in what is proposed.
    var touch: (room: CGFloat, selected: Int?)? = nil

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let tabs = subviews.filter { !$0[SelectionFillKey.self] }
        let widths = widths(available: proposal.width, tabs: tabs)
        let height = tabs.map { $0.sizeThatFits(.init(width: nil, height: proposal.height)).height }.max() ?? 0
        return CGSize(width: widths.reduce(0, +), height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let tabs = subviews.filter { !$0[SelectionFillKey.self] }
        var x = bounds.minX
        for (subview, width) in zip(tabs, widths(available: bounds.width, tabs: tabs)) {
            subview.place(at: CGPoint(x: x, y: bounds.midY), anchor: .leading,
                          proposal: ProposedViewSize(width: width, height: bounds.height))
            x += width
        }
        for fill in subviews where fill[SelectionFillKey.self] {
            let at = touch.flatMap { TabWidth.touchSelection(room: room(touch: $0, available: bounds.width), count: tabs.count, selected: $0.selected) }
            fill.place(at: CGPoint(x: bounds.minX + (at?.x ?? 0), y: bounds.midY), anchor: .leading,
                       proposal: ProposedViewSize(width: at?.width ?? 0, height: bounds.height))
        }
    }

    private func room(touch: (room: CGFloat, selected: Int?), available: CGFloat?) -> CGFloat {
        touch.room > 0 ? touch.room : available ?? 0
    }

    private func widths(available: CGFloat?, tabs: [LayoutSubview]) -> [CGFloat] {
        if let touch {
            return TabWidth.touch(room: room(touch: touch, available: available), count: tabs.count, selected: touch.selected).widths
        }
        return width.widths(content: tabs.map { $0.sizeThatFits(.unspecified).width }, available: available,
                            contentMax: DesignTokens.Layout.macTabContentMax, fillMin: DesignTokens.Layout.macTabFillMin)
    }
}

/// Marks the selection's fill among the row's subviews.
private struct SelectionFillKey: LayoutValueKey {
    static let defaultValue = false
}

/// Touch: the selected tab's fill, drawn once under the tabs and placed by the row at the selected tab, so a
/// new selection slides it from the old tab to the new one with the row's spring (none with Reduce Motion);
/// lifted with a carried tab.
private struct SelectionFill: View {
    let lifted: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Color.clear.yahuiSurface(.tabSelected, in: Capsule())
            .yahuiShadow(lifted ? .sidebarSelectionLifted : .tabSelected)
            // Lifted as the sidebar's selection is while it moves to another row.
            .scaleEffect(lifted && !reduceMotion ? 1.03 : 1)
            .animation(reduceMotion ? nil : .spring(duration: 0.2), value: lifted)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}

/// Touch: a capsule tab takes what is carried: a pane moves to it (a finger
/// resting half a second opens it first, to drop the pane where it goes), an
/// overview card's tab takes its place. A refused drop says why under the
/// tab, and so does the selected tab carried along the strip when it cannot
/// move (`refusal`).
struct TouchTabTarget: ViewModifier {
    let model: AppModel
    let tab: TabInfo
    let ids: [String]
    let touch: Bool
    var refusal: String? = nil

    func body(content: Content) -> some View {
        #if os(iOS)
        if touch, let machineId = model.window.selectedWorkspace?.machineId {
            let owner = "tab:\(tab.id)"
            content
                .liftDrop(TabTarget.drop(model: model, owner: owner, machineId: machineId, tab: tab, ids: ids))
                .overlay {
                    if let refusal { RefusalCapsule(text: refusal).fixedSize() } else { LiftRefusal(owner: owner) }
                }
        } else {
            content
        }
        #else
        content
        #endif
    }
}

#if os(iOS)
/// A tab (capsule or overview card) as a target of `TouchLift`.
enum TabTarget {
    @MainActor static func drop(model: AppModel, owner: String, machineId: String, tab: TabInfo, ids: [String],
                                springs: Bool = true) -> LiftDrop {
        // A pane resting on a tab opens it (the window goes back if the drag takes nothing); a tab does not.
        let open: @MainActor () -> Void = { if TouchLift.shared.pane != nil { model.window.springOpen(tab.id, in: tab.workspaceId) } }
        return LiftDrop(owner: owner, model: model, springOpen: springs ? open : nil) { carried, _ in
            switch carried {
            case .pane(let p):
                return TouchDrop.overTab(p, tab: tab.id, machineId: machineId,
                                         moveTo: model.canMovePane(p.machineId, p.paneId, toTab: tab.id))
            case let .tab(m, t):
                guard m == machineId else { return .refused(L10n.t("drop.otherMachine")) }
                let left = model.canMoveTab(m, t, left: true), right = model.canMoveTab(m, t, left: false)
                return TouchDrop.overTab(carrying: t, onto: tab.id, ids: ids,
                                         move: left.isEnabled || right.isEnabled ? .enabled : left)
            }
        }
    }
}
#endif

/// Touch: ＋ takes a carried pane into a new tab of the workspace shown (another than the pane's own after a
/// rest on that workspace's row), on the pointer's rule (`AppModel.paneOverNewTab`).
struct NewTabDrop: ViewModifier {
    let model: AppModel

    func body(content: Content) -> some View {
        #if os(iOS)
        if PlateMetrics.current.touch, model.window.selectedWorkspace != nil {
            content
                .liftDrop(LiftDrop(owner: "new-tab", model: model) { carried, _ in
                    carried.pane.flatMap { model.paneOverNewTab($0) }
                })
                .overlay(alignment: .trailing) { LiftRefusal(owner: "new-tab") }
        } else {
            content
        }
        #else
        content
        #endif
    }
}

/// The reason a drop on `owner` is refused, while the finger is there.
struct LiftRefusal: View {
    let owner: String

    var body: some View {
        #if os(iOS)
        if let h = TouchLift.shared.hover, h.owner == owner, let reason = h.outcome.reason {
            RefusalCapsule(text: reason).fixedSize()
        }
        #endif
    }
}
