#if os(iOS)
import AppState
import DesignSystem
import PaneLayout
import PhoneState
import SharedUI
import ShellUI
import SwiftUI

/// A Home row's long-press menu and left swipe, on iPhone and in the iPad's sidebar alike
/// (design: Context menus; Touch › Sidebar). The menus are the Mac sidebar's, through the same
/// commands (`AppModel.entry`): an item the source cannot do now is disabled, one it lacks absent.
/// On iPhone a workspace's Move Up and Move Down are one item, Reorder: the Machines and Projects
/// lists' edit state (`HomeReorder`); the other lists have none. The long-press menu's first section is the agents of
/// the row's coins, as their own menu lists them (`HomeAgentMenuItems`).
struct HomeRowActions: ViewModifier {
    let env: PhoneEnvironment
    let row: HomeRow
    /// The row as it shows (`HomeRow.shown`): its coins' agents lead the menu (an open parent has none).
    let shown: HomeRow
    /// The group whose list the row is in (the Groups tab): the menu offers Remove from it.
    let listGroup: SidebarGroupRow?
    @State private var showsMore = false
    @Environment(\.theme) private var theme
    @Environment(\.homeSidebarPick) private var sidebarPick
    @Environment(\.homeOffersReorder) private var offersReorder

    func body(content: Content) -> some View {
        let model = env.model
        let menu = Self.menu(row, model: model)
        if case .empty = menu, shown.coins.isEmpty {
            content
        } else {
            content
                .contextMenu {
                    Section { HomeAgentMenuItems(env: env, row: shown) }
                    items(menu)
                }
                .swipeActions(edge: .trailing, allowsFullSwipe: false) { swipes(menu) }
                .confirmationDialog(row.title, isPresented: $showsMore, titleVisibility: .visible) { more(menu) }
        }
    }

    /// The row's menu, from the sidebar row it stands for and (Needs you) its agent's pane.
    static func menu(_ row: HomeRow, model: AppModel) -> HomeRowMenu {
        let id = HomeActions.sidebarRowId(row)
        let sidebar = model.sidebar.tree.row(id)
        var pane: String?
        if HomeModel.needsAgent(row.id) != nil, let s = sidebar, let m = s.machineId, let t = s.terminalId {
            pane = model.catalog.catalog(m)?.terminal(t)?.paneIds.first
        }
        return HomeActions.menu(for: row, sidebar: sidebar, agentPane: pane)
    }

    @ViewBuilder private func items(_ menu: HomeRowMenu) -> some View {
        let model = env.model
        switch menu {
        case .workspace(let ref):
            WorkspaceMenu(model: model, ref: ref, listGroup: listGroup, reorder: sidebarPick != nil ? nil : ActionItem(
                PL10n.t("home.reorder"), offersReorder ? HomeReorder.availability(ref, model: model) : .hidden,
                symbol: "arrow.up.arrow.down"
            ) { [nav = env.nav] in withAnimation { nav.beginReorder() } })
        case let .agent(_, m, p):
            ActionItem(PL10n.t("pane.menu.renamePane"), model.canRenamePane(m, p), symbol: ShortcutCommand.renamePane.symbol) {
                // In the iPad's sidebar the window shows the pane first, so its header takes the new name.
                if let sidebarPick, let agent = HomeModel.needsAgent(row.id) { env.openAgent(agent, pick: sidebarPick) }
                model.beginRename(.pane, machineId: m, id: p)
            }
            ForEach(HomeActions.agentCommands, id: \.self) { c in
                if c == .closePane { Divider() }
                CommandItem(c, model, on: MenuTarget(machineId: m, paneId: p), role: c == .closePane ? .destructive : nil)
            }
        case .newWorkspace(let machineId):
            CommandItem(.newWorkspace, model, on: MenuTarget(machineId: machineId))
        case let .terminal(m, t):
            UnplacedTerminalMenu(model: model, machineId: m, terminalId: t)
        case .empty:
            EmptyView()
        }
    }

    @ViewBuilder private func swipes(_ menu: HomeRowMenu) -> some View {
        if case .workspace(let ref) = menu {
            let model = env.model
            let t = MenuTarget(ref)
            ForEach(HomeActions.swipes(menu, close: model.entry(.closeWorkspace, on: t).availability,
                                       remove: model.entry(.removeWorktree, on: t).availability, sidebar: sidebarPick != nil),
                    id: \.self) { s in
                switch s {
                case .close:
                    // Not the destructive role: the row stays until the confirmation is answered.
                    Button { model.perform(.closeWorkspace, on: t) } label: {
                        Label(model.closesAsGroup(ref) ? L10n.t("menu.closeGroup") : ShortcutCommand.closeWorkspace.title,
                              systemImage: "xmark")
                    }
                    .tint(theme.color(.danger))
                    .accessibilityIdentifier("home.swipe.close")
                case .remove:
                    // Not the destructive role either: the row stays until the question is answered.
                    Button { model.perform(.removeWorktree, on: t) } label: {
                        Label(ShortcutCommand.removeWorktree.title, systemImage: ShortcutCommand.removeWorktree.symbol)
                    }
                    .tint(theme.color(.danger))
                    .accessibilityIdentifier("home.swipe.remove")
                case .more:
                    Button { showsMore = true } label: { Label(PL10n.t("home.more"), systemImage: "ellipsis") }
                        .tint(.gray)
                        .accessibilityIdentifier("home.swipe.more")
                }
            }
        }
    }

    /// More: the workspace menu's commands that run now, as an action sheet.
    @ViewBuilder private func more(_ menu: HomeRowMenu) -> some View {
        if case .workspace(let ref) = menu {
            let model = env.model
            let t = MenuTarget(ref)
            let group = model.inGroup(ref)
            ForEach(HomeActions.more { model.entry($0, on: t).availability }, id: \.self) { c in
                Button(Self.title(c, group: group), role: c == .removeWorktree ? .destructive : nil) {
                    model.perform(c, on: t)
                }
            }
        }
    }

    /// The workspace menu's titles (`WorkspaceMenu`).
    static func title(_ c: ShortcutCommand, group: Bool) -> String {
        switch c {
        case .renameWorkspace: L10n.t("menu.rename")
        case .moveWorkspaceUp where group: L10n.t("menu.moveGroupUp")
        case .moveWorkspaceDown where group: L10n.t("menu.moveGroupDown")
        default: c.title
        }
    }
}

/// An unplaced terminal's long-press menu (`HomeActions.terminalItems`), through the Mac's placement commands:
/// it goes into a new tab of its workspace, or beside or below the shown tab's focused pane (the pane
/// switcher's splits), or is ended. The peek's own controls are its row's tap.
struct UnplacedTerminalMenu: View {
    let model: AppModel
    let machineId: String
    let terminalId: String

    var body: some View {
        let (m, t) = (machineId, terminalId)
        ForEach(HomeActions.terminalItems, id: \.self) { item in
            switch item {
            case .openInNewTab:
                ActionItem(L10n.t("menu.terminal.openInNewTab"), model.canOpenInNewTab(terminalId: t, machineId: m),
                           symbol: "plus.rectangle.on.rectangle") {
                    Task { await model.openInNewTab(terminalId: t, machineId: m) }
                }
            case .openBeside:
                ActionItem(L10n.t("menu.terminal.openBeside"), model.canPlace(terminalId: t, machineId: m), symbol: "rectangle.split.2x1") {
                    Task { await model.place(terminalId: t, machineId: m, direction: .right) }
                }
            case .openBelow:
                ActionItem(L10n.t("menu.terminal.openBelow"), model.canPlace(terminalId: t, machineId: m), symbol: "rectangle.split.1x2") {
                    Task { await model.place(terminalId: t, machineId: m, direction: .down) }
                }
            case .end:
                Divider()
                ActionItem(L10n.t("menu.endTerminal"), model.canEndTerminal(m, t), symbol: "xmark", role: .destructive) {
                    Task { await model.requestEndTerminal(m, t) }
                }
            }
        }
    }
}

/// New Workspace… at the top of a Home list that offers it (`shown`), while some machine takes
/// `workspace.create`.
struct NewWorkspaceButton: ToolbarContent {
    let model: AppModel
    let shown: Bool

    var body: some ToolbarContent {
        ToolbarItem(placement: .topBarTrailing) {
            if shown, !model.canNewWorkspace.isHidden {
                Button { model.openNewWorkspace() } label: {
                    Label(ShortcutCommand.newWorkspace.title, systemImage: "plus")
                }
                .accessibilityIdentifier("home.newWorkspace")
            }
        }
    }
}

/// A section's header in the Mac sidebar's machine header style: the machine's name small and semibold, what it says
/// after it on the same line (`HomeSection.words`: its runtime and instance as every list writes them, then its state,
/// offline or upgrade needed) in the tertiary colour, then a hairline to the trailing edge; 12 points above, 4 under.
/// The words give way first, then the name, cut at its end; with a large text size the header grows. New Workspace…
/// on its machine on a long-press.
///
/// A machine's header (`fold`, as the Mac's): a tap anywhere on the line closes or opens its rows, with the list's
/// own motion (Reduce Motion: at once), in the Mac sidebar's fold store (`SidebarStore.setCollapsed`). A small chevron
/// stands at its end after the hairline, pointing right while closed and down while open; closed, the coins of its
/// agents and the attention dot stand before it (`HomeRow.shown`). The line is at least `AgentGroupHeader`'s height
/// and as high open as closed (`foldLine`: a coin with its arc fits in it). VoiceOver: a header button with its state.
/// Its coins are a target of their own (`HomeCoinsTarget`), and its long-press menu begins with their agents.
struct MachineHeader: View {
    let env: PhoneEnvironment
    let title: String
    var words: String? = nil
    let machineId: String?
    /// The header's fold (`HomeRow.Kind.header`: its id in the fold store, `open`, its coins and attention as shown);
    /// nil: a header that does not fold (Projects, a group's name).
    var fold: HomeRow? = nil
    @Environment(\.displayScale) private var displayScale
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// A folding header's line inside its padding: a coin with its arc (`HomeAgentCoins`) fits in it.
    static let foldLine: CGFloat = 32

    private var model: AppModel { env.model }

    var body: some View {
        let newWorkspace = machineId.map { !model.entry(.newWorkspace, on: MenuTarget(machineId: $0)).availability.isHidden } ?? false
        if newWorkspace || fold?.coins.isEmpty == false {
            header.contextMenu {
                if let fold { Section { HomeAgentMenuItems(env: env, row: fold) } }
                if newWorkspace, let machineId { CommandItem(.newWorkspace, model, on: MenuTarget(machineId: machineId)) }
            }
        } else {
            header
        }
    }

    @ViewBuilder private var header: some View {
        if let fold {
            Button {
                withAnimation(reduceMotion ? nil : .snappy) { model.sidebar.setCollapsed(fold.id, fold.open) }
            } label: {
                line(fold)
                    .frame(minHeight: Self.foldLine)
                    .padding(.top, 6)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(.isHeader)
            .accessibilityValue(fold.open ? "expanded" : "collapsed")
            .modifier(HeaderLook(model: model, title: title, machineId: machineId))
            // Over the header's own element, so it keeps its identifier and the header keeps its own.
            .modifier(HomeCoinsTarget(env: env, row: fold))
        } else {
            line(nil)
                .padding(.top, 12)
                .padding(.bottom, 4)
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.isHeader)
                .modifier(HeaderLook(model: model, title: title, machineId: machineId))
        }
    }

    private func line(_ fold: HomeRow?) -> some View {
        HStack(spacing: 8) {
            // The system's grey itself, not one relative to a header's (which made it fainter).
            Text(title).font(.footnote.weight(.semibold)).foregroundStyle(Color(uiColor: .secondaryLabel)).lineLimit(1).layoutPriority(2)
            if let words {
                Text(words).font(.footnote).foregroundStyle(Color(uiColor: .tertiaryLabel)).lineLimit(1).layoutPriority(1)
            }
            Rectangle().fill(Color(uiColor: .separator)).frame(height: 1 / max(displayScale, 1))
                .frame(minWidth: 0, maxWidth: .infinity)
                .accessibilityHidden(true)
            if let fold {
                if !fold.coins.isEmpty { HomeCoinsSlot(coins: fold.coins) }
                if fold.showsAttentionDot {
                    Circle().fill(theme.color(.attention)).frame(width: 8, height: 8).accessibilityLabel(L10n.t("status.blocked"))
                        .accessibilityIdentifier("home.dot.\(title)")
                }
                Image(systemName: "chevron.right")
                    .font(.caption2.weight(.semibold))
                    .imageScale(.small)
                    .foregroundStyle(Color(uiColor: .tertiaryLabel))
                    .rotationEffect(.degrees(fold.open ? 90 : 0))
                    .accessibilityHidden(true)
            }
        }
    }
}

/// What every machine header has around its line: no capitals, the unavailable look while a pane of another machine
/// is carried, its identifier.
private struct HeaderLook: ViewModifier {
    let model: AppModel
    let title: String
    let machineId: String?

    func body(content: Content) -> some View {
        content
            .textCase(nil)
            // While a pane is carried, a machine other than its own takes the unavailable look.
            .opacity(machineId.map { model.carriedPaneDims(machine: $0) } == true ? 0.5 : 1)
            .accessibilityIdentifier("home.section.\(title)")
    }
}

/// An agent group's header in Needs you, smaller than the machine headers: a small disclosure triangle leading its
/// name, turned down while the group is open, then how many agents it holds. A tap anywhere on it folds or unfolds the
/// group. 30 points high, the words at its foot over the group's first row: the list's rows are cells of their own,
/// so a target reaching past the header's edges would lie on its neighbours' cells, which take those touches.
struct AgentGroupHeader: View {
    let kind: SidebarAgentGroupKind
    let title: String
    let count: Int
    let open: Bool
    let toggle: () -> Void

    /// The header's height, for a tight gap between groups, and its target, the whole row.
    static let height: CGFloat = 30

    var body: some View {
        Button(action: toggle) {
            HStack(spacing: 6) {
                Image(systemName: "arrowtriangle.right.fill")
                    .font(.caption2)
                    .imageScale(.small)
                    .foregroundStyle(Color(uiColor: .tertiaryLabel))
                    .rotationEffect(.degrees(open ? 90 : 0))
                    .accessibilityHidden(true)
                Text(title).font(.caption.weight(.semibold)).foregroundStyle(Color(uiColor: .secondaryLabel)).lineLimit(1)
                Text(verbatim: "\(count)").font(.caption).monospacedDigit().foregroundStyle(Color(uiColor: .tertiaryLabel)).lineLimit(1).fixedSize()
                Spacer(minLength: 0)
            }
            .padding(.bottom, 4)
            .frame(minHeight: Self.height, alignment: .bottom)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .textCase(nil)
        .accessibilityAddTraits(.isHeader)
        .accessibilityValue(open ? "expanded" : "collapsed")
        .accessibilityIdentifier("needs.group.\(kind.rawValue)")
    }
}

/// The dialogs Home's row actions open. A workspace's new name is asked in an alert on both
/// devices. `phone`: iPhone Home, which presents the management dialogs itself (the touch ones the
/// iPad's window presents, `touchDialogs`); the agent choice and the close confirmations only while
/// no pane screen shows (the pane screen asks its own). In the iPad's sidebar the window presents
/// them.
struct HomeDialogs: ViewModifier {
    let env: PhoneEnvironment
    let phone: Bool
    @State private var renaming = false

    func body(content: Content) -> some View {
        let model = env.model
        let rename = model.dialogs.rename
        let base = content
            .alert(rename?.object == .pane ? L10n.t("command.renamePane") : L10n.t("command.renameWorkspace"), isPresented: $renaming) {
                TextField(rename?.object == .pane ? L10n.t("rename.placeholder.pane") : L10n.t("rename.placeholder.workspace"),
                          text: Binding(get: { model.dialogs.rename?.draft ?? "" }, set: { model.editRename($0) }))
                    .accessibilityIdentifier("home.rename.field")
                Button(PL10n.t("rename.save")) { Task { await model.commitRename() } }
                Button(PL10n.t("pane.close.cancel"), role: .cancel) { model.cancelRename() }
            } message: {
                if let e = model.dialogs.rename?.takenError { Text(e) }
            }
            // Shown while the name is asked (again with the reason when the name is taken).
            .onChange(of: renameAsk, initial: true) { _, ask in renaming = ask != nil }
        if phone {
            base.touchDialogs(model, paneDialogs: env.nav.workspace == nil)
        } else {
            base
        }
    }

    /// A workspace waiting for its new name; on iPhone Home also a pane (a Needs-you row's).
    private var renameAsk: String? {
        guard let r = env.model.dialogs.rename, !r.submitting else { return nil }
        let asks = r.object == .workspace || (phone && r.object == .pane && env.nav.workspace == nil)
        return asks ? "\(r.object)/\(r.id)/\(r.takenError ?? "")" : nil
    }
}

#endif
