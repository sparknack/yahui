import AppState
import DesignSystem
import PaneLayout
import SwiftUI

// Ported from the old app's MacUI/TabStrip.swift, TabCapsule.swift and
// TabWidth.swift: the model is now AppModel's tabs (TabInfo) and the product
// actions; rename is inline on double-click; reordering is a drag in which the
// other tabs make room live and the release submits `tab.move` (the strip holds
// the new order until the catalog brings it).

/// The tab bar: Toggle Sidebar while the sidebar is hidden, the selected
/// workspace's tabs in one Liquid Glass capsule, then round glass New Tab
/// and, while the inspector is hidden, Show Inspector buttons, all in one glass container.
struct TabStrip: View {
    let shell: Shell
    @Binding var sidebarVisibility: NavigationSplitViewVisibility
    @Binding var inspectorPresented: Bool

    private typealias Layout = DesignTokens.Layout
    private var model: AppModel { shell.model }

    var body: some View {
        let _ = PerfProbe.count("TabStrip")
        GeometryReader { geometry in
            let detailX = geometry.frame(in: .named(MainWindow.space)).minX
            let toggleShown = sidebarVisibility == .detailOnly
            // With the sidebar hidden the capsule starts at the window-controls
            // clearance; Toggle Sidebar sits just before it, after the traffic lights.
            let toggleRoom = toggleShown ? Layout.macSidebarToggle + Layout.macTabbarSpacing : 0
            // Full screen: no traffic lights, nothing to clear.
            let leading = shell.windowFullScreen ? Layout.macSidebarInset
                : max(Layout.macSidebarInset, Layout.macWindowControlsClearance - detailX - toggleRoom)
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
                        TabCapsule(model: model, tabs: model.tabs, selectedID: model.displayedTab?.id, width: .fill)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    if let ws = model.window.selectedWorkspace, !model.canNewTab(ws).isHidden {
                        let a = model.canNewTab(ws)
                        let busy = model.isBusy(.workspace, ws.workspaceId, machineId: ws.machineId)
                        RoundGlassButton(systemImage: "plus", label: ShortcutCommand.newTab.title, busy: busy, id: "new-tab") {
                            Task { await model.newTab(in: ws) }
                        }
                        .disabled(!a.isEnabled)
                        .hoverTip(a.reason)
                        .help(a.reason == nil ? [ShortcutCommand.newTab.title, model.shortcuts.chord(.newTab)?.display].compactMap { $0 }.joined(separator: " ") : "")
                    }
                    // While the inspector shows, its toggle is in the inspector's own top strip.
                    if !inspectorPresented {
                        RoundGlassButton(systemImage: "sidebar.right", label: L10n.t("menu.showInspector"), id: "toggle-inspector") {
                            inspectorPresented = true
                        }
                        .help([L10n.t("menu.showInspector"), model.shortcuts.chord(.toggleInspector)?.display].compactMap { $0 }.joined(separator: " "))
                    }
                }
            }
            .padding(.leading, leading)
            .padding([.top, .trailing], Layout.macSidebarInset)
            .animation(nil, value: leading)
        }
        .frame(height: Layout.macSidebarInset + Platform.touch(Layout.macTabCapsuleHeight))
        .background { Color.clear.windowDragArea(shell) }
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
        .accessibilityLabel(label)
        .debugFrame(id)
    }
}

/// A fully rounded Liquid Glass capsule of 32pt tabs.
struct TabCapsule: View {
    let model: AppModel
    let tabs: [TabInfo]
    let selectedID: String?
    let width: TabWidth
    @State private var frames: [String: CGRect] = [:]
    /// The tab being dragged, how far it has moved, and where it would land (an index of `shown`).
    @State private var dragged: String?
    @State private var dragDX: CGFloat = 0
    @State private var dragFrom = 0
    @State private var dragTo = 0
    /// The order a release committed, shown until the catalog brings it (or the move fails).
    @State private var held: [String]?
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var machineId: String { model.window.selectedWorkspace?.machineId ?? "" }
    private func renaming(_ id: String) -> Bool { model.dialogs.rename.map { $0.object == .tab && $0.id == id } ?? false }

    private typealias Layout = DesignTokens.Layout
    static let space = "yahui-tab-capsule"

    /// The tabs in the order drawn: the catalog's, or the order a release committed while it is on its way.
    private var shown: [TabInfo] {
        guard let held, held.count == tabs.count else { return tabs }
        let byId = Dictionary(tabs.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        let out = held.compactMap { byId[$0] }
        return out.count == tabs.count ? out : tabs
    }

    /// Neighbours making room, and the dropped tab settling into its place.
    private var slide: Animation? { reduceMotion ? nil : .spring(duration: 0.25) }

    var body: some View {
        let _ = PerfProbe.count("TabCapsule")
        let shown = self.shown
        let draggedWidth = dragged.flatMap { frames[$0]?.width } ?? 0
        TabRowLayout(width: width) {
            ForEach(Array(shown.enumerated()), id: \.element.id) { index, tab in
                let isDragged = dragged == tab.id
                CapsuleTab(model: model, tab: tab, selected: tab.id == selectedID)
                    .overlay(alignment: .leading) {
                        if dragged == nil, index > 0, tab.id != selectedID, shown[index - 1].id != selectedID {
                            Rectangle()
                                .fill(theme.color(.nativeTabSeparator))
                                .frame(width: Layout.macTabSeparatorWidth, height: Layout.macTabSeparatorHeight)
                                .offset(x: -Layout.macTabSeparatorWidth / 2)
                                .allowsHitTesting(false)
                        }
                    }
                    .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Self.space)) } action: { frames[tab.id] = $0 }
                    .offset(x: isDragged ? dragDX
                            : dragged == nil ? 0 : TabReorder.shift(index, from: dragFrom, to: dragTo, draggedWidth: draggedWidth))
                    .zIndex(isDragged ? 1 : 0)
                    // Ahead of the tab's own clicks (select, double-click rename), which otherwise kept the drag
                    // from starting; a click that does not move 8 pt is still a click.
                    .highPriorityGesture(reorder(tab), including: renaming(tab.id) ? .subviews : .all)
            }
        }
        // The catalog brought an order (the committed one, or another device's): it is shown as is.
        .onChange(of: tabs.map(\.id)) { _, _ in held = nil }
        .coordinateSpace(name: Self.space)
        .padding(Layout.macTabCapsulePadding)
        // iPad: the design's 44 pt capsule (touch).
        .frame(height: Platform.touch(Layout.macTabCapsuleHeight))
        .yahuiSurface(.tabCapsule, in: Capsule())
        .debugFrame("tab-capsule")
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
                let to = TabReorder.target(from: dragFrom, dx: dragDX, widths: ids.map { frames[$0]?.width ?? 0 })
                if to != dragTo { withAnimation(slide) { dragTo = to } }
            }
            .onEnded { _ in
                guard dragged == tab.id else { return }
                let ids = shown.map(\.id)
                let move = TabReorder.move(ids, from: dragFrom, to: dragTo)
                let order = TabReorder.order(ids, from: dragFrom, to: dragTo)
                withAnimation(slide) {
                    if move != nil { held = order }
                    dragged = nil
                    dragDX = 0
                }
                guard let move else { return }
                Task {
                    let sent = await model.moveTab(machineId, move.tab, before: move.before)
                    // Refused, or the catalog never brought it: the catalog's order again.
                    if !sent { withAnimation(slide) { if held == order { held = nil } }; return }
                    try? await Task.sleep(for: .seconds(3))
                    if held == order { withAnimation(slide) { held = nil } }
                }
            }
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

/// One tab: the provider tile (a spinner while a command on the tab is
/// pending), the label (an inline field while renaming), the aggregated
/// status mark, and Close (on hover and the selected tab).
private struct CapsuleTab: View {
    let model: AppModel
    let tab: TabInfo
    let selected: Bool
    @State private var hovered = false
    @State private var shake: CGFloat = 0
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private typealias Layout = DesignTokens.Layout

    private var machineId: String { model.window.selectedWorkspace?.machineId ?? "" }
    private var renaming: Bool { model.dialogs.rename.map { $0.object == .tab && $0.id == tab.id } ?? false }

    var body: some View {
        let _ = PerfProbe.count("CapsuleTab")
        let terminals = StatusMark.terminals(panes: tab.paneIds, in: model.displayedCatalog).map { model.withRequests($0, machineId: machineId) }
        let mark = StatusMark.aggregate(terminals)
        let busy = model.isBusy(.tab, tab.id, machineId: machineId)
        let close = model.canCloseTab(machineId, tab.id)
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
                if renaming {
                    InlineRenameField(model: model, placeholder: L10n.t("rename.placeholder.tab"), font: .yahui(.macTabLabelSelected))
                        .debugFrame("tab-rename-field")
                } else {
                    Text(tab.label.isEmpty ? L10n.t("common.untitled") : tab.label)
                        .font(.yahui(selected ? .macTabLabelSelected : .macTabLabel))
                        .foregroundStyle(theme.color(.nativeText))
                        .layoutPriority(2)
                    // The focused pane's title or folder; it truncates before the title.
                    if let subtitle = model.tabSubtitle(tab) {
                        Text(subtitle)
                            .font(.yahui(.macTabSubtitle))
                            .foregroundStyle(theme.color(.nativeSecondary))
                            .truncationMode(.middle)
                            // Herdr zooms a pane this window does not show alone.
                            .help(model.herdrZoomNote(tab) ?? "")
                            .debugFrame("tab-subtitle:\(tab.id)")
                    }
                }
                Spacer(minLength: 0)
                PendingMark(busy: false, unconfirmed: model.isUnconfirmed(.tab, tab.id, machineId: machineId))
                StatusMarkView(mark)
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
            .simultaneousGesture(TapGesture().onEnded { model.selectTab(tab) })
            if !close.isHidden {
                Button { Task { await model.requestCloseTab(machineId, tab.id) } } label: {
                    Image(systemName: "xmark").font(.caption2)
                        .frame(width: 20, height: Layout.macTabHeight).contentShape(Rectangle())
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
        .debugFrame("tab:\(tab.id)")
    }


    @ViewBuilder private var fill: some View {
        if selected {
            Color.clear.yahuiSurface(.tabSelected, in: Capsule()).yahuiShadow(.tabSelected)
        } else if hovered {
            Capsule().fill(theme.color(.nativeHoverFill))
        }
    }
}

/// How the tab capsule uses the tab bar (Settings › Appearance › Tab width
/// in the old app; Fill for now).
enum TabWidth: String, CaseIterable {
    case fixed, fill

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
}

/// Lays tabs out in a row at the widths `TabWidth` gives them.
private struct TabRowLayout: SwiftUI.Layout {
    let width: TabWidth

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let widths = widths(available: proposal.width, subviews: subviews)
        let height = subviews.map { $0.sizeThatFits(.init(width: nil, height: proposal.height)).height }.max() ?? 0
        return CGSize(width: widths.reduce(0, +), height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX
        for (subview, width) in zip(subviews, widths(available: bounds.width, subviews: subviews)) {
            subview.place(at: CGPoint(x: x, y: bounds.midY), anchor: .leading,
                          proposal: ProposedViewSize(width: width, height: bounds.height))
            x += width
        }
    }

    private func widths(available: CGFloat?, subviews: Subviews) -> [CGFloat] {
        width.widths(content: subviews.map { $0.sizeThatFits(.unspecified).width }, available: available,
                     contentMax: DesignTokens.Layout.macTabContentMax, fillMin: DesignTokens.Layout.macTabFillMin)
    }
}
