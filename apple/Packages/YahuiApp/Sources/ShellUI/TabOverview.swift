import AppState
import ChatHost
import DesignSystem
import PaneLayout
import SharedUI
import SwiftUI

/// Touch: the tab overview, pulled down from the tab capsule (`TabMotion`).
/// Every tab of the workspace as a card drawing its real split layout
/// (`PaneMap`), each pane a tile with its last look on screen and its agent,
/// name and state; the current tab has the link ring. The cards grow out of
/// the capsule with the pull while the plates step back.
///
/// A tap on a tile opens its tab focused on that pane (a folded pane opens);
/// a tap elsewhere on a card opens its tab; ＋ makes a new tab. A tap on any
/// empty space (between and below the cards, the top edge), a push up on the
/// capsule or the top edge (it follows the finger), Esc or ⌘. close it;
/// scrolling the cards never does. A long press on a card: its tab menu
/// (Rename, Close), then it can be dragged onto another card to reorder
/// (`tab.move`); a tile's long press lifts its pane to move it to another
/// card (`pane.move`). A swipe left on a card shows Rename and Close.
struct TabOverview: View {
    let shell: Shell
    let motion: TabMotion
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private static let spacing: Double = 16
    private static let minCard: Double = 260
    /// The top edge: a grabber that pushes it shut (a 44 pt touch target).
    static let edge: Double = 44

    private var model: AppModel { shell.model }

    var body: some View {
        let tabs = model.tabs
        GeometryReader { g in
            let inner = max(0, g.size.width - 2 * Self.spacing)
            let n = TabOverviewGrid.columns(width: inner, minCard: Self.minCard, spacing: Self.spacing, cards: tabs.count + 1)
            let card = TabOverviewGrid.card(width: inner, columns: n, spacing: Self.spacing, area: (g.size.width, g.size.height))
            ScrollView {
                LazyVGrid(columns: Array(repeating: GridItem(.fixed(card.width), spacing: Self.spacing), count: n),
                          spacing: Self.spacing) {
                    ForEach(tabs) { tab in
                        OverviewCard(model: model, motion: motion, tab: tab, ids: tabs.map(\.id),
                                     current: tab.id == model.displayedTab?.id, mapHeight: card.height)
                    }
                    if let ws = model.window.selectedWorkspace, !model.canNewTab(ws).isHidden {
                        NewTabCard(model: model, motion: motion, ws: ws, height: card.height + OverviewCard.headerHeight)
                    }
                }
                .padding(.horizontal, Self.spacing)
                .padding(.top, Self.edge)
                .padding(.bottom, Self.spacing)
                // Empty space between and below the cards: a tap closes (a drag scrolls).
                .frame(minHeight: g.size.height, alignment: .top)
                .background {
                    Color.clear.contentShape(Rectangle()).onTapGesture { motion.close() }
                }
            }
            .scrollBounceBehavior(.basedOnSize)
            .frame(width: g.size.width, height: g.size.height)
            .overlay(alignment: .top) { OverviewEdge(motion: motion) }
        }
        .modifier(OverviewGrow(presence: motion.overview, reduceMotion: reduceMotion))
        .background { OverviewGround(presence: motion.overview) }
        .background { OverviewKeys(model: model, motion: motion) }
        .onDisappear {
            motion.targets = [:]
            motion.hover = nil
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tabOverview")
        .accessibilityAddTraits(.isModal)
        .debugFrame("tab-overview")
    }
}

/// The cards growing out of the capsule with the pull (anchored at the top, in proportion), fading in;
/// Reduce Motion: fading only.
private struct OverviewGrow: ViewModifier {
    let presence: PullPresence
    let reduceMotion: Bool

    func body(content: Content) -> some View {
        let p = presence.progress
        content
            .scaleEffect(reduceMotion ? 1 : 0.55 + 0.45 * p, anchor: .top)
            .opacity(Double(min(1, p * 1.6)))
    }
}

/// The overview's ground over the plates, coming with the pull.
private struct OverviewGround: View {
    let presence: PullPresence

    var body: some View {
        Rectangle().fill(.regularMaterial)
            .opacity(Double(presence.progress))
            .allowsHitTesting(false)
    }
}

/// Esc and ⌘. close it while a hardware keyboard is attached.
private struct OverviewKeys: View {
    let model: AppModel
    let motion: TabMotion

    var body: some View {
        #if os(iOS)
        if motion.overview.isOpen {
            // Closed with the focus where it was (Esc, a tap outside, the same tab picked), the keyboard
            // goes back to what had it; after a pick that moved the focus it is let go.
            let focus = Self.focus(model)
            KeyHolder(title: L10n.t("overview.close"), givesBack: { Self.focus(model) == focus }) { motion.close() }
                .frame(width: 1, height: 1)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
        #endif
    }

    private static func focus(_ model: AppModel) -> String {
        "\(model.displayedTab?.id ?? "")/\(model.focusedPaneId ?? "")"
    }
}

/// The overview's top edge: a push up there takes it away with the finger
/// (as a push up on the capsule does); a tap closes it.
private struct OverviewEdge: View {
    let motion: TabMotion
    @State private var pushing = false
    @Environment(\.theme) private var theme

    var body: some View {
        Capsule().fill(theme.color(.nativeTertiary))
            .frame(width: 36, height: 5)
            .frame(maxWidth: .infinity)
            .frame(height: TabOverview.edge)
            .contentShape(Rectangle())
            .onTapGesture { motion.close() }
            .gesture(DragGesture(minimumDistance: 4)
                .onChanged { v in
                    if !pushing {
                        pushing = true
                        motion.overview.begin()
                    }
                    motion.overview.change(dx: v.translation.width, dy: v.translation.height)
                }
                .onEnded { v in
                    guard pushing else { return }
                    pushing = false
                    if motion.overview.end(velocity: v.velocity.height) == .close { motion.hover = nil }
                })
            .accessibilityElement()
            .accessibilityLabel(L10n.t("overview.close"))
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { motion.close() }
            .accessibilityIdentifier("overview.edge")
    }
}

/// Registers a card's or tile's frame in the window's space for the pull's pick.
private struct OverviewTarget: ViewModifier {
    let motion: TabMotion
    let target: TabOverviewGrid.Target

    func body(content: Content) -> some View {
        content
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { r in
                motion.targets[target] = PaneGeometry.Rect(x: r.minX, y: r.minY, width: r.width, height: r.height)
            }
            .onDisappear { motion.targets[target] = nil }
    }
}

/// One tab in the overview.
private struct OverviewCard: View {
    let model: AppModel
    let motion: TabMotion
    let tab: TabInfo
    let ids: [String]
    let current: Bool
    let mapHeight: Double
    /// A swipe left: how far the card moved, and whether Rename and Close stay shown.
    @State private var swipe: CGFloat = 0
    @State private var revealed = false
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    static let headerHeight: Double = 44
    private static let action: CGFloat = 80
    private var machineId: String { model.window.selectedWorkspace?.machineId ?? "" }

    var body: some View {
        let c = model.displayedCatalog
        let mark = TabMark.of(tab, in: c, model: model, machineId: machineId).mark
        // A muted tab's state words are in its glyph's help tag only: the card sums its panes.
        let subtitle = ([L10n.count("panes", tab.paneIds.count)] + [mark.flatMap { $0.muted ? nil : $0.text }].compactMap { $0 })
            .joined(separator: " · ")
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate, style: .continuous)
        let hovered = motion.hover == .card(tab.id)
        let face = VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Text(tab.label.isEmpty ? L10n.t("common.untitled") : tab.label)
                    .font(.yahui(.macTabLabelSelected)).foregroundStyle(theme.color(.nativeText)).lineLimit(1)
                Text(subtitle).font(.yahui(.macTabSubtitle)).foregroundStyle(theme.color(.nativeSecondary)).lineLimit(1)
                Spacer(minLength: 0)
                StatusMarkView(mark)
            }
            .padding(.horizontal, 12)
            .frame(height: Self.headerHeight)
            PaneTiles(model: model, motion: motion, tab: tab, current: current)
                .frame(height: mapHeight)
                .padding([.horizontal, .bottom], 8)
        }
        .background(shape.fill(theme.color(.nativeCanvas)))
        .overlay(shape.strokeBorder(current || hovered ? theme.color(.link) : theme.color(.nativeSeparator),
                                    lineWidth: current || hovered ? 2 : 1))
        .overlay(alignment: .top) { CardTarget(owner: "card:\(tab.id)") }
        // A swipe left slides the card's face aside within its frame, uncovering Rename and Close.
        face
        .offset(x: swipe)
        .background(alignment: .trailing) { if swipe < -4 { actions } }
        .clipShape(shape)
        .contentShape(shape)
        .onTapGesture {
            if revealed { hide() } else { motion.pick(.card(tab.id)) }
        }
        .contextMenu { TabMenu(model: model, machineId: machineId, tab: tab) }
        .modifier(CardLift(model: model, tab: tab, ids: ids))
        .modifier(OverviewTarget(motion: motion, target: .card(tab.id)))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(tab.label)
        .accessibilityValue(subtitle)
        .accessibilityAddTraits(current ? [.isSelected, .isButton] : .isButton)
        .accessibilityIdentifier("overview.card.\(tab.label)")
        .accessibilityAction(named: L10n.t("menu.rename")) { rename() }
        .debugFrame("overview-card:\(tab.id)")
        .scaleEffect(hovered && !reduceMotion ? 1.03 : 1)
        .animation(reduceMotion ? nil : .spring(duration: 0.25), value: hovered)
        #if os(iOS)
        .gesture(SidePan(changed: { dx in
            let base: CGFloat = revealed ? -reveal : 0
            swipe = min(0, base + dx)
        }, ended: { dx, v in
            let base: CGFloat = revealed ? -reveal : 0
            let projected = base + dx + v * 0.2
            withAnimation(reduceMotion ? nil : .spring(duration: 0.3, bounce: 0.1)) {
                revealed = projected < -reveal / 2
                swipe = revealed ? -reveal : 0
            }
        }))
        #endif
    }

    /// How far the face slides to uncover the actions: Rename, and Close where the tab can be closed.
    private var reveal: CGFloat { model.canCloseTab(machineId, tab.id).isHidden ? Self.action : 2 * Self.action }

    /// Rename and Close at the card's trailing edge, the card's full height, uncovered by a swipe left.
    private var actions: some View {
        let close = model.canCloseTab(machineId, tab.id)
        return HStack(spacing: 0) {
            action(L10n.t("menu.rename"), .link, id: "overview.card.rename") { hide(); rename() }
            if !close.isHidden {
                action(ShortcutCommand.closeTab.title, .danger, id: "overview.card.close") {
                    hide()
                    Task { await model.requestCloseTab(machineId, tab.id) }
                }
                .disabled(!close.isEnabled)
            }
        }
    }

    private func action(_ title: String, _ color: ColorToken, id: String, _ run: @escaping () -> Void) -> some View {
        Button(action: run) {
            Text(title)
                .font(.yahui(.macTabLabelSelected))
                .foregroundStyle(.white)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 6)
                .frame(width: Self.action)
                .frame(maxHeight: .infinity)
                .background(theme.color(color))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(id)
    }

    private func rename() { model.beginRename(.tab, machineId: machineId, id: tab.id) }

    private func hide() {
        withAnimation(reduceMotion ? nil : .spring(duration: 0.3, bounce: 0.1)) {
            revealed = false
            swipe = 0
        }
    }
}

/// A card's layout: one tile per pane at its place in the split tree, its
/// last look with its agent, name and state; a tap opens the tab focused on
/// it, a long press lifts it to move the pane.
private struct PaneTiles: View {
    let model: AppModel
    let motion: TabMotion
    let tab: TabInfo
    /// The displayed tab: its focused pane's tile is outlined.
    let current: Bool
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var machineId: String { model.window.selectedWorkspace?.machineId ?? "" }

    var body: some View {
        let rects = PaneMap.rects(tab.layout, paneIds: tab.paneIds, gap: 0.025)
        GeometryReader { g in
            ForEach(rects, id: \.0) { id, r in
                tile(id)
                    .frame(width: max(0, r.w * g.size.width), height: max(0, r.h * g.size.height))
                    .position(x: r.midX * g.size.width, y: r.midY * g.size.height)
            }
        }
    }

    private func tile(_ paneId: String) -> some View {
        let focused = model.window.focusedPane(in: tab) == paneId
        let target = TabOverviewGrid.Target.tile(tab: tab.id, pane: paneId)
        let hovered = motion.hover == target
        let shape = RoundedRectangle(cornerRadius: 8, style: .continuous)
        return PaneThumbnailTile(model: model, image: motion.thumbnails.image(machineId: machineId, paneId: paneId),
                                 machineId: machineId, paneId: paneId)
            .overlay {
                if hovered || (focused && current) {
                    shape.strokeBorder(theme.color(.link), lineWidth: hovered ? 3 : 1.5)
                }
            }
            .scaleEffect(hovered && !reduceMotion ? 1.04 : 1)
            .animation(reduceMotion ? nil : .spring(duration: 0.2), value: hovered)
            .contentShape(shape)
            .onTapGesture { motion.pick(target) }
            .modifier(TileLift(machineId: machineId, paneId: paneId))
            .modifier(OverviewTarget(motion: motion, target: target))
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(focused ? [.isSelected, .isButton] : .isButton)
            .accessibilityIdentifier("overview.tile.\(paneId)")
            .debugFrame("overview-tile:\(paneId)")
    }
}

/// ＋ New Tab, last in the grid; a pane dropped on it moves into a new tab.
private struct NewTabCard: View {
    let model: AppModel
    let motion: TabMotion
    let ws: WorkspaceRef
    let height: Double
    @Environment(\.theme) private var theme

    var body: some View {
        let a = model.canNewTab(ws)
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate, style: .continuous)
        let hovered = motion.hover == .newTab
        Button { motion.pick(.newTab) } label: {
            Label(ShortcutCommand.newTab.title, systemImage: "plus")
                .font(.yahui(.macTabLabelSelected))
                .foregroundStyle(theme.color(a.isEnabled ? .nativeText : .nativeTertiary))
                .frame(maxWidth: .infinity, minHeight: height)
                .overlay(shape.strokeBorder(theme.color(hovered ? .link : .nativeSeparator),
                                            style: StrokeStyle(lineWidth: hovered ? 2.5 : 1.5, dash: [6, 4])))
                .contentShape(shape)
        }
        .buttonStyle(.plain)
        .disabled(!a.isEnabled)
        .modifier(NewTabDrop(model: model))
        .modifier(OverviewTarget(motion: motion, target: .newTab))
        .accessibilityIdentifier("overview.newTab")
        .debugFrame("overview-new-tab")
    }
}

/// What a card does with what is carried: a pane moves to its tab, a tab takes its place.
private struct CardLift: ViewModifier {
    let model: AppModel
    let tab: TabInfo
    let ids: [String]

    func body(content: Content) -> some View {
        #if os(iOS)
        if let machineId = model.window.selectedWorkspace?.machineId {
            content
                .onDrag { TouchLift.tabItem(machineId: machineId, tabId: tab.id) }
                .liftDrop(TabTarget.drop(model: model, owner: "card:\(tab.id)", machineId: machineId, tab: tab, ids: ids, springs: false))
        } else {
            content
        }
        #else
        content
        #endif
    }
}

/// A pane's tile lifts the pane (as a plate header does).
private struct TileLift: ViewModifier {
    let machineId: String
    let paneId: String

    func body(content: Content) -> some View {
        #if os(iOS)
        content.onDrag { TouchLift.paneItem(machineId: machineId, paneId: paneId) }
        #else
        content
        #endif
    }
}

/// A card under a carried pane or tab: outlined while it takes it, the reason while it refuses.
private struct CardTarget: View {
    let owner: String
    @Environment(\.theme) private var theme

    var body: some View {
        #if os(iOS)
        if let h = TouchLift.shared.hover, h.owner == owner {
            if let reason = h.outcome.reason {
                RefusalCapsule(text: reason).padding(.top, 8)
            } else if h.outcome != .home {
                DropFrame(width: DesignTokens.Layout.touchGap)
            }
        }
        #endif
    }
}
