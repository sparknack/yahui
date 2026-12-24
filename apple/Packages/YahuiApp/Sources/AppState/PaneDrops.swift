import Foundation

// Where a pane dragged by its header may be dropped on a plate, for the pointer (Mac) and touch
// (iPad): the runtime's capability entries and three client settings decide what is offered,
// never which runtime it is. `PaneDrop.zone` turns a point of a plate into one of the offered zones.

/// A drop the runtime carries out with several of its own commands (its capability list has
/// `entry`): offered only while its setting is on. All off by default; kept on this device
/// (`AppPreferences.paneDrops`), never sent.
public enum PaneDropSetting: String, Codable, CaseIterable, Identifiable, Sendable {
    /// Left of or above a pane of another tab.
    case otherTabLeftUp
    /// Right of or below a pane of the same tab.
    case sameTabRightDown
    /// Left of or above a pane of the same tab.
    case sameTabLeftUp

    public var id: String { rawValue }

    /// The capability entry of a runtime that composes this drop.
    public var entry: String {
        switch self {
        case .otherTabLeftUp: "pane.move:composed_left_up"
        case .sameTabRightDown: "pane.move:composed_same_tab"
        case .sameTabLeftUp: "pane.move:composed_same_tab_left_up"
        }
    }

    /// The switch's title (Mac and iPad).
    public var title: String { L10n.t("settings.paneDrop.\(rawValue)") }
    /// The switch's text: how it is done and what can go wrong.
    public var detail: String { L10n.t("settings.paneDrop.\(rawValue)Detail") }
    /// The title of the switches' page or section.
    public static var sectionTitle: String { L10n.t("settings.paneDrops") }
}

/// What a plate offers a carried pane: its centre swaps, its sides place the pane beside it.
public struct PaneDropOffer: Equatable, Sendable {
    public var swap: Bool
    public var sides: Set<PaneDirection>

    public init(swap: Bool = false, sides: Set<PaneDirection> = []) { self.swap = swap; self.sides = sides }

    public static let none = PaneDropOffer()

    /// What a plate of the carried pane's own tab (`sameTab`) or of another tab offers, from the
    /// capability entries of the pane's runtime (`supports`) and the settings switched on:
    ///
    /// | Drop | Offered when |
    /// | --- | --- |
    /// | same tab, swap | `pane.swap` |
    /// | same tab, right/down | `pane.move:same_tab`, or `pane.move:composed_same_tab` and its setting |
    /// | same tab, left/up | `pane.move:same_tab` and `pane.move:left_up`, or `pane.move:composed_same_tab_left_up` and its setting |
    /// | other tab, right/down | `pane.move` |
    /// | other tab, left/up | `pane.move:left_up`, or `pane.move:composed_left_up` and its setting |
    /// | other tab, swap | `pane.swap:cross_tab` |
    ///
    /// A move needs `pane.move` and a swap `pane.swap` as well.
    public static func of(sameTab: Bool, supports: (String) -> Bool, settings: Set<PaneDropSetting>) -> PaneDropOffer {
        func composed(_ s: PaneDropSetting) -> Bool { settings.contains(s) && supports(s.entry) }
        let leftUpDirect = supports("pane.move:left_up")
        let rightDown: Bool, leftUp: Bool, swap: Bool
        if sameTab {
            let direct = supports("pane.move:same_tab")
            rightDown = direct || composed(.sameTabRightDown)
            leftUp = (direct && leftUpDirect) || composed(.sameTabLeftUp)
            swap = supports("pane.swap")
        } else {
            rightDown = true
            leftUp = leftUpDirect || composed(.otherTabLeftUp)
            swap = supports("pane.swap") && supports("pane.swap:cross_tab")
        }
        var sides = Set<PaneDirection>()
        if supports("pane.move") {
            if rightDown { sides.formUnion([.right, .down]) }
            if leftUp { sides.formUnion([.left, .up]) }
        }
        return PaneDropOffer(swap: swap, sides: sides)
    }
}

/// A pane carried over a plate of a tab: what is offered there, and whether each command can run
/// now (disabled with its reason: offline, a tab zoomed in Herdr…).
public struct PaneDropTarget: Equatable, Sendable {
    public var offer: PaneDropOffer
    /// `pane.swap` with a plate there.
    public var swap: Availability
    /// `pane.move` beside a plate there.
    public var move: Availability

    public init(offer: PaneDropOffer, swap: Availability, move: Availability) {
        self.offer = offer; self.swap = swap; self.move = move
    }

    public static let none = PaneDropTarget(offer: .none, swap: .hidden, move: .hidden)
}

extension PaneDrop {
    /// Dropping `pane` on side `d` of `target`, both in `layout`, leaves the layout's splits as
    /// they are (the pane already sits on that side of the target as its sibling): the pane's
    /// home, nothing is sent.
    public static func isHome(_ layout: LayoutTree, pane: String, beside target: String, _ d: PaneDirection) -> Bool {
        guard pane != target, layout.paneIds.contains(pane), let rest = layout.removing(pane) else { return false }
        return rest.inserting(pane, beside: target, d).sameShape(as: layout)
    }
}

extension LayoutTree {
    /// The same splits, axes and panes in the same places, whatever the ratios.
    public func sameShape(as other: LayoutTree) -> Bool {
        switch (self, other) {
        case let (.pane(a), .pane(b)): return a == b
        case let (.split(axis, _, first, second), .split(otherAxis, _, otherFirst, otherSecond)):
            return axis == otherAxis && first.sameShape(as: otherFirst) && second.sameShape(as: otherSecond)
        default: return false
        }
    }
}

extension AppPreferences {
    /// Whether the composed drop `s` is offered.
    public func paneDrop(_ s: PaneDropSetting) -> Bool { paneDrops.contains(s) }

    public func setPaneDrop(_ s: PaneDropSetting, _ on: Bool) {
        if on { paneDrops.insert(s) } else { paneDrops.remove(s) }
    }
}

extension AppModel {
    /// The pane `paneId` carried over a plate of `tabId`: what its runtime and this device's settings
    /// offer there (`PaneDropOffer.of`), and whether a swap or a move there can run now. The
    /// pointer's drop and touch's (`TouchDrop.overPlate`) both ask this.
    public func paneDropTarget(_ machineId: String, _ paneId: String, overTab tabId: String) -> PaneDropTarget {
        guard let (p, t, c) = paneContext(machineId, paneId), let rt = c.runtime(p.runtimeId) else { return .none }
        let same = t.id == tabId
        var offer = PaneDropOffer.of(sameTab: same, supports: rt.supports, settings: preferences.paneDrops)
        // A tab of another workspace (shown after a rest on its row): only where that workspace takes the
        // pane, and no swap across workspaces.
        let across = c.tab(tabId).map { $0.workspaceId != p.workspaceId } ?? false
        if across {
            guard !canMovePane(machineId, paneId, toTab: tabId).isHidden else { return .none }
            offer.swap = false
        }
        return PaneDropTarget(offer: offer,
                              swap: same ? canSwapPane(machineId, paneId) : across ? .hidden : canSwapPane(machineId, paneId, acrossTo: tabId),
                              move: canMovePane(machineId, paneId, toTab: tabId))
    }

    /// `pane.swap` with a pane of another tab (`pane.swap:cross_tab`): not into or out of a tab
    /// zoomed in Herdr.
    public func canSwapPane(_ machineId: String, _ paneId: String, acrossTo tabId: String) -> Availability {
        guard let (p, t, c) = paneContext(machineId, paneId), c.runtime(p.runtimeId)?.supports("pane.swap:cross_tab") == true
        else { return .hidden }
        let a = availability("pane.swap", machineId: machineId, runtimeId: p.runtimeId, target: target(.pane, paneId, machineId))
        guard a.isEnabled else { return a }
        return t.sharedZoom != nil || c.tab(tabId)?.sharedZoom != nil ? .disabled(L10n.t("availability.zoomedTab")) : .enabled
    }
}

extension WindowState {
    /// A pane carried over tab `tabId` rested there: the tab opens, and the tab shown when the drag
    /// began (the first spring of the drag) is kept to go back to (`endSpringOpen`).
    public func springOpen(_ tabId: String, in workspaceId: String) {
        keepSpringReturn(workspaceId)
        selectTab(tabId, in: workspaceId)
    }

    /// A pane carried over the sidebar's row of workspace `ref` (row `rowId`) rested there: the window shows
    /// that workspace, and the workspace, row and tab shown when the drag began are kept to go back to.
    public func springOpen(workspace ref: WorkspaceRef, row rowId: String?) {
        guard selectedWorkspace != ref else { return }
        keepSpringReturn(ref.workspaceId)
        select(rowId: rowId, workspace: ref)
    }

    /// The first spring of the drag keeps what the window showed (its tab of `workspaceId` when no
    /// workspace is selected).
    private func keepSpringReturn(_ workspaceId: String) {
        guard springReturn == nil else { return }
        let w = selectedWorkspace?.workspaceId ?? workspaceId
        springReturn = SpringReturn(workspaceId: w, tabId: selectedTabs[w], workspace: selectedWorkspace, rowId: selectedRowId)
    }

    /// The drag ended. Without a drop taken (`taken` false: let go over nothing or on its own place,
    /// cancelled, refused) the window shows the tab the drag began in again; a drop taken leaves
    /// it where the drop put it, now a visit (Back / Forward, `onChange`). Nothing is kept for the
    /// next drag. A tab sprung open is no visit while the drag is under way.
    public func endSpringOpen(taken: Bool) {
        guard let r = springReturn else { return }
        springReturn = nil
        if taken { onChange?(); return }
        if let w = r.workspace, w != selectedWorkspace { select(rowId: r.rowId, workspace: w) }
        restoreTab(r.tabId, in: r.workspaceId)
    }

    /// A tab sprang open during the drag under way.
    public var sprangOpen: Bool { springReturn != nil }
}
