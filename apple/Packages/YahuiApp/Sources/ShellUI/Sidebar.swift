#if os(macOS)
import AppKit
#endif
import AppState
import ChatHost
import DesignSystem
import PaneLayout
import SwiftUI
import UniformTypeIdentifiers

/// The floating Liquid Glass sidebar: shared projects, machines with their workspaces and
/// worktrees (a machine is a quiet header at its rows' level; one running more than one runtime: a
/// header per runtime), unplaced terminals,
/// and, under Needs You, the agents in their groups; status, pending and attention marks; inline rename (Return or ⇧F2),
/// context menus per object, drag to reorder, empty states and the footer.
///
/// Above the list: the search field and the filter row (`SidebarHeader`); the window's filter
/// and search choose the lines (docs/01-overview/01.08 › Mac sidebar). The Mac's only: the iPad's sidebar is
/// the touch Home's lists.
///
/// One flat list: the model gives the lines shown (`AppModel.sidebarItems(filter:search:)`, a
/// collapsed row's children are not among them), and a `ScrollView` + `LazyVStack` draws them with
/// their indent, their own chevron, the selection and the drop line. No `List`: SwiftUI's
/// outline list raised inside its row updates on macOS 27.2 and left the window's update half done.
struct SidebarView: View {
    let shell: Shell
    @Binding var visibility: NavigationSplitViewVisibility
    /// The peek's instance: its own panel over the panes while the column is collapsed
    /// (`SidebarPeekPanel`). Its list never takes the keyboard; a picked row is reported.
    var floating = false
    var onPick: (() -> Void)? = nil
    // Kept here and handed down: a view whose `@State` holds a new object at every init
    // counts as changed, and the list's own view was evaluated again on every window resize.
    @State private var picked = SidebarPicked()
    /// The list's scroll bar (its scroll position: only the thumb reads it).
    @State private var scrollbar = SidebarScrollbar()
    /// What keeps the hover capsule away (only the capsule reads it).
    @State private var hover = SidebarHover()
    /// The workspace rows' pointer drag (the Mac's).
    @State private var rowDrag = SidebarRowDrag()

    var body: some View {
        let _ = PerfProbe.count("SidebarView")
        let _ = picked.set(onPick)
        SidebarContent(shell: shell, floating: floating, picked: picked, scrollbar: scrollbar, hover: hover, rowDrag: rowDrag)
            .modifier(SidebarGlass(shell: shell, visibility: $visibility, floating: floating))
            .environment(\.machineResourcePolling, floating || visibility != .detailOnly)
            #if os(macOS)
            .environment(\.sidebarShown, floating || visibility != .detailOnly)
            #endif
            // In the column the panel is the split view's own (its glass, its inset): the content
            // fills it. Floating over the panes (the peek), it is inset like one; no trailing
            // inset: the pane grid's leading inset supplies the single gap.
            .padding([.leading, .bottom], floating ? DesignTokens.Layout.macSidebarInset : 0)
            .debugFrame(floating ? "sidebar-peek-body" : "sidebar")
    }
}

/// Whom a picked row is reported to (the peek). A reference, so the list's inputs stay the same
/// objects when the window evaluates the sidebar again.
@MainActor final class SidebarPicked {
    private(set) var action: (() -> Void)?
    func set(_ action: (() -> Void)?) { self.action = action }
}

/// What keeps the list's hover capsule away (`SidebarHoverRule`): a drag in flight or an open
/// menu. The lines know only that the pointer is over them. The Mac watches the application's
/// events while the list is on screen (`watch`, `menu(open:)`); touch holds it while a pane or a
/// tab is carried.
@MainActor @Observable final class SidebarHover {
    /// A button held down moved past `SidebarPointerDrag.slop`: a row or a pane dragged, the
    /// scroll thumb, the window's strip.
    private(set) var dragging = false
    /// A menu is open: a row's context menu, the menu bar's.
    private(set) var menuOpen = false

    /// A drag in flight or a menu open: no hover capsule.
    var held: Bool {
        #if os(macOS)
        dragging || menuOpen
        #else
        TouchLift.shared.carried != nil
        #endif
    }

    @ObservationIgnored private var drag = SidebarPointerDrag()
    @ObservationIgnored private var monitor: Any?

    func menu(open: Bool) {
        if menuOpen != open { menuOpen = open }
    }

    #if os(macOS)
    /// The pointer's presses and moves, while the list is on screen. They are only read: every
    /// event goes on to the views.
    func watch(_ on: Bool) {
        if on, monitor == nil {
            monitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .leftMouseDragged, .leftMouseUp, .mouseMoved]) { [weak self] event in
                MainActor.assumeIsolated { _ = self?.take(event) }
                return event
            }
        } else if !on, let m = monitor {
            NSEvent.removeMonitor(m)
            monitor = nil
            drag = SidebarPointerDrag()
            if dragging { dragging = false }
            menu(open: false)
        }
    }

    private func take(_ event: NSEvent) {
        switch event.type {
        case .leftMouseDown: drag.take(.down(event.locationInWindow))
        case .leftMouseDragged: drag.take(.dragged(event.locationInWindow))
        case .leftMouseUp: drag.take(.up)
        case .mouseMoved: drag.take(.moved)
        default: return
        }
        if dragging != drag.dragging { dragging = drag.dragging }
    }
    #endif
}

/// The list and the footer (inputs: references and a flag, so the window's own evaluations
/// pass it by).
private struct SidebarContent: View {
    let shell: Shell
    let floating: Bool
    let picked: SidebarPicked
    let scrollbar: SidebarScrollbar
    let hover: SidebarHover
    let rowDrag: SidebarRowDrag
    /// Rows continue under the footer (scrolled): a hairline marks its edge.
    @State private var contentUnderFooter = false
    @FocusState private var listFocused: Bool
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var model: AppModel { shell.model }

    var body: some View {
        let _ = PerfProbe.count("SidebarContent")
        let filter = model.sidebarFilter
        // The peek has no search field: its list is not searched.
        let search = floating ? "" : shell.sidebarSearch
        let items = model.sidebarItems(filter: filter, search: search)
        let listKey = SidebarFilterRow.listKey(filter: filter, search: search)
        let cursorLine = SidebarPick.cursorLine(items, cursor: model.sidebar.terminalCursor)
        // A pending workspace switch: the line the capsule is lifted onto (nil: none of it is drawn).
        let lifted = model.workspaceStepping.target.flatMap { WorkspaceStepping.liftedLine(items, target: $0, tree: model.sidebar.shape) }
        // Needs You's own list: the capsule follows the focused pane's agent (`AppModel.capsuleRowId`).
        let needsYouList = filter == .needsYou && search.isEmpty
        // The workspaces' shortcut hints while modifiers are held (`ShortcutHints`).
        let hints = model.shortcutHintsHeld.map { held in
            model.shortcutHints(held: held) { model.entry($0, on: model.currentMenuTarget).availability.isEnabled }.workspaces
        }
        VStack(spacing: 0) {
            SidebarHeader(shell: shell, floating: floating)
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(items) { item in
                            SidebarLine(model: model, item: item, floating: floating, rowDrag: rowDrag, cursorLine: cursorLine,
                                        liftedLine: lifted, needsYouList: needsYouList,
                                        hint: hints.flatMap { h in item.row.flatMap(SidebarLine.workspace).flatMap { h[$0] } },
                                        openMark: openMark) { row in pick(row, clicked: true) }
                                .modifier(SidebarFirstClick())
                        }
                    }
                    // A row that changes agent group or place, a group that comes or goes, a fold: the lines slide to
                    // their new places, the ones that come or go fade (only the groups' own changes, not a filter's).
                    .animation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durBase),
                               value: model.agentsMotionKey(filter: filter, search: search))
                    .padding(.horizontal, SidebarMetrics.listInset)
                    // The selection capsule: one glass view under the rows, at the selected row
                    // (its anchor), in the scroll content so it scrolls with the row.
                    .backgroundPreferenceValue(SidebarSelectionAnchorKey.self) { anchor in
                        GeometryReader { proxy in
                            let target = anchor.map {
                                SidebarSelectionTarget(rowId: $0.rowId,
                                                       frame: SidebarSelectionGeometry.frame(row: proxy[$0.bounds], listWidth: proxy.size.width))
                            }
                            // `listKey` names the list shown (the filter and the search): a new one
                            // places the capsule without travel.
                            SidebarSelectionCapsule(target: target, listKey: listKey, lifted: lifted != nil)
                        }
                    }
                    // The hover capsule: under the line the pointer is over (`SidebarRowHover`), below
                    // the selection capsule.
                    .backgroundPreferenceValue(SidebarHoverAnchorKey.self) { anchor in
                        GeometryReader { proxy in
                            let line = anchor.map { SidebarHoverCapsule.Line(id: $0.lineId, row: proxy[$0.bounds], selected: $0.selected) }
                            SidebarHoverCapsule(line: line, listWidth: proxy.size.width, hover: hover)
                        }
                    }
                    .padding(.bottom, 6)
                }
                .scrollContentBackground(.hidden)
                // The Mac: no system scroller, whatever "Show scroll bars" says (under "Always" it
                // stayed in its own strip); the list's own thumb shows while it scrolls.
                #if os(macOS)
                .scrollIndicators(.never)
                .onScrollGeometryChange(for: SidebarScrollbar.Metrics.self) { SidebarScrollbar.Metrics($0) } action: { _, m in
                    scrollbar.update(m)
                }
                .overlay(alignment: .topTrailing) { SidebarScrollThumb(scrollbar: scrollbar) }
                .coordinateSpace(name: "workspace-list")
                // Where its rows can be seen: only there they take a dragged row.
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { rowDrag.list = $0 }
                #endif
                // The peek's list never takes the keyboard (the panes keep it).
                .focusable(!floating)
                .focused($listFocused)
                .focusEffectDisabled()
                .onKeyPress(.upArrow) { step(items, by: -1) }
                .onKeyPress(.downArrow) { step(items, by: 1) }
                .onKeyPress(.leftArrow) { open(items, false) }
                .onKeyPress(.rightArrow) { open(items, true) }
                // Return on a live unplaced terminal's line shows it; on a selected workspace row it renames
                // the row inline (the Mac's key monitor takes it first: `ShortcutAliases.handle`).
                .onKeyPress(.return) {
                    if model.showPeekAtCursor() { return .handled }
                    guard model.dialogs.rename == nil, let row = model.selectedRow, row.kind == .workspace,
                          let m = row.machineId, let w = row.workspaceId,
                          model.canRenameWorkspace(WorkspaceRef(machineId: m, workspaceId: w)).isEnabled else { return .ignored }
                    model.beginRename(.workspace, machineId: m, id: w)
                    return .handled
                }
                .contextMenu {
                    CommandItem(.newWorkspace, model, on: MenuTarget())
                }
                .onScrollGeometryChange(for: Bool.self) { g in
                    g.contentOffset.y + g.containerSize.height < g.contentSize.height - 1
                } action: { _, under in contentUnderFooter = under }
                // A row being renamed is scrolled into view, so its field is never hidden.
                .onChange(of: model.dialogs.rename?.id) { _, _ in
                    guard let r = model.dialogs.rename, r.object == .workspace,
                          let id = items.first(where: { $0.row?.kind == .workspace && $0.row?.workspaceId == r.id && $0.row?.machineId == r.machineId })?.id
                    else { return }
                    withAnimation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durBase)) {
                        proxy.scrollTo(id)
                    }
                }
                // The line a pending workspace switch lifted the capsule onto: kept in view.
                .onChange(of: lifted) { _, id in
                    guard let id else { return }
                    withAnimation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durBase)) {
                        proxy.scrollTo(id)
                    }
                }
                // A row shown from Search: scrolled to.
                .onChange(of: model.sidebar.reveal) { _, id in
                    guard let id else { return }
                    model.sidebar.reveal = nil
                    withAnimation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durBase)) {
                        proxy.scrollTo(id, anchor: .center)
                    }
                }
                .onChange(of: shell.sidebarListRequest) { _, r in
                    guard let r, !floating else { return }
                    shell.sidebarListRequest = nil
                    listRequest(r, items)
                }
                .debugFrame("sidebar-list")
            }
            // The rows end above the footer, never under it; a hairline marks
            // the edge while more rows continue below it.
            SidebarFooter(shell: shell)
                .overlay(alignment: .top) {
                    if contentUnderFooter {
                        Rectangle().fill(theme.color(.nativeSeparator)).frame(height: DesignTokens.Layout.macSeparator)
                            .debugFrame("footer-edge")
                    }
                }
        }
        // What keeps the hover capsule away: a drag in flight, a menu open.
        #if os(macOS)
        .onAppear {
            hover.watch(true)
            // A pane's drag takes the rows of the list (not the peek's) as targets.
            if !floating { PanePointerDrag.sidebarRows = { [rowDrag] in rowDrag.paneRows } }
        }
        .onDisappear {
            hover.watch(false)
            rowDrag.cancel()
            if !floating { PanePointerDrag.sidebarRows = nil }
        }
        .onReceive(NotificationCenter.default.publisher(for: NSMenu.didBeginTrackingNotification)) { _ in hover.menu(open: true) }
        .onReceive(NotificationCenter.default.publisher(for: NSMenu.didEndTrackingNotification)) { _ in hover.menu(open: false) }
        #endif
        // An agent mark's pane name (`SidebarAgentStack`), over the rows and clear of the list's clipping.
        .hoverTipHost()
    }

    private func pick(_ row: SidebarRow, clicked: Bool) {
        if shell.pickSidebarRow(row, clicked: clicked, floating: floating) { listFocused = true }
        // The peek's panel stays until the pointer leaves it.
        if floating { picked.action?() }
    }

    /// A click on an agent's mark at the end of `row`: the agent's pane (`Shell.openAgentMark`).
    private func openMark(_ row: SidebarRow, _ terminalId: String) {
        shell.openAgentMark(terminalId, on: row)
        if floating { picked.action?() }
    }

    private func step(_ items: [SidebarItem], by offset: Int) -> KeyPress.Result {
        let from = SidebarPick.cursorLine(items, cursor: model.sidebar.terminalCursor) ?? SidebarPick.line(items, selectedRowId: model.window.selectedRowId)
        guard let next = SidebarItems.step(items, from: from, by: offset) else { return .ignored }
        // A live unplaced terminal's line: the keyboard's place only; the selection stays.
        if let cursor = SidebarPick.cursor(next) {
            model.sidebar.terminalCursor = cursor
            return .handled
        }
        guard let row = SidebarPick.row(next) else { return .ignored }
        pick(row, clicked: false)
        return .handled
    }

    /// The field's ↓ (the first line, the list takes the keyboard), its Return (the first line opened) and a row
    /// shown from Search (the list takes the keyboard).
    private func listRequest(_ r: SidebarListRequest, _ items: [SidebarItem]) {
        switch r {
        case .focus:
            listFocused = true
        case .first:
            listFocused = true
            guard let first = SidebarItems.selectable(items).first else { return }
            if let cursor = SidebarPick.cursor(first) { model.sidebar.terminalCursor = cursor } else if let row = SidebarPick.row(first) { pick(row, clicked: false) }
        case .openFirst:
            guard let first = SidebarItems.selectable(items).first else { return }
            if let cursor = SidebarPick.cursor(first) {
                model.showPeek(terminalId: cursor.terminal.terminalId, machineId: cursor.terminal.machineId)
            } else if let row = SidebarPick.row(first) {
                pick(row, clicked: true)
            }
        }
    }

    /// ← closes the selected row, → opens it.
    private func open(_ items: [SidebarItem], _ open: Bool) -> KeyPress.Result {
        guard let line = SidebarPick.line(items, selectedRowId: model.window.selectedRowId),
              let item = items.first(where: { $0.id == line }), let row = item.row,
              let expanded = item.expanded, expanded != open else { return .ignored }
        model.sidebar.setCollapsed(row.id, !open)
        return .handled
    }
}

/// What the list does next with the keyboard (`Shell.sidebarListRequest`).
enum SidebarListRequest: Equatable { case focus, first, openFirst }

enum SidebarMetrics {
    /// The list's inset inside the glass, on each side.
    static let listInset: CGFloat = 8
    /// One level of nesting.
    static let indent: CGFloat = 14
    /// The chevron's column (Projects and Machines; the agent groups have none).
    static let chevron: CGFloat = 16
    static let rowHeight: CGFloat = 28
    /// A machine's header line (`SidebarLine.machineHeader`), below its room above.
    static let headerHeight: CGFloat = 22

    /// The width a workspace's key hint has in the gutter: from its place (1 pt inside the glass, `listInset` - 1
    /// before the row's edge) to the row's leading mark (`lead` in from the row's edge), less a 2 pt gap.
    static func hintWidth(lead: CGFloat) -> CGFloat { listInset - 1 + lead - 2 }
}

extension Shell {
    /// A row clicked (or reached with the arrow keys) in the list (`floating`: the peek's): selected.
    /// A click that switches to another workspace (or an agent's pane) hands the keyboard to the pane
    /// that has the focus there, as Back / Forward do; otherwise the list keeps it (Return renames).
    /// Returns whether the list takes the keyboard.
    func pickSidebarRow(_ row: SidebarRow, clicked: Bool, floating: Bool) -> Bool {
        DebugFrames.shared.event("sidebar-select \(row.id)")
        let before = model.window.selectedWorkspace
        model.select(rowId: row.id)
        let switched = model.window.selectedWorkspace != nil && model.window.selectedWorkspace != before
        if floating {
            // The peek's list has no keyboard to keep: the panes keep it.
            model.focusArea = .panes
            #if os(macOS)
            DispatchQueue.main.async { [weak self] in self?.focusDisplayedPane() }
            #endif
            return false
        }
        if clicked && switched && (row.kind == .workspace || row.kind == .agent) {
            DebugFrames.shared.event("focus panes (workspace switch \(row.id))")
            model.focusArea = .panes
            #if os(macOS)
            // On the next turn, after the click gave the list the keyboard: the list lets it go, and the
            // pane's view takes it now, or as it enters the window (a workspace not shown since launch has
            // no view yet; its claim takes the keyboard from nothing, never from the list).
            DispatchQueue.main.async { [weak self] in self?.keyboardToFocusedPane() }
            #endif
            return false
        }
        if model.focusArea != .sidebar { DebugFrames.shared.event("focus sidebar (click)") }
        model.focusArea = .sidebar
        return true
    }

    /// A click on an agent's mark at a row's end (`SidebarAgentStack`): the window shows the agent's pane, focused
    /// (`AppModel.showAgentPane`), and the pane takes the keyboard the click gave the list, as a workspace switch does.
    func openAgentMark(_ terminalId: String, on row: SidebarRow) {
        DebugFrames.shared.event("agent-mark \(terminalId)")
        guard model.showAgentPane(terminalId: terminalId, machineId: row.machineId) else { return }
        #if os(macOS)
        DispatchQueue.main.async { [weak self] in self?.keyboardToFocusedPane() }
        #endif
    }
}

/// Which row a line selects, and which line shows the selection (pure; tested).
enum SidebarPick {
    /// The row a click (or an arrow key) on the line selects: a tree row itself (an agent's opens the agent's
    /// workspace on its tab and pane, `AppModel.select`).
    static func row(_ item: SidebarItem) -> SidebarRow? {
        item.kind == .row ? item.row : nil
    }

    /// The line of the selected row in this list; nil when the list does not show it.
    static func line(_ items: [SidebarItem], selectedRowId: String?) -> String? {
        guard let selectedRowId else { return nil }
        return items.first { row($0)?.id == selectedRowId }?.id
    }

    /// The keyboard's place an arrow key gives the line: an unplaced terminal's (nil: the line selects a row).
    static func cursor(_ item: SidebarItem) -> SidebarTerminalCursor? {
        guard item.kind == .terminal, let t = item.terminal, let m = item.machineId else { return nil }
        return SidebarTerminalCursor(line: item.id, terminal: TerminalPeek(machineId: m, terminalId: t.id))
    }

    /// The line of the keyboard's place in this list; nil when it shows no such line.
    static func cursorLine(_ items: [SidebarItem], cursor: SidebarTerminalCursor?) -> String? {
        guard let cursor else { return nil }
        return items.first { $0.id == cursor.line }?.id
    }

    /// Whether the line (`row`: the row it selects) is drawn as the selected one: while the list shows the
    /// keyboard's place on a terminal's line (`cursorLine`), that line and no other; otherwise the selected row's.
    static func marks(line: String, row: String?, cursorLine: String?, selectedRowId: String?) -> Bool {
        if let cursorLine { return line == cursorLine }
        return row != nil && row == selectedRowId
    }
}

/// One line of the list.
private struct SidebarLine: View {
    let model: AppModel
    let item: SidebarItem
    let floating: Bool
    /// The workspace rows' drag on the Mac: their drop line is its.
    let rowDrag: SidebarRowDrag
    /// The line of the keyboard's place the list shows (`SidebarPick.cursorLine`): drawn as the selection.
    let cursorLine: String?
    /// The line a pending workspace switch lifts the capsule onto (`WorkspaceStepping.liftedLine`): drawn as the
    /// selection, and no other.
    let liftedLine: String?
    /// The list is Needs You's own: an agent's line is drawn as the selection when its agent runs in the focused pane.
    let needsYouList: Bool
    /// The row's workspace's shortcut hint while modifiers are held (`ShortcutHints.workspaces`).
    let hint: ShortcutHint?
    /// A click on one of the row's agent marks, with its terminal's id.
    let openMark: (SidebarRow, String) -> Void
    let pick: (SidebarRow) -> Void
    /// The iPad's drop line (`WorkspaceDropDelegate`): above this row (true), below it (false), none (nil).
    @State private var dropBefore: Bool?
    /// The iPad's: the workspace dragged over this row, read from the drag's payload (`WorkspaceDropDelegate`).
    @State private var dragged: WorkspaceRef?
    /// The pointer is over a machine's header: its chevron shows.
    @State private var headerHovered = false
    @Environment(\.theme) private var theme
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        let _ = PerfProbe.count("SidebarLine")
        switch item.kind {
        case .section:
            sectionHeader
        case .row:
            if let row = item.row { rowLine(row) }
        case .machine:
            if let row = item.row { machineHeader(row) }
        case .agentGroup:
            if let kind = item.agentGroup { agentGroupHeader(kind) }
        case .noWorkspaces:
            indented {
                VStack(alignment: .leading, spacing: 4) {
                    SidebarEmptyRow(text: L10n.t("empty.sidebar.noWorkspaces"))
                    Button(L10n.t("sidebar.newWorkspace")) { model.openNewWorkspace(machineId: item.machineId, runtimeId: item.runtimeId) }
                        .controlSize(.small)
                        .debugFrame("empty-new-workspace")
                }
                .padding(.vertical, 4)
            }
        case .noMachines:
            indented { emptyMachines.padding(.vertical, 4) }
        case .noAgents:
            indented { SidebarEmptyRow(text: L10n.t("empty.sidebar.noAgents")) }
        case .unplaced:
            unplacedLine
        case .terminal:
            if let t = item.terminal, let m = item.machineId { terminalLine(t, machineId: m) }
        case .noProjects:
            indented { SidebarEmptyRow(text: L10n.t("empty.sidebar.noProjects")) }
        case .noMembers:
            indented { SidebarEmptyRow(text: L10n.t("empty.sidebar.noWorkspaces")) }
        case .noResults:
            indented { SidebarEmptyRow(text: L10n.t("empty.sidebar.noResults")) }
                .debugFrame("sidebar-no-results")
        case .groupUnavailable:
            indented {
                Text(item.count == 1 ? L10n.t("sidebar.group.unavailableOne") : L10n.t("sidebar.group.unavailable", item.count ?? 0))
                    .font(.yahui(.macCaption))
                    .foregroundStyle(theme.color(.nativeTertiary))
            }
            .debugFrame("group-unavailable")
        }
    }

    // MARK: Lines

    private var sectionHeader: some View {
        let title = switch item.section {
        case .projects: L10n.t("sidebar.section.projects")
        case .machines: L10n.t("sidebar.section.machines")
        // Only a search's: over the agents, the filter that lists them (Needs You's own list has no section line).
        case .agents: L10n.t("sidebar.filter.needsYou")
        // A group's list has no section line.
        case .group: ""
        }
        return header(title, id: item.section == .agents ? (floating ? "peek-agents-header" : "agents-header") : "section:\(item.section.rawValue)")
    }

    /// A section's header line.
    private func header(_ title: String, id: String) -> some View {
        Text(title)
            .font(.yahui(.macCaption)).fontWeight(.semibold)
            .foregroundStyle(theme.color(.nativeSecondary))
            .padding(.horizontal, SidebarMetrics.listInset)
            .padding(.top, 10)
            .padding(.bottom, 2)
            .lineLimit(1)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityAddTraits(.isHeader)
            .debugFrame(id)
    }

    /// The line's leading part: its indent and, in Projects and Machines, the chevron's column
    /// (the agent groups and a group's list have none).
    private func indented<C: View>(chevron: Bool? = nil, toggle: (() -> Void)? = nil, height: CGFloat = SidebarMetrics.rowHeight,
                                   @ViewBuilder _ content: () -> C) -> some View {
        HStack(spacing: 0) {
            Color.clear.frame(width: CGFloat(item.depth) * SidebarMetrics.indent, height: 1)
            if item.section == .projects || item.section == .machines {
                Group {
                    if let open = chevron {
                        // Its action reads the row's state when it runs (`toggle`), not the line's.
                        Button {
                            DebugFrames.shared.event("chevron \(item.id)")
                            toggle?()
                        } label: {
                            Image(systemName: "chevron.right")
                                .font(.system(size: 10, weight: .semibold))
                                .foregroundStyle(theme.color(.nativeTertiary))
                                .rotationEffect(.degrees(open ? 90 : 0))
                                .frame(width: SidebarMetrics.chevron, height: height)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(L10n.t(open ? "sidebar.collapse" : "sidebar.expand"))
                        .debugFrame("chevron:\(item.id)")
                    } else {
                        Color.clear.frame(width: SidebarMetrics.chevron, height: 1)
                    }
                }
            }
            content()
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, SidebarMetrics.listInset)
        .frame(minHeight: height)
    }

    /// A workspace row's workspace.
    static func workspace(_ row: SidebarRow) -> WorkspaceRef? {
        guard row.kind == .workspace, let m = row.machineId, let w = row.workspaceId else { return nil }
        return WorkspaceRef(machineId: m, workspaceId: w)
    }

    private func rowLine(_ row: SidebarRow) -> some View {
        let selected = liftedLine.map { $0 == item.id } ?? cursorLine.map { $0 == item.id }
            ?? (needsYouList ? model.capsuleRowId(filter: .needsYou, searching: false) == row.id : model.window[selected: row.id])
        // A group's list is not ordered by the catalog: no row is dragged or reordered there (`order`); a carried
        // pane still goes into a new tab of a row's workspace (`ref`).
        let ref = workspaceRef(row)
        let order = item.section == .group ? nil : ref
        let drop = dropLine(order)
        return rowContent(row)
        // The selected row draws no background of its own: the list's selection capsule goes under it.
        .anchorPreference(key: SidebarSelectionAnchorKey.self, value: .bounds) {
            selected ? SidebarSelectionAnchor(rowId: row.id, bounds: $0) : nil
        }
        .overlay(alignment: drop == false ? .bottom : .top) {
            if drop != nil {
                Rectangle().fill(Color.accentColor).frame(height: DesignTokens.Layout.macDropLine).allowsHitTesting(false)
            }
        }
        // A pane dragged over the row would go into a new tab there.
        .overlay {
            if let ref, model.window.paneDropRow == ref { DropTargetMark() }
        }
        .contentShape(Rectangle())
        .modifier(RowPress(model: model, row: row, ref: order, rowDrag: rowDrag,
                           ghost: { AnyView(rowContent(row).debugFramesHidden(true)) }) { pick(row) })
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction { pick(row) }
        // In a group's list the menu also offers Remove from that group.
        .contextMenu { RowMenu(model: model, row: row, inGroupList: item.section == .group) }
        // Its workspace's shortcut, in the gutter at the list's leading edge, centred on the line; over the line,
        // never moving it.
        .overlay(alignment: .leading) {
            KeyHintCaps(hints: hint.map { [$0] } ?? [], id: "sidebar-hint:\(row.id)",
                        maxWidth: SidebarMetrics.hintWidth(lead: SidebarMetrics.listInset + CGFloat(item.depth) * SidebarMetrics.indent
                            + (item.section == .projects || item.section == .machines ? SidebarMetrics.chevron : 0)))
                .offset(x: 1 - SidebarMetrics.listInset)
        }
        .modifier(WorkspaceDragDrop(model: model, ref: order, framed: ref, rowId: row.id, rowDrag: rowDrag,
                                    dropBefore: $dropBefore, dragged: $dragged))
        // A row the pointer rests on is about to be clicked: its pane is preloaded first.
        .modifier(SidebarRowHover(lineId: item.id, selected: selected) { model.hoverPreload(row: row) })
    }

    /// A machine's header: the machine's name (and a runtime's) in the section labels' style, then a hairline,
    /// at the level of the lines below it. A click opens and closes them; it is never selected (no capsule, no
    /// hover capsule). The chevron shows while the pointer is over it or its lines are closed.
    /// An agent group's header, in the machine header's style: its name, how many agents it holds while folded,
    /// a hairline; the chevron at its end while the pointer is over it. A click opens or closes it.
    private func agentGroupHeader(_ kind: SidebarAgentGroupKind) -> some View {
        let open = item.expanded ?? true
        let toggle = { model.sidebar.setAgentGroupOpen(kind, !model.sidebar.isAgentGroupOpen(kind)) }
        return HStack(spacing: DesignTokens.Layout.macSidebarAttentionSpacing) {
            Text(L10n.t("sidebar.agents.\(kind.rawValue)")).font(.yahui(.macCaption)).fontWeight(.semibold)
                .foregroundStyle(theme.color(.nativeSecondary))
                .lineLimit(1)
            if let n = SidebarAgentGroups.headerNumber(item) {
                Text("\(n)").font(.yahui(.macCaption)).monospacedDigit()
                    .foregroundStyle(theme.color(.nativeTertiary))
                    .lineLimit(1)
                    .fixedSize()
                    .debugFrame("agent-group-count:\(kind.rawValue)")
            }
            Rectangle().fill(theme.color(.nativeSeparator))
                .frame(height: DesignTokens.Layout.macSeparator)
                .frame(minWidth: 0, maxWidth: .infinity)
                .accessibilityHidden(true)
            Image(systemName: "chevron.right")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(theme.color(.nativeTertiary))
                .rotationEffect(.degrees(open ? 90 : 0))
                .opacity(headerHovered ? 1 : 0)
                .accessibilityHidden(true)
        }
        .padding(.horizontal, SidebarMetrics.listInset)
        .frame(height: SidebarMetrics.headerHeight)
        .padding(.top, SidebarMetrics.rowHeight - SidebarMetrics.headerHeight)
        .contentShape(Rectangle())
        .onTapGesture(perform: toggle)
        .onHover { headerHovered = $0 }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits([.isHeader, .isButton])
        .accessibilityValue(L10n.t(open ? "sidebar.collapse" : "sidebar.expand"))
        .accessibilityAction { toggle() }
        .debugFrame("agent-group:\(kind.rawValue)")
    }

    private func machineHeader(_ row: SidebarRow) -> some View {
        let open = item.expanded ?? true
        let toggle = { model.sidebar.setCollapsed(row.id, !model.sidebar.isCollapsed(row.id)) }
        return indented(chevron: open && !headerHovered ? nil : open, toggle: toggle, height: SidebarMetrics.headerHeight) {
            SidebarLabel(model: model, row: row, expanded: open, runtime: item.runtime) { openMark(row, $0) }
        }
        // A row's height in all, the room above the text: it sits nearer its own lines than the ones above.
        .padding(.top, SidebarMetrics.rowHeight - SidebarMetrics.headerHeight)
        // A pending workspace switch to a row folded under it: the capsule is lifted onto the header.
        .anchorPreference(key: SidebarSelectionAnchorKey.self, value: .bounds) {
            liftedLine == item.id ? SidebarSelectionAnchor(rowId: item.id, bounds: $0) : nil
        }
        .contentShape(Rectangle())
        .onTapGesture(perform: toggle)
        .onHover { headerHovered = $0 }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits([.isHeader, .isButton])
        .accessibilityValue(L10n.t(open ? "sidebar.collapse" : "sidebar.expand"))
        .accessibilityAction { toggle() }
        .contextMenu { RowMenu(model: model, row: row) }
    }

    /// A tree row's line as drawn: its indent, its chevron, its label (also what follows the pointer
    /// while it is dragged).
    private func rowContent(_ row: SidebarRow) -> some View {
        indented(chevron: item.expanded, toggle: { model.sidebar.setCollapsed(row.id, !model.sidebar.isCollapsed(row.id)) }) {
            // In a group's list, line 2 starts with the member's machine (`item.text`).
            SidebarLabel(model: model, row: row, expanded: item.expanded == true, machine: item.text, runtime: item.runtime) {
                openMark(row, $0)
            }
            .padding(.vertical, 4)
        }
    }

    /// The drop line at the row of `ref`: above it (true), below it (false), none (nil).
    private func dropLine(_ ref: WorkspaceRef?) -> Bool? {
        #if os(macOS)
        ref.flatMap { rowDrag.line(at: $0) }
        #else
        dropBefore
        #endif
    }

    private var unplacedLine: some View {
        let id = item.id
        let toggle = { model.sidebar.setExpandedUnplaced(id, !model.sidebar.isExpandedUnplaced(id)) }
        return indented(chevron: item.expanded == true, toggle: toggle) {
            // The icon keeps the list's accent tint: the spec's prose asks for neutral
            // greys, its stylesheet draws sidebar row icons in `link`.
            Label(L10n.t("sidebar.unplaced"), systemImage: "rectangle.dashed")
                .font(.yahui(.macCaption))
                .foregroundStyle(theme.color(.nativeSecondary))
        }
        .contentShape(Rectangle())
        .onTapGesture(perform: toggle)
        .accessibilityAddTraits(.isButton)
        .debugFrame("unplaced-group:\(item.id)")
    }

    private func terminalLine(_ t: TerminalInfo, machineId: String) -> some View {
        // The keyboard's place (arrow keys) is drawn as the selection: the list's capsule goes under it.
        let selected = SidebarPick.marks(line: item.id, row: nil, cursorLine: cursorLine, selectedRowId: nil)
        return indented {
            HStack(spacing: 6) {
                AgentMark(kind: t.agentKind, size: 14)
                Text(t.label.isEmpty ? L10n.t("common.untitled") : t.label).font(.yahui(.macBody)).lineLimit(1)
                    .truncationMode(t.labelCut == .middle ? .middle : .tail)
                    .foregroundStyle(theme.color(.nativeText))
                Spacer(minLength: 0)
                // A muted terminal: the muted glyph.
                StatusMarkView(StatusMark.pane(t))
                PendingMark(busy: model.isBusy(.terminal, t.id, machineId: machineId),
                            unconfirmed: model.isUnconfirmed(.terminal, t.id, machineId: machineId))
            }
        }
        .anchorPreference(key: SidebarSelectionAnchorKey.self, value: .bounds) {
            selected ? SidebarSelectionAnchor(rowId: item.id, bounds: $0) : nil
        }
        .contentShape(Rectangle())
        // A click (and the default action) shows the terminal live over the pane area; on the Mac a
        // press that moves is the row's drag (a workspace row, a plate's side, a tab).
        .modifier(UnplacedRowPress(model: model, terminal: t, machineId: machineId, rowDrag: rowDrag))
        .accessibilityAddTraits(.isButton)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityAction { model.showPeek(terminalId: t.id, machineId: machineId) }
        .contextMenu {
            ActionItem(L10n.t("menu.terminal.openInNewTab"), model.canOpenInNewTab(terminalId: t.id, machineId: machineId)) {
                Task { await model.openInNewTab(terminalId: t.id, machineId: machineId) }
            }
            ActionItem(L10n.t("menu.terminal.openBeside"), model.canPlace(terminalId: t.id, machineId: machineId)) {
                Task { await model.place(terminalId: t.id, machineId: machineId, direction: .right) }
            }
            ActionItem(L10n.t("menu.terminal.openBelow"), model.canPlace(terminalId: t.id, machineId: machineId)) {
                Task { await model.place(terminalId: t.id, machineId: machineId, direction: .down) }
            }
            Divider()
            ActionItem(L10n.t("menu.endTerminal"), model.canEndTerminal(machineId, t.id), role: .destructive) {
                Task { await model.requestEndTerminal(machineId, t.id) }
            }
        }
        .modifier(SidebarRowHover(lineId: item.id, selected: selected))
        .debugFrame("unplaced:\(t.id)")
    }

    @ViewBuilder private var emptyMachines: some View {
        switch model.connection.phase {
        case .noInvite, .failed:
            VStack(alignment: .leading, spacing: 6) {
                SidebarEmptyRow(text: L10n.t("empty.sidebar.notConnected"))
                Button(L10n.t("empty.sidebar.connectionSettings")) { openSettings() }.controlSize(.small)
            }
        case .connecting:
            SidebarEmptyRow(text: L10n.t("common.waiting"))
        case .ready:
            if model.machineStore != nil {
                SidebarEmptyRow(text: L10n.t("machines.empty"))
            } else {
                SidebarEmptyRow(text: model.connection.allHubsDown ? L10n.t("connection.offline") : L10n.t("settings.machinesEmpty"))
            }
        }
    }

    private func workspaceRef(_ row: SidebarRow) -> WorkspaceRef? {
        guard row.kind == .workspace, let m = row.machineId, let w = row.workspaceId else { return nil }
        return WorkspaceRef(machineId: m, workspaceId: w)
    }
}

/// The Mac: a click on a line in a window that is not key, or while another app is in front, acts at once, as in the
/// active window (selects, folds, opens an agent's pane), and the app comes to the front. The lines hold no button
/// that closes or deletes (those are in their menus).
struct SidebarFirstClick: ViewModifier {
    func body(content: Content) -> some View {
        #if os(macOS)
        content.allowsWindowActivationEvents(true)
        #else
        content
        #endif
    }
}

/// A line the pointer is over publishes its bounds for the list's hover capsule
/// (`SidebarHoverAnchorKey`); `entered` runs as the pointer comes in. Touch never hovers.
private struct SidebarRowHover: ViewModifier {
    let lineId: String
    /// The line shows the selected row.
    let selected: Bool
    var entered: (() -> Void)? = nil
    @State private var inside = false

    func body(content: Content) -> some View {
        content
            .anchorPreference(key: SidebarHoverAnchorKey.self, value: .bounds) {
                inside ? SidebarHoverAnchor(lineId: lineId, bounds: $0, selected: selected) : nil
            }
            .onHover { on in
                inside = on
                if on { entered?() }
            }
    }
}

/// A workspace row's click. On the Mac a row that can move follows its own press (`SidebarRowDrag`):
/// a click unless the pointer moves `SidebarRowPress.slop` first, then the row's drag. A row being
/// renamed, a row that cannot move, and every row on the iPad (it drags by the system's drag,
/// `WorkspaceDragDrop`): a tap.
private struct RowPress: ViewModifier {
    #if os(macOS)
    @GestureState private var press: SidebarRowPress?
    #endif
    let model: AppModel
    let row: SidebarRow
    /// The row's workspace (nil: not a workspace row, or a member line of a group's list).
    let ref: WorkspaceRef?
    let rowDrag: SidebarRowDrag
    /// The row drawn again, to follow the pointer while it is dragged.
    let ghost: @MainActor () -> AnyView
    let pick: @MainActor () -> Void

    func body(content: Content) -> some View {
        #if os(macOS)
        // `canMoveWorkspace(ref, up:) != .hidden`, read from a value a status change leaves alone.
        if let ref, model.catalog.isMovable(ref), !renaming {
            let (model, rowDrag, ghost, pick) = (model, rowDrag, ghost, pick)
            content.gesture(DragGesture(minimumDistance: 0, coordinateSpace: .global)
                .updating($press) { v, state, _ in
                    if state == nil { state = SidebarRowPress(at: v.startLocation) }
                    _ = state?.moved(to: v.location)
                }
                .onChanged { v in rowDrag.changed(ref, at: v.location, from: v.startLocation, model: model, ghost: ghost) }
                .onEnded { v in if rowDrag.ended(ref, at: v.location, from: v.startLocation) { pick() } })
                // Move only the capsule on press. The gesture resets on cancellation,
                // and a drag gives the capsule back to the selected row.
                .transformAnchorPreference(key: SidebarSelectionAnchorKey.self, value: .bounds) { anchor, bounds in
                    if press?.dragging == false {
                        anchor = SidebarSelectionAnchor(rowId: row.id, bounds: bounds, pressed: true)
                    }
                }
        } else {
            content.onTapGesture(perform: pick)
        }
        #else
        content.onTapGesture(perform: pick)
        #endif
    }

    private var renaming: Bool {
        model.dialogs.rename.map { $0.object == .workspace && $0.id == row.workspaceId && $0.machineId == row.machineId } ?? false
    }
}

/// A workspace row as a drop target, and the drag of one that can move: within its group, machine
/// and runtime, a 2 pt line where it would land; refused drops show nothing and the not-allowed
/// cursor. No optimistic reorder: the row stays, ghosted with a spinner, until the catalog moves it.
/// The Mac: the app's own drag (`SidebarRowDrag`), the rows' frames its targets. The iPad: `onDrag` /
/// `onDrop` on the row; what is dragged is read from the drag's own payload by each row it enters,
/// never kept from the drag's start (SwiftUI ran the `onDrag` closure for a row's first drag only).
private struct WorkspaceDragDrop: ViewModifier {
    let model: AppModel
    /// The row's workspace where the row is reordered (nil in a group's list).
    let ref: WorkspaceRef?
    /// The row's workspace: on the Mac its frame is kept for drops (a pane's, and a reorder's where `ref` is set).
    var framed: WorkspaceRef?
    let rowId: String
    let rowDrag: SidebarRowDrag
    @Binding var dropBefore: Bool?
    @Binding var dragged: WorkspaceRef?

    func body(content: Content) -> some View {
        #if os(macOS)
        if let framed {
            let (rowDrag, rowId) = (rowDrag, rowId)
            content
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named("workspace-list")) } action: { rowDrag.frame(framed, $0, row: rowId) }
                .onAppear { rowDrag.shown(framed, true) }
                .onDisappear { rowDrag.shown(framed, false) }
        } else {
            content
        }
        #else
        if let ref {
            let drop = WorkspaceDropDelegate(model: model, target: ref, dropBefore: $dropBefore, dragged: $dragged)
            // `canMoveWorkspace(ref, up:) != .hidden`, read from a value a status change leaves alone.
            if model.catalog.isMovable(ref) {
                content
                    .onDrag { NSItemProvider(object: WorkspaceDropDelegate.payload(ref) as NSString) }
                    .onDrop(of: [.plainText], delegate: drop)
            } else {
                content.onDrop(of: [.plainText], delegate: drop)
            }
        } else {
            content
        }
        #endif
    }
}

#if !os(macOS)
private struct WorkspaceDropDelegate: DropDelegate {
    let model: AppModel
    let target: WorkspaceRef
    @Binding var dropBefore: Bool?
    /// The workspace dragged over this row: read from the drag's payload as the pointer enters the
    /// row (nil until the payload answers, and after the pointer leaves).
    @Binding var dragged: WorkspaceRef?

    static func payload(_ ref: WorkspaceRef) -> String { "\(ref.machineId)\n\(ref.workspaceId)" }

    private func upper(_ info: DropInfo) -> Bool { WorkspaceDrop.upper(info.location.y) }

    /// Asked once, as the pointer enters the row: it takes any text drag and reads its payload
    /// (the provider answers on another thread); until then `dropUpdated` refuses.
    func validateDrop(info: DropInfo) -> Bool {
        guard let provider = info.itemProviders(for: [.plainText]).first else { return false }
        dragged = nil
        let binding = $dragged, model = model, target = target
        _ = provider.loadObject(ofClass: NSString.self) { object, _ in
            let parts = ((object as? NSString).map { String($0) } ?? "").split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
            let ref = parts.count == 2 ? WorkspaceRef(machineId: parts[0], workspaceId: parts[1]) : nil
            Task { @MainActor in
                let ok = ref.map { $0 != target && model.siblings(target).contains($0) } ?? false
                DebugFrames.shared.event("drag-validate \(target.workspaceId) dragging=\(ref?.workspaceId ?? "nil") allowed=\(ok)")
                binding.wrappedValue = ref
            }
        }
        return true
    }

    func dropUpdated(info: DropInfo) -> DropProposal? {
        let d = WorkspaceDrop.destination(model, target: target, dragged: dragged, upper: upper(info))
        dropBefore = d.allowed ? upper(info) : nil
        return DropProposal(operation: d.allowed ? .move : .forbidden)
    }

    func dropExited(info: DropInfo) {
        dropBefore = nil
        dragged = nil
    }

    func performDrop(info: DropInfo) -> Bool {
        let moving = dragged
        let d = WorkspaceDrop.destination(model, target: target, dragged: moving, upper: upper(info))
        DebugFrames.shared.event("drag-drop \(target.workspaceId) allowed=\(d.allowed) before=\(d.before ?? "end")")
        dropBefore = nil
        dragged = nil
        guard d.allowed, let moving else { return false }
        let model = model
        Task { await model.moveWorkspace(moving, before: d.before) }
        return true
    }
}
#endif

/// The context menu of a sidebar row by kind.
private struct RowMenu: View {
    let model: AppModel
    let row: SidebarRow
    /// The row is a member line of the group the window's filter shows.
    var inGroupList = false

    var body: some View {
        let _ = PerfProbe.count("RowMenu")
        switch row.kind {
        case .workspace:
            if let m = row.machineId, let w = row.workspaceId {
                WorkspaceMenu(model: model, ref: WorkspaceRef(machineId: m, workspaceId: w),
                              listGroup: inGroupList ? model.filterGroup : nil)
            }
        case .agent:
            AgentMenu(model: model, row: row)
        case .machine:
            MachineMenu(model: model, row: row)
        case .project, .home:
            CommandItem(.newWorkspace, model, on: MenuTarget(machineId: row.machineId))
        }
    }
}

struct MachineMenu: View {
    let model: AppModel
    let row: SidebarRow
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        let _ = PerfProbe.count("MachineMenu")
        // A runtime's row: New Workspace on that runtime; the rest is the machine's.
        CommandItem(.newWorkspace, model, on: MenuTarget(machineId: row.machineId, runtimeId: row.runtimeId))
        Button(L10n.t("menu.machineSettings")) {
            model.settingsPage = "machines"
            openSettings()
        }
        if let store = model.machineStore,
           let managed = store.machine(hubKey: row.machineId.flatMap { model.connection.machine($0)?.hubKey }) {
            Divider()
            Button(L10n.t("machines.remove"), role: .destructive) { store.removing = managed }
        }
    }
}

/// The workspace menu: the row's context menu (the Mac sidebar's and the touch Home's) and the
/// menu bar's Workspace menu.
public struct WorkspaceMenu: View {
    let model: AppModel
    let ref: WorkspaceRef
    /// The group whose list the row is in: the menu offers Remove from it.
    var listGroup: SidebarGroupRow? = nil
    /// One item in place of Move Up and Move Down (the iPhone's Home: Reorder, its list's edit state).
    var reorder: ActionItem? = nil

    public init(model: AppModel, ref: WorkspaceRef, listGroup: SidebarGroupRow? = nil, reorder: ActionItem? = nil) {
        self.model = model; self.ref = ref; self.listGroup = listGroup; self.reorder = reorder
    }

    public var body: some View {
        let group = model.inGroup(ref)
        let t = MenuTarget(ref)
        CommandItem(.newTab, model, on: t)
        CommandItem(.newWorkspace, model, on: t)
        Divider()
        CommandItem(.renameWorkspace, model, on: t, title: L10n.t("menu.rename"))
        if let reorder {
            reorder
        } else {
            CommandItem(.moveWorkspaceUp, model, on: t, title: group ? L10n.t("menu.moveGroupUp") : nil)
            CommandItem(.moveWorkspaceDown, model, on: t, title: group ? L10n.t("menu.moveGroupDown") : nil)
        }
        Divider()
        CommandItem(.newWorktree, model, on: t)
        CommandItem(.openWorktree, model, on: t)
        CommandItem(.copyPath, model, on: t)
        // `machine:workspace` (`Local:w1`); hidden off Herdr.
        ActionItem(L10n.t("menu.copyHerdrAddress"), model.canCopyHerdrAddress(ref.machineId, workspace: ref.workspaceId),
                   symbol: MenuSymbol.copyHerdrAddress) {
            if let a = model.herdrAddress(ref.machineId, workspace: ref.workspaceId) { Platform.copy(a) }
        }
        if GroupEditing.offersGroups(model.sidebar.shape) {
            Divider()
            AddToGroupMenu(model: model, ref: ref)
            if let g = listGroup {
                ActionItem(L10n.t("menu.group.removeFrom", g.name), GroupEditing.availability(g), symbol: MenuSymbol.removeFromGroup) {
                    Task { await model.sidebar.removeFromGroup(g, [ref]) }
                }
            }
        }
        Divider()
        CommandItem(.removeWorktree, model, on: t, role: .destructive)
        CommandItem(.closeWorkspace, model, on: t, title: model.closesAsGroup(ref) ? L10n.t("menu.closeGroup") : nil, role: .destructive)
    }
}

/// Add to Workspace Group ▸: every group, a checkmark on those holding the workspace (choosing a
/// checked one removes it), groups that are not editable disabled; then New Workspace Group… (a
/// new group on the group home holding the workspace). A submenu on the Mac and the iPad alike.
struct AddToGroupMenu: View {
    let model: AppModel
    let ref: WorkspaceRef

    var body: some View {
        Menu {
            ForEach(GroupEditing.memberships(model.sidebar.shape.groups, of: ref)) { m in
                Toggle(m.group.name, isOn: Binding(get: { m.holds }, set: { _ in
                    Task { await model.toggleMembership(m.group, ref) }
                }))
                .disabled(!m.availability.isEnabled)
                .help(m.availability.reason ?? "")
            }
            if !model.sidebar.shape.groups.isEmpty { Divider() }
            ActionItem(L10n.t("menu.group.new"), model.newGroupAvailability, symbol: MenuSymbol.newGroup) { model.beginNewGroup(with: [ref]) }
        } label: {
            MenuItemLabel(L10n.t("menu.group.addTo"), symbol: MenuSymbol.addToGroup)
        }
    }
}

/// An agent row: Show, Rename, Mute Pane (Unmute Pane while its terminal is muted by its own flag), Close Pane.
private struct AgentMenu: View {
    let model: AppModel
    let row: SidebarRow

    var body: some View {
        let pane = row.machineId.flatMap { m in row.terminalId.flatMap { model.catalog.catalog(m)?.terminal($0)?.paneIds.first } }
        Button(L10n.t("menu.show")) { model.select(rowId: row.id) }
        if let m = row.machineId, let p = pane {
            ActionItem(L10n.t("menu.rename"), model.canRenamePane(m, p), symbol: ShortcutCommand.renamePane.symbol) {
                model.select(rowId: row.id)
                model.beginRename(.pane, machineId: m, id: p)
            }
            CommandItem(.toggleMutePane, model, on: MenuTarget(machineId: m, paneId: p))
            Divider()
            CommandItem(.closePane, model, on: MenuTarget(machineId: m, paneId: p), role: .destructive)
        }
    }
}

/// A row's label: symbol or provider mark, the title (an inline field while
/// renaming), caption, status, pending and attention marks. An Agents row of a
/// muted agent draws the muted glyph and no state words. A machine's row is its header
/// (`header`): no symbol, one line ending in a hairline.
struct SidebarLabel: View {
    let model: AppModel
    let row: SidebarRow
    /// Its children's lines are shown below it.
    let expanded: Bool
    /// In a group's list, the member's machine (first on line 2, `SidebarCaption.of`).
    var machine: String? = nil
    /// A machine's header of one of its runtimes: the runtime, after the name, always whole.
    var runtime: String? = nil
    /// A click on one of its agent marks (the Mac), with the terminal's id.
    var openMark: (String) -> Void = { _ in }

    /// Written out: the private states below would make the memberwise one private to this file.
    init(model: AppModel, row: SidebarRow, expanded: Bool, machine: String? = nil, runtime: String? = nil,
         openMark: @escaping (String) -> Void = { _ in }) {
        self.model = model; self.row = row; self.expanded = expanded; self.machine = machine; self.runtime = runtime
        self.openMark = openMark
    }

    /// The title, line 2: cut off where they are drawn (`TruncationProbe`); the help tag then has them in full.
    @State private var titleCut = false
    @State private var captionCut = false
    /// The pointer is over the row's agent marks (`SidebarAgentStackView`): the row's help tag gives way to their tip.
    @State private var overMarks = false
    @Environment(\.theme) private var theme

    /// `row` (from the sidebar's shape) with the status and attention it shows (observed per row):
    /// collapsed, rolled up from below; expanded, its own only (`SidebarRow.shown`).
    private var live: SidebarRow { model.sidebar.live(row).shown(expanded: expanded) }
    private var connection: ConnectionStore { model.connection }

    /// An image from its bytes (the Mac and the iPad).
    static func image(_ data: Data) -> Image? {
        #if os(macOS)
        NSImage(data: data).map { Image(nsImage: $0) }
        #else
        UIImage(data: data).map { Image(uiImage: $0) }
        #endif
    }

    /// An agent row's agent (its terminal's, from the catalog).
    private var agentKind: String? {
        guard let m = row.machineId, let t = row.terminalId else { return nil }
        return model.catalog.agentKind(m, t)
    }

    private var symbol: String {
        switch row.kind {
        case .project: "folder"
        case .machine: "desktopcomputer"
        case .home: "house"
        case .workspace: row.linkedWorktree ? "arrow.triangle.branch" : "folder"
        case .agent: "terminal"
        }
    }

    /// Why the row offers no actions, in words.
    private var stateText: String? {
        guard row.upgradeRequired || !row.reachable || row.stale else { return nil }
        let label = row.machineId.map { model.machineName($0) } ?? row.title
        if row.upgradeRequired {
            let notes = row.machineId.flatMap { connection.machine($0) }?.upgradeNotices ?? []
            return notes.isEmpty ? L10n.t("common.needsUpgrade", label) : "\(L10n.t("common.needsUpgrade", label)) (\(notes.joined(separator: "; ")))"
        }
        if !row.reachable { return L10n.t("connection.machineOffline", label) }
        if row.stale { return L10n.t("common.catalogUpdating", label) }
        return nil
    }

    /// Line 2: an agent row's "yahui · working" (Show agent status; a muted agent's without its state),
    /// a linked worktree's branch (the iPad only), a group member's machine (`SidebarCaption.of`).
    var caption: String? {
        SidebarCaption.of(model.withLiveStatus(live), showAgentStatus: model.preferences.showAgentStatus && !row.muted, need: need,
                          machine: machine, branch: Self.showsBranch, everyState: false)
    }

    /// The Mac's rows show their titles only: no branch under a linked worktree's.
    #if os(macOS)
    static let showsBranch = false
    #else
    static let showsBranch = true
    #endif

    /// A pending request of the row's agent (its watched conversation), outranking Herdr's status word;
    /// none for a muted agent.
    var need: RequestNeed? {
        guard row.kind == .agent, !row.muted, let m = row.machineId, let t = row.terminalId else { return nil }
        return model.requestNeed(m, terminalId: t)
    }

    private var target: CommandTarget? {
        guard let m = row.machineId else { return nil }
        switch row.kind {
        case .machine: return CommandTarget(.machine, m, machine: m)
        case .workspace: return row.workspaceId.map { CommandTarget(.workspace, $0, machine: m) }
        case .agent: return row.terminalId.map { CommandTarget(.terminal, $0, machine: m) }
        default: return nil
        }
    }

    private var renaming: Bool {
        model.dialogs.rename.map { $0.object == .workspace && $0.id == row.workspaceId && $0.machineId == row.machineId } ?? false
    }

    private var title: String { row.title.isEmpty ? L10n.t("common.untitled") : row.title }

    var mark: StatusMark? {
        if row.muted { return mutedMark }
        if let need { return StatusMark(state: .blocked, attention: max(live.attentionCount, 1), reason: live.status?.reason, need: need) }
        // A watched conversation whose live activity says it works reads working, not the backend's idle.
        if let s = model.withLiveStatus(live).status {
            return StatusMark(state: StatusMark.State(rawValue: s.state) ?? .idle, attention: max(live.attentionCount, s.attention ? 1 : 0),
                              reason: s.reason)
        }
        return live.attentionCount > 0 ? StatusMark(state: .blocked, attention: live.attentionCount) : nil
    }

    /// A muted agent's mark: the muted glyph, its terminal's state words in its help tag only (`StatusMark.pane`).
    private var mutedMark: StatusMark {
        let t = row.machineId.flatMap { m in
            row.terminalId.flatMap { model.catalog.catalog(m)?.terminal($0) }.map { model.withRequests($0, machineId: m) }
        }
        var mark = StatusMark.pane(t) ?? StatusMark(state: .idle, attention: 0)
        mark.attention = 0
        mark.muted = true
        return mark
    }

    /// Unavailable: the row's own state, or a pane being dragged that cannot go there (`AppModel.dimsWhileCarrying`).
    private var unavailable: Bool {
        row.disabled || model.window.carriedPane.map { model.dimsWhileCarrying($0.machineId, $0.paneId, row: row) } == true
    }

    var body: some View {
        let _ = PerfProbe.count("SidebarLabel")
        if row.kind == .machine { header } else { label }
    }

    /// The marks at a line's end: upgrade needed, offline, pending, status. On the Mac a row other than an agent's
    /// shows its agents' marks (`SidebarAgentStack`) for the status; an Agents row (its icon is its agent's mark) and
    /// the iPad's rows the status mark.
    @ViewBuilder private func marks(busy: Bool, stateText: String?) -> some View {
        if row.upgradeRequired {
            Image(systemName: "arrow.up.circle").foregroundStyle(theme.color(.attention)).help(stateText ?? "")
        } else if !row.reachable && row.kind == .machine {
            Circle().fill(theme.color(.nativeTertiary))
                .frame(width: DesignTokens.Layout.macStatusDot, height: DesignTokens.Layout.macStatusDot)
                .help(stateText ?? "")
        }
        PendingMark(busy: busy, unconfirmed: target.map { model.commands.isUnconfirmed($0) } ?? false)
        #if os(macOS)
        if row.kind == .agent {
            // The group says the state; the mark only says the agent waits for the user (`drawsMark`).
            if SidebarAgentGroups.drawsMark(mark) {
                StatusMarkView(mark)
                    .debugFrame("row-mark:\(row.id)")
            }
        } else {
            SidebarAgentStackView(marks: live.marks, rowId: row.id, reserve: row.kind != .machine, pointerOver: { overMarks = $0 },
                                  open: openMark)
        }
        #else
        StatusMarkView(mark)
            .debugFrame("row-mark:\(row.id)")
        #endif
    }

    /// A machine's header, one line: its name in the section labels' style, a runtime's name, its line 2
    /// words (offline, last seen, updating), its resources, then a hairline filling the rest up to its
    /// marks. Too narrow, the hairline gives way first, then the name is cut at its end.
    private var header: some View {
        let busy = target.map { model.commands.busy($0) } ?? false
        let caption = self.caption
        let stateText = self.stateText
        return HStack(spacing: DesignTokens.Layout.macSidebarAttentionSpacing) {
            Text(title).font(.yahui(.macCaption)).fontWeight(.semibold)
                .foregroundStyle(theme.color(.nativeSecondary))
                .lineLimit(1)
                .modifier(TruncationProbe(cut: $titleCut))
                .layoutPriority(1)
            if let runtime {
                Text(runtime).font(.yahui(.macCaption))
                    .foregroundStyle(theme.color(.nativeTertiary))
                    .lineLimit(1)
                    .fixedSize()
                    .debugFrame("row-runtime:\(row.id)")
            }
            if let caption {
                Text(caption).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeTertiary)).lineLimit(1)
                    .modifier(TruncationProbe(cut: $captionCut))
            } else if row.machineId.flatMap({ connection.machine($0) })?.isUpdating == true {
                // A quiet note while Yahui's own gateway there is replaced.
                Text(L10n.t("machines.updating")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeTertiary))
                    .lineLimit(1)
                    .debugFrame("updating:\(row.id)")
            }
            if model.preferences.showMachineResources, let machineId = row.machineId, connection.machine(machineId)?.reachable == true {
                MachineResourceLine(model: model, machineId: machineId).fixedSize()
            }
            Rectangle().fill(theme.color(.nativeSeparator))
                .frame(height: DesignTokens.Layout.macSeparator)
                .frame(minWidth: 0, maxWidth: .infinity)
                .accessibilityHidden(true)
                .debugFrame("machine-rule:\(row.id)")
            marks(busy: busy, stateText: stateText)
        }
        .opacity(unavailable ? 0.55 : 1)
        .help(SidebarRowHelp.text(state: stateText, title: title, caption: caption, titleCut: titleCut, captionCut: captionCut,
                                  overMarks: overMarks) ?? "")
        .accessibilityValue(stateText ?? "")
        .debugFrame("row:\(row.id)")
    }

    @ViewBuilder private var label: some View {
        let busy = target.map { model.commands.busy($0) } ?? false
        let caption = self.caption
        let stateText = self.stateText
        let renaming = self.renaming
        Label {
            HStack(spacing: DesignTokens.Layout.macSidebarAttentionSpacing) {
                VStack(alignment: .leading, spacing: DesignTokens.Layout.macSidebarStatusSpacing) {
                    if renaming {
                        InlineRenameField(model: model, placeholder: L10n.t("rename.placeholder.workspace"), font: .yahui(.macBody))
                    } else {
                        Text(title).font(.yahui(.macBody)).lineLimit(1)
                            .foregroundStyle(theme.color(unavailable ? .nativeSecondary : .nativeText))
                            .modifier(TruncationProbe(cut: $titleCut))
                    }
                    if let caption {
                        let line2 = Text(caption).font(.yahui(.macCaption))
                        line2.foregroundStyle(theme.color(.nativeSecondary)).lineLimit(1)
                            .modifier(TruncationProbe(cut: $captionCut))
                    }
                }
                Spacer(minLength: 0)
                marks(busy: busy, stateText: stateText)
            }
        } icon: {
            icon
        }
        .opacity(unavailable || (busy && row.kind == .workspace) ? 0.55 : 1)
        // The state's reason first; a title or line 2 cut off adds both in full.
        .help(SidebarRowHelp.text(state: stateText, title: title, caption: caption,
                                  titleCut: !renaming && titleCut, captionCut: captionCut, overMarks: overMarks) ?? "")
        .accessibilityValue(need?.text ?? (live.status?.attention == true ? L10n.t("sidebar.needsYou") : (stateText ?? "")))
        .debugFrame("row:\(row.id)")
    }

    @ViewBuilder private var icon: some View {
            // Agent rows show their agent's own mark (the terminal symbol for
            // unknown agents and plain shells); linked worktrees the design's branch glyph.
            let img = model.projectIcon(row).flatMap(Self.image)
            switch SidebarLeading.of(row, ownIcon: img != nil) {
            case .ownIcon:
                // A project on GitHub: its owner's picture, masked like the row's symbol (cross-faded in).
                img?.resizable().interpolation(.high).aspectRatio(contentMode: .fill)
                    .frame(width: 16, height: 16)
                    .clipShape(RoundedRectangle(cornerRadius: 4, style: .continuous))
                    .opacity(unavailable ? 0.5 : 1)
                    .transition(.opacity)
                    .accessibilityHidden(true)
                    .debugFrame("project-icon:\(row.title)")
            case .block(let hue):
                // The workspace's own colour, dimmed with its row.
                WorkspaceBlock(hue: hue, dark: theme.appearance == .dark)
                    .opacity(unavailable ? 0.5 : 1)
                    .debugFrame("workspace-block:\(row.title)")
            case .symbol:
                symbolIcon
            }
    }

    @ViewBuilder private var symbolIcon: some View {
            if row.kind == .workspace && row.linkedWorktree {
                WorktreeIcon(size: 15, color: theme.color(unavailable ? .nativeTertiary : .link))
                    .debugFrame("worktree-icon:\(row.title)")
            } else if row.kind == .agent, let kind = agentKind, AgentBrandIcon.hasMark(kind) {
                AgentBrandIcon(kind: kind, size: 15)
                    .opacity(unavailable ? 0.5 : 1)
                    .debugFrame("agent-mark:\(row.title)")
            } else {
                Image(systemName: symbol).foregroundStyle(theme.color(unavailable ? .nativeTertiary : .nativeSecondary))
            }
    }
}

/// Use the layout of the displayed text. A hidden copy would add a second
/// layout and two geometry observers per line to every visible row.
/// The layout is reduced to "cut off" where it is read, and only that flag is bound: the layout itself
/// is new on every frame of an animated change (a colour, a place), and an action bound to it was run
/// several times in one frame when many rows changed at once (a machine going away or coming back).
struct TruncationProbe: ViewModifier {
    @Binding var cut: Bool

    func body(content: Content) -> some View {
        content
            .overlayPreferenceValue(Text.LayoutKey.self) { layouts in
                Color.clear.preference(key: TextCutKey.self, value: layouts.contains { $0.layout.isTruncated })
            }
            .onPreferenceChange(TextCutKey.self) { truncated in
                if cut != truncated { cut = truncated }
            }
    }
}

/// Some text below is cut off where it is drawn (`TruncationProbe`).
private struct TextCutKey: SwiftUI.PreferenceKey {
    static let defaultValue = false
    static func reduce(value: inout Bool, nextValue: () -> Bool) { value = value || nextValue() }
}

struct SidebarEmptyRow: View {
    let text: String
    @Environment(\.theme) private var theme

    var body: some View {
        Text(text).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeSecondary))
    }
}

/// The sidebar footer (sidebar-footer): row 1 New Workspace…; row 2 the
/// Settings gear and the status slot: the usage meters when healthy (up to
/// three providers, `UsageSlotView`), "Reconnecting · m" (with a spinner)
/// then one ring for the worst usage window, or "Offline · showing cached"
/// with no usage. Clicking the pill opens the status popover: every
/// machine and how it is reached, then Settings… ⌘,. Not built: Retry, the
/// popover's usage section, the usage panel a meter's click opens, Settings
/// › Usage.
private struct SidebarFooter: View {
    let shell: Shell
    @State private var showDetails = false
    @State private var showForwards = false
    @State private var gearHovered = false
    @Environment(\.theme) private var theme
    @Environment(\.openSettings) private var openSettings

    private typealias Layout = DesignTokens.Layout
    private var model: AppModel { shell.model }

    var body: some View {
        let _ = PerfProbe.count("SidebarFooter")
        let c = model.connection
        let slot = ConnectionSlot.of(phase: c.phase, hubs: c.hubs, machines: c.machines, settled: c.discoverySettled)
        VStack(alignment: .leading, spacing: 0) {
            if !model.canNewWorkspace.isHidden {
                Button { model.openNewWorkspace() } label: {
                    Label(L10n.t("sidebar.newWorkspace"), systemImage: "plus")
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .foregroundStyle(theme.color(.nativeText))
                .padding(.horizontal, Layout.macSidebarRowInset)
                .padding(.vertical, 8)   // sidebar-footer rows: 8 × mac-sidebar-row-inset
                .help([L10n.t("sidebar.newWorkspace"), model.shortcuts.chord(.newWorkspace)?.display].compactMap { $0 }.joined(separator: " "))
                .debugFrame("footer-new-workspace")
            }
            HStack(spacing: Layout.macStatusPillSpacing) {
                SettingsButton {
                    Image(systemName: "gearshape")
                        .font(.yahui(.macRoundButtonGlyph))
                        .foregroundStyle(theme.color(gearHovered ? .nativeText : .nativeSecondary))
                        .frame(width: Layout.macGearButton, height: Layout.macGearButton)
                        .background { if gearHovered { Circle().fill(theme.color(.nativeHoverFill)) } }
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .onHover { gearHovered = $0 }
                .help("\(L10n.t("sidebar.settings")) ⌘,")
                .accessibilityLabel(L10n.t("sidebar.settings"))
                .debugFrame("footer-settings")
                // Update: only while an update of the app is offered (UpdateStore.showsButton).
                if let updates = model.updates, updates.showsButton { UpdateButton(store: updates) }
                // The free room, the pills and the usage meters, at the trailing end (`UsageSlotView`).
                UsageSlotView(shown: model.usage.shown, slot: UsageMeters.slot(slot),
                              machineName: { [model] in model.machineName($0) }) {
                    // ⇄ n: only while a forward exists (localhost links of other machines; 01.06).
                    if !model.forwards.forwards.isEmpty {
                        let n = model.forwards.forwards.count
                        Button { showForwards.toggle() } label: {
                            HStack(spacing: 4) {
                                Image(systemName: "arrow.left.arrow.right").font(.system(size: 10, weight: .semibold))
                                Text("\(n)").font(.yahui(.macCaption)).monospacedDigit()
                            }
                            .padding(.horizontal, Layout.macStatusPillPadding)
                            .frame(height: Layout.macStatusPillHeight)
                            .background(Capsule().fill(theme.color(.nativeHoverFill)))
                            .foregroundStyle(theme.color(.nativeSecondary))
                        }
                        .buttonStyle(.plain)
                        .help(n == 1 ? L10n.t("forward.indicatorOne") : L10n.t("forward.indicator", n))
                        .accessibilityLabel(n == 1 ? L10n.t("forward.indicatorOne") : L10n.t("forward.indicator", n))
                        .popover(isPresented: $showForwards, arrowEdge: .top) { ForwardsPopover(model: model) }
                        .debugFrame("forwards-pill")
                    }
                    if let text = slot.text {
                        let tone: ColorToken = slot == .offline ? .danger : .attention
                        Button { showDetails.toggle() } label: {
                            HStack(spacing: 5) {
                                if case .reconnecting = slot { ProgressView().controlSize(.mini) }
                                Text(text).font(.yahui(.macCaption)).lineLimit(1)
                            }
                            .padding(.horizontal, Layout.macStatusPillPadding)
                            .frame(height: Layout.macStatusPillHeight)
                            .background(Capsule().fill(theme.color(tone).opacity(DesignTokens.Opacity.macStatusPillFill)))
                            .foregroundStyle(theme.color(tone))
                        }
                        .buttonStyle(.plain)
                        .popover(isPresented: $showDetails, arrowEdge: .top) { StatusPopover(shell: shell, close: { showDetails = false }) }
                        .debugFrame("connection-pill")
                    }
                }
            }
            .padding(.leading, Layout.macSidebarRowInset - (Layout.macGearButton - 16) / 2)
            .padding(.trailing, Layout.macSidebarInset + 4)
            .padding(.vertical, 4)
        }
        .padding(.top, 4)
        .padding(.bottom, 6)
    }
}

/// The Update button beside the Settings button (shown only while an update is offered): a pill
/// in the accent colour; while the update downloads or installs, a spinner in it. Clicking it
/// shows the release notes with Install and Relaunch.
private struct UpdateButton: View {
    let store: UpdateStore
    @Environment(\.theme) private var theme
    private typealias Layout = DesignTokens.Layout

    var body: some View {
        Button { store.openNotes() } label: {
            HStack(spacing: 5) {
                if store.phase.installable {
                    Image(systemName: "arrow.down.circle.fill").font(.system(size: 11, weight: .semibold))
                } else {
                    ProgressView().controlSize(.mini)
                }
                Text(L10n.t("updates.button")).font(.yahui(.macCaption)).lineLimit(1)
            }
            .padding(.horizontal, Layout.macStatusPillPadding)
            .frame(height: Layout.macStatusPillHeight)
            .background(Capsule().fill(theme.color(.nativeAccent).opacity(DesignTokens.Opacity.macStatusPillFill)))
            .foregroundStyle(theme.color(.nativeAccent))
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .help(store.phase.offer.map { L10n.t("updates.title", $0.version) } ?? "")
        .popover(isPresented: Binding(get: { store.showsNotes }, set: { store.showsNotes = $0 }), arrowEdge: .top) {
            UpdateNotes(store: store)
        }
        .debugFrame("footer-update")
    }
}

/// The Update button's popover: the version offered, its release notes, Later and Install and
/// Relaunch (a progress bar while it downloads).
private struct UpdateNotes: View {
    let store: UpdateStore
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let offer = store.phase.offer {
                Text(L10n.t("updates.title", offer.version)).font(.yahui(.macHeadline))
                if !offer.notes.isEmpty {
                    ScrollView {
                        Text(offer.notes)
                            .font(.yahui(.macBody))
                            .foregroundStyle(theme.color(.nativeText))
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .frame(maxHeight: 280)
                }
                if case .downloading(_, let progress) = store.phase {
                    ProgressView(value: progress ?? 0).progressViewStyle(.linear)
                }
                HStack {
                    Spacer()
                    Button(L10n.t("updates.later")) { store.showsNotes = false }
                        .keyboardShortcut(.cancelAction)
                    Button(L10n.t("updates.install")) { store.install() }
                        .keyboardShortcut(.defaultAction)
                        .disabled(!store.phase.installable)
                        .debugFrame("update-install")
                }
            }
        }
        .padding(14)
        .frame(width: 340)
        .debugFrame("update-notes")
    }
}

/// The status popover: every machine with how it is reached, then Settings….
private struct StatusPopover: View {
    let shell: Shell
    let close: () -> Void
    @Environment(\.theme) private var theme
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        let model = shell.model
        VStack(alignment: .leading, spacing: 8) {
            Text(L10n.t("sidebar.machines")).font(.yahui(.macCaption)).bold().foregroundStyle(theme.color(.nativeSecondary))
            ForEach(MachineRouteLine.lines(model.connection.machines)) { line in
                HStack(spacing: 8) {
                    Circle().fill(theme.color(line.reachable ? .success : line.reconnecting ? .attention : .nativeTertiary))
                        .frame(width: DesignTokens.Layout.macStatusDot, height: DesignTokens.Layout.macStatusDot)
                    Text(line.label).font(.yahui(.macBody))
                    Spacer(minLength: 12)
                    Text(line.route).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                }
            }
            if model.connection.machines.isEmpty {
                Text(L10n.t("settings.machinesEmpty")).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeSecondary))
            }
            Divider()
            NetworkDebugButton(model: model, close: close)
            Button {
                close()
                model.settingsPage = "connection"
                openSettings()
            } label: {
                HStack { Text(L10n.t("sidebar.settings")); Spacer(); Text("⌘,").foregroundStyle(theme.color(.nativeSecondary)) }
            }
            .buttonStyle(.plain)
            .debugFrame("popover-settings")
        }
        .padding(14)
        .frame(minWidth: 240)
        .debugFrame("status-popover")
    }
}

/// The sidebar's panel (sidebar-glass). In the split view's column it is the column's own panel:
/// the system draws the sidebar column as a glass panel and the content fills it, nothing of ours
/// drawn over it (a second glass inside it showed two edges). Floating over the panes (the peek)
/// it is ours, `.sidebarPeek`: with the Liquid Glass pane background the glass the Glass
/// appearance setting picks (Light `.clear`, Standard `.regular`, Strong `.regular` tinted with
/// the label colour at 12%), otherwise the solid canvas whatever the Opacity (the panes' text
/// would show through a translucent fill); a 16pt
/// rounded rectangle with a hairline, inset 8pt. Either way it reaches under the titlebar so the
/// traffic lights sit inside it, with Toggle Sidebar at the end of their row (`PanelTopStrip`).
private struct SidebarGlass: ViewModifier {
    let shell: Shell
    @Binding var visibility: NavigationSplitViewVisibility
    /// Over the panes: the floating surfaces' shadow (the toasts').
    let floating: Bool
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        content.background {
            if floating {
                let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate)
                Color.clear
                    .yahuiSurface(.sidebarPeek, in: shape)
                    .overlay(shape.strokeBorder(theme.color(.nativeSeparator), lineWidth: DesignTokens.Layout.macSeparator))
                    .yahuiShadow(.toast)
                    .padding(.top, DesignTokens.Layout.macSidebarInset)
                    .debugFrame("sidebar-peek-glass")
                    .ignoresSafeArea(.container, edges: Platform.titleBarEdges)
            } else {
                // Where the column's panel is (the checks find Toggle Sidebar at its top trailing corner).
                Color.clear
                    .debugFrame("sidebar-glass")
                    .ignoresSafeArea(.container, edges: Platform.titleBarEdges)
            }
        }
        // Full screen: no titlebar strip (the window does not move); Toggle Sidebar ends the header's
        // first row (`SidebarHeader`), where the strip lay over the search field and took its clicks.
        .modifier(PanelTopStrip(shell: shell, id: "sidebar-drag-strip", alignment: .topTrailing, shown: !shell.windowFullScreen) {
            SidebarToggle(placement: .sidebar, visibility: $visibility,
                          chord: shell.model.shortcuts.chord(.toggleSidebar)?.display)
        })
    }
}

/// Where a side panel's top strip goes: from the panel's top (the window's top, or below it by
/// the system's inset of a floating panel) down to the title bar's bottom, and at least to the
/// tab row's bottom; the panel's toggle sits on the tab row's line (`macSidebarInset` below the
/// window content's top), so it lines up with the tab bar and the traffic lights however far
/// the system insets the panel.
struct PanelStripMetrics: Equatable {
    /// The toggle row's top, from the panel's top.
    let rowTop: CGFloat
    /// The strip's height, from the panel's top.
    let height: CGFloat

    /// `panelTop`: the panel's top below the window content's top; `safeTop`: how far the title
    /// bar reaches into the panel.
    init(panelTop: CGFloat, safeTop: CGFloat) {
        rowTop = max(0, DesignTokens.Layout.macSidebarInset - panelTop)
        height = max(safeTop, rowTop + DesignTokens.Layout.macTabCapsuleHeight)
    }
}

/// A side panel's top strip (the traffic lights' row of the sidebar, the same row of the
/// inspector), edge to edge: it moves the window and takes the title bar's double-click, and
/// holds the panel's toggle. Above the content: in the background the list's scroll view, which
/// reaches under the titlebar, took those clicks, and a button in the background under the
/// titlebar strip did not take clicks. The traffic lights are AppKit's, above all content.
struct PanelTopStrip<Toggle: View>: ViewModifier {
    let shell: Shell
    /// The strip's debug frame.
    let id: String
    /// The corner the toggle sits in: the panel's inner corner on the tab row's line.
    let alignment: Alignment
    /// The strip is there (the sidebar's only while the window has a titlebar).
    var shown = true
    @ViewBuilder let toggle: Toggle

    func body(content: Content) -> some View {
        content.overlay(alignment: .top) {
            // The content's top is the title bar's bottom (a reader under the title bar is told no inset).
            if shown { GeometryReader { safe in
                let titleBarBottom = safe.frame(in: .global).minY
                GeometryReader { panel in
                    let top = panel.frame(in: .global).minY
                    // In full screen the window's content moves down while the menu bar shows: so does the tab row.
                    let strip = PanelStripMetrics(panelTop: top - shell.fullScreenTopInset, safeTop: titleBarBottom - top)
                    ZStack(alignment: alignment) {
                        Color.clear
                            .frame(height: strip.height)
                            .windowDragArea(shell)
                            .debugFrame(id)
                        toggle
                            .frame(height: DesignTokens.Layout.macTabCapsuleHeight)
                            .padding(alignment.horizontal == .leading ? .leading : .trailing, DesignTokens.Layout.macSidebarInset)
                            .padding(.top, strip.rowTop)
                    }
                    .frame(maxWidth: .infinity, alignment: alignment)
                }
                .ignoresSafeArea(.container, edges: Platform.titleBarEdges)
            } }
        }
    }
}

/// The side panels' toggles (Toggle Sidebar, Hide Inspector): one shared part (design 1795615900,
/// "One component, one look"), a plain 28pt button. Inside a panel while it shows (glass never
/// stacks on glass); Toggle Sidebar also at the start of the tab bar while the sidebar is hidden.
struct PanelToggleButton: View {
    let systemImage: String
    let label: String
    /// The shortcut shown in the help tag ("Hide Sidebar ⌃⌘S").
    let chord: String?
    let id: String
    let action: () -> Void
    @State private var hovered = false
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: action) {
            Image(systemName: systemImage)
                .font(.yahui(.macRoundButtonGlyph))
                .foregroundStyle(theme.color(hovered ? .nativeText : .nativeSecondary))
                .frame(width: Platform.touch(DesignTokens.Layout.macSidebarToggle), height: Platform.touch(DesignTokens.Layout.macSidebarToggle))
                .background {
                    if hovered {
                        RoundedRectangle(cornerRadius: DesignTokens.Radius.option).fill(theme.color(.nativeHoverFill))
                    }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .accessibilityLabel(label)
        .debugFrame(id)
        .help([label, chord].compactMap { $0 }.joined(separator: " "))
    }
}

/// Toggle Sidebar: in the sidebar's top strip while it shows, at the start of the tab bar after
/// the traffic lights while it is hidden.
struct SidebarToggle: View {
    enum Placement { case sidebar, tabBar }
    let placement: Placement
    @Binding var visibility: NavigationSplitViewVisibility
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// The shortcut shown in the help tag ("Hide Sidebar ⌃⌘S").
    var chord: String?

    var body: some View {
        PanelToggleButton(systemImage: "sidebar.left",
                          label: L10n.t(visibility == .detailOnly ? "menu.showSidebar" : "menu.hideSidebar"),
                          chord: chord, id: placement == .tabBar ? "toggle-sidebar" : "sidebar-toggle") {
            withAnimation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durBase)) {
                visibility = visibility == .detailOnly ? .all : .detailOnly
            }
        }
    }
}

extension String {
    var nilIfEmpty: String? { isEmpty ? nil : self }
}

/// The forwards popover: per forward the machine, `remote → local`, the state, open connections,
/// bytes (and "via relay" while every byte counts there), with Open, Copy URL, Stop; Stop All.
struct ForwardsPopover: View {
    let model: AppModel
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(L10n.t("forward.title")).font(.yahui(.macCaption)).bold().foregroundStyle(theme.color(.nativeSecondary))
            ForEach(model.forwards.forwards) { f in
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Circle().fill(theme.color(dot(f.state))).frame(width: 7, height: 7)
                        Text("\(model.machineName(f.machineId)):\(f.remotePort) → localhost:\(f.localPort)")
                            .font(.yahui(.macBody)).lineLimit(1).truncationMode(.middle)
                    }
                    HStack(spacing: 6) {
                        Text(f.state.text)
                        if f.openConnections > 0 { Text(L10n.t("forward.connections", Int(f.openConnections))) }
                        Text(f.bytesText)
                        if model.forwards.viaRelay(f) { Text(L10n.t("forward.viaRelay", f.bytesText)) }
                    }
                    .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                    if let e = f.lastErrorCode, f.state == .active {
                        Text(ForwardStore.reasonText(e, machine: model.machineName(f.machineId), port: f.remotePort))
                            .font(.yahui(.macCaption)).foregroundStyle(theme.color(.attention))
                    }
                    HStack(spacing: 10) {
                        if case .failed = f.state {
                            Button(L10n.t("forward.retry")) { Task { await model.forwards.retry(f) } }
                        } else {
                            Button(L10n.t("forward.open")) { open(f.localUrl) }
                        }
                        Button(L10n.t("forward.copyURL")) { Platform.copy(f.localUrl) }
                        Button(L10n.t("forward.stop")) { model.forwards.stop(f.id) }
                    }
                    .linkButtonStyle().controlSize(.small)
                }
                .debugFrame("forward-row:\(f.id)")
            }
            Divider()
            HStack {
                Text(L10n.t("forward.endsWithApp")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                Spacer(minLength: 12)
                Button(L10n.t("forward.stopAll")) { model.forwards.stopAll() }.controlSize(.small)
            }
        }
        .padding(14)
        .frame(minWidth: 300)
    }

    private func dot(_ s: ForwardState) -> ColorToken {
        switch s {
        case .active: return .success
        case .reconnecting, .starting: return .attention
        case .failed: return .danger
        case .stopped: return .nativeTertiary
        }
    }

    private func open(_ s: String) {
        guard let u = URL(string: s) else { return }
        #if os(macOS)
        if !ChatTestHooks.open(u) { NSWorkspace.shared.open(u) }
        #else
        model.forwards.webSheet = ForwardStore.WebSheet(url: s, forwardId: nil)
        #endif
    }
}
