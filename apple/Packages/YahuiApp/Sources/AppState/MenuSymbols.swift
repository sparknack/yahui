import Foundation

extension ShortcutCommand {
    /// The command's SF Symbol, shown beside its title in the iPad's and iPhone's menus (the Mac's
    /// menus show titles only). Every surface that draws the command takes it from here.
    public var symbol: String {
        switch self {
        case .newWorkspace: "folder.badge.plus"
        case .newTab: "plus.square.on.square"
        case .newWorktree: "arrow.triangle.branch"
        case .openWorktree: "arrow.up.forward.square"
        case .closeTab, .closePane: "xmark"
        case .closeWindow: "macwindow"
        case .renameWorkspace, .renameTab, .renamePane: "pencil"
        case .moveWorkspaceUp: "arrow.up"
        case .moveWorkspaceDown: "arrow.down"
        case .copyPath, .copyWorkingDirectory: "doc.on.doc"
        case .copyHerdrAddress: MenuSymbol.copyHerdrAddress
        case .revealInFinder: "folder"
        case .removeWorktree: "trash"
        case .closeWorkspace: "xmark.circle"
        case .moveTabLeft: "arrow.left"
        case .moveTabRight: "arrow.right"
        case .closeOtherTabs: "xmark.square.fill"
        case .splitRight: "rectangle.split.2x1"
        case .splitDown: "rectangle.split.1x2"
        case .toggleMaximize: "arrow.up.left.and.arrow.down.right"
        case .focusLeft: "chevron.left"
        case .focusRight: "chevron.right"
        case .focusUp: "chevron.up"
        case .focusDown: "chevron.down"
        case .swapLeft, .swapRight: "arrow.left.arrow.right"
        case .swapUp, .swapDown: "arrow.up.arrow.down"
        case .toggleChatTerminal: MenuSymbol.showChat
        case .toggleComposer: "keyboard"
        case .toggleMutePane, .toggleMuteTab: "bell.slash"
        case .toggleSidebar: "sidebar.left"
        case .toggleInspector: "sidebar.right"
        case .goBack: "chevron.backward"
        case .goForward: "chevron.forward"
        case .increasePaneTextSize: "textformat.size.larger"
        case .decreasePaneTextSize: "textformat.size.smaller"
        case .resetPaneTextSize: "textformat.size"
        case .nextTab: "arrow.right.square"
        case .previousTab: "arrow.left.square"
        case .nextWorkspace: "arrow.down.square"
        case .previousWorkspace: "arrow.up.square"
        case .tab1, .tab2, .tab3, .tab4, .tab5, .tab6, .tab7, .tab8, .tab9: "\(number ?? 1).square"
        case .workspace1, .workspace2, .workspace3, .workspace4, .workspace5, .workspace6, .workspace7, .workspace8, .workspace9:
            "\(number ?? 1).circle"
        case .networkDebug: "network"
        case .search: "magnifyingglass"
        case .settings: "gear"
        }
    }
}

/// SF Symbols of menu items that are not registry commands, or a command's other title
/// (Restore for Maximize, Show Terminal for Show Chat, Hide Composer for Show Composer,
/// Unmute for Mute).
public enum MenuSymbol {
    public static let restore = "arrow.down.right.and.arrow.up.left"
    public static let showTerminal = "terminal"
    public static let showChat = "bubble.left.and.text.bubble.right"
    public static let hideComposer = "keyboard.chevron.compact.down"
    /// Unmute Pane, Unmute Tab.
    public static let unmute = "bell"
    public static let startAgent = "sparkles"
    public static let clearName = "pencil.slash"
    public static let swapWith = "arrow.left.arrow.right"
    public static let moveToTab = "rectangle.portrait.and.arrow.right"
    public static let moveToWorkspace = "rectangle.stack"
    /// A workspace named in Move to Workspace ▸.
    public static let workspace = "macwindow"
    /// A pane named in Swap with ▸.
    public static let pane = "rectangle"
    /// A tab named in Move to Tab ▸.
    public static let tab = "square.on.square"
    public static let copyRemedyCommand = "doc.on.clipboard"
    public static let copyHerdrAddress = "link"
    public static let hidePane = "eye.slash"
    public static let addToGroup = "square.stack.3d.up"
    public static let removeFromGroup = "square.stack.3d.up.slash"
    public static let newGroup = "plus"

    /// Every symbol here, for the tests that check they exist.
    public static let all = [restore, showTerminal, showChat, hideComposer, unmute, startAgent, clearName, swapWith, moveToTab, moveToWorkspace, workspace, pane, tab,
                             copyRemedyCommand, copyHerdrAddress, hidePane, addToGroup, removeFromGroup, newGroup]
}
