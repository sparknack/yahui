import Foundation

/// What a pane menu entry does when chosen.
public enum PaneMenuAction: Equatable, Sendable {
    /// A registry command on the pane (`AppModel.perform`).
    case command(ShortcutCommand)
    case startAgent
    case clearName
    case swap(with: String)
    case move(AppModel.PaneDestination)
    case copy(String)
    case hide
}

/// One entry of the pane menu as data. Each platform draws the same entries:
/// SwiftUI on the Mac (menu bar, header) and in the touch ••• menu, a `UIMenu`
/// for a plate header's long press. Hidden entries are left out; a disabled
/// one carries its reason (the Mac's help tag, the touch menus' subtitle).
public struct PaneMenuEntry: Equatable, Sendable, Identifiable {
    public enum Kind: Equatable, Sendable {
        case action(PaneMenuAction)
        /// A submenu's sections. A disabled submenu has none: it does not open, and by touch it is drawn as a
        /// plain disabled item with its reason.
        case submenu([[PaneMenuEntry]])
    }

    public let id: String
    public let title: String
    public let symbol: String?
    /// Enabled, or disabled with the reason (never hidden).
    public let availability: Availability
    public let destructive: Bool
    public let kind: Kind

    public init(id: String, title: String, symbol: String?, availability: Availability, destructive: Bool = false, kind: Kind) {
        self.id = id; self.title = title; self.symbol = symbol; self.availability = availability
        self.destructive = destructive; self.kind = kind
    }

    /// The registry command it runs, for its shortcut.
    public var command: ShortcutCommand? {
        if case .action(.command(let c)) = kind { return c }
        return nil
    }

    /// The sections of a submenu drawn as one: an enabled submenu. Every other entry, a disabled submenu
    /// included, is drawn as an item (disabled with its reason where it is), on every platform.
    public var opens: [[PaneMenuEntry]]? {
        guard case .submenu(let sections) = kind, availability.isEnabled else { return nil }
        return sections
    }
}

/// The pane menu (a plate header's long press and its •••, the Mac header's
/// menus, the menu bar's Pane menu), from what the model offers for the pane
/// now: Split Right, Split Down, Start Agent… · Rename…, Clear Name, Swap With ▸,
/// Move to Tab ▸, Move to Workspace ▸ (only where another workspace can take the pane), Maximize (or Restore) · Show Chat (or Show Terminal), Hide Composer
/// (or Show Composer), Mute Pane (or Unmute Pane), the remedy command, Copy Herdr Address,
/// Copy Working Directory, Hide Pane · Close Pane. A toggle
/// names what it does now.
public enum PaneMenuContent {
    /// A pane or tab named in a submenu, with whether it can be chosen.
    public struct Named: Equatable, Sendable {
        public var id: String
        public var name: String
        public var availability: Availability

        public init(id: String, name: String, availability: Availability = .enabled) {
            self.id = id; self.name = name; self.availability = availability
        }
    }

    /// What the menu is made from.
    public struct Input: Equatable, Sendable {
        /// The registry commands of the pane (`AppModel.entry`); one not here is hidden.
        public var commands: [ShortcutCommand: Availability]
        public var startAgent: Availability
        /// The pane has a name of its own (Clear Name).
        public var named: Bool
        public var swap: Availability
        /// The tab's other panes, for Swap With.
        public var otherPanes: [Named]
        public var move: Availability
        /// The workspace's other tabs, for Move to Tab.
        public var otherTabs: [Named]
        /// The other workspaces that can take the pane (`AppModel.paneMoveWorkspaces`), for Move to Workspace.
        public var workspaces: [Named]
        public var maximized: Bool
        /// The pane shows its chat (Show Terminal) rather than its terminal (Show Chat).
        public var showsChat: Bool
        /// The user hid the pane's composer (Show Composer) rather than shows it (Hide Composer).
        public var composerHidden: Bool
        /// The pane's terminal is muted by its own flag (Unmute Pane); a muted tab alone leaves it Mute Pane.
        public var muted: Bool
        /// The command that gives an agent pane its chat, for the user to run.
        public var remedyCommand: String?
        public var herdrAddress: String?
        public var hide: Availability

        public init(commands: [ShortcutCommand: Availability], startAgent: Availability = .hidden, named: Bool = false,
                    swap: Availability = .hidden, otherPanes: [Named] = [], move: Availability = .hidden, otherTabs: [Named] = [],
                    workspaces: [Named] = [], maximized: Bool = false, showsChat: Bool = false, composerHidden: Bool = false, muted: Bool = false,
                    remedyCommand: String? = nil, herdrAddress: String? = nil, hide: Availability = .hidden) {
            self.commands = commands; self.startAgent = startAgent; self.named = named; self.swap = swap
            self.otherPanes = otherPanes; self.move = move; self.otherTabs = otherTabs; self.workspaces = workspaces; self.maximized = maximized
            self.showsChat = showsChat; self.composerHidden = composerHidden; self.muted = muted; self.remedyCommand = remedyCommand
            self.herdrAddress = herdrAddress; self.hide = hide
        }
    }

    /// The registry commands the pane menu offers.
    public static let commands: [ShortcutCommand] = [.splitRight, .splitDown, .renamePane, .toggleMaximize, .toggleChatTerminal,
                                                     .toggleComposer, .toggleMutePane, .copyWorkingDirectory, .closePane]

    /// The menu's sections, in order; empty sections and hidden entries left out.
    public static func sections(_ i: Input) -> [[PaneMenuEntry]] {
        func command(_ c: ShortcutCommand, title: String? = nil, symbol: String? = nil, destructive: Bool = false) -> PaneMenuEntry? {
            entry(c.rawValue, title ?? c.title, symbol ?? c.symbol, i.commands[c] ?? .hidden, destructive: destructive, .action(.command(c)))
        }
        let toggleChat = i.commands[.toggleChatTerminal] ?? .hidden
        let swap = entry("swapWith", L10n.t("menu.swapWith"), MenuSymbol.swapWith, i.swap, .submenu(i.swap.isEnabled ? [
            i.otherPanes.compactMap { p in entry("swap:\(p.id)", p.name, MenuSymbol.pane, p.availability, .action(.swap(with: p.id))) }
        ] : []))
        let move = entry("moveToTab", L10n.t("menu.moveToTab"), MenuSymbol.moveToTab, i.move, .submenu(i.move.isEnabled ? [
            i.otherTabs.compactMap { t in entry("move:\(t.id)", t.name, MenuSymbol.tab, t.availability, .action(.move(.tab(t.id)))) },
            [
                entry("moveToNewTab", L10n.t("menu.moveToNewTab"), ShortcutCommand.newTab.symbol, .enabled, .action(.move(.newTab))),
                entry("moveToNewWorkspace", L10n.t("menu.moveToNewWorkspace"), ShortcutCommand.newWorkspace.symbol, .enabled,
                      .action(.move(.newWorkspace)))
            ].compactMap { $0 }
        ] : []))
        // Each workspace takes the pane into a new tab of its own; the window stays where it is.
        let toWorkspace = i.workspaces.isEmpty ? nil : entry(
            "moveToWorkspace", L10n.t("menu.moveToWorkspace"), MenuSymbol.moveToWorkspace, i.move, .submenu(i.move.isEnabled ? [
                i.workspaces.compactMap { w in
                    entry("moveToWorkspace:\(w.id)", w.name, MenuSymbol.workspace, w.availability, .action(.move(.newTabIn(w.id))))
                }
            ] : []))
        let out: [[PaneMenuEntry?]] = [
            [
                command(.splitRight),
                command(.splitDown),
                // An idle shell pane: start an agent in it (the agent choice without Shell).
                entry("startAgent", L10n.t("menu.startAgent"), MenuSymbol.startAgent, i.startAgent, .action(.startAgent))
            ],
            [
                command(.renamePane, title: L10n.t("menu.rename")),
                i.named ? entry("clearName", L10n.t("menu.clearName"), MenuSymbol.clearName, i.commands[.renamePane] ?? .hidden,
                                .action(.clearName)) : nil,
                swap,
                move,
                toWorkspace,
                command(.toggleMaximize, title: L10n.t(i.maximized ? "menu.restore" : "menu.maximize"),
                        symbol: i.maximized ? MenuSymbol.restore : nil)
            ],
            [
                command(.toggleChatTerminal, title: L10n.t(i.showsChat ? "menu.showTerminal" : "menu.showChat"),
                        symbol: i.showsChat ? MenuSymbol.showTerminal : MenuSymbol.showChat),
                command(.toggleComposer, title: L10n.t(i.composerHidden ? "menu.showComposer" : "menu.hideComposer"),
                        symbol: i.composerHidden ? nil : MenuSymbol.hideComposer),
                command(.toggleMutePane, title: i.muted ? L10n.t("menu.unmutePane") : nil, symbol: i.muted ? MenuSymbol.unmute : nil),
                // An agent pane without chat: the remedy's command, to copy (the user runs it).
                i.remedyCommand.flatMap { cmd in
                    toggleChat.isHidden ? nil : entry("copyRemedyCommand", L10n.t("menu.copyRemedyCommand", cmd), MenuSymbol.copyRemedyCommand,
                                                      .enabled, .action(.copy(cmd)))
                },
                copyHerdrAddress(i.herdrAddress),
                command(.copyWorkingDirectory),
                entry("hidePane", L10n.t("menu.hidePane"), MenuSymbol.hidePane, i.hide, .action(.hide))
            ],
            [
                command(.closePane, destructive: true)
            ]
        ]
        return out.map { $0.compactMap { $0 } }.filter { !$0.isEmpty }
    }

    /// Copy Herdr Address, copying `address` (`AppModel.herdrAddress`); nil where the pane has none. The iPhone's
    /// pane menu takes this entry too.
    public static func copyHerdrAddress(_ address: String?) -> PaneMenuEntry? {
        address.flatMap { a in
            entry("copyHerdrAddress", L10n.t("menu.copyHerdrAddress"), MenuSymbol.copyHerdrAddress, .enabled, .action(.copy(a)))
        }
    }

    /// An entry, or nil when hidden.
    private static func entry(_ id: String, _ title: String, _ symbol: String?, _ availability: Availability, destructive: Bool = false,
                              _ kind: PaneMenuEntry.Kind) -> PaneMenuEntry? {
        guard !availability.isHidden else { return nil }
        let kind: PaneMenuEntry.Kind = if case .submenu(let s) = kind { .submenu(s.filter { !$0.isEmpty }) } else { kind }
        return PaneMenuEntry(id: id, title: title, symbol: symbol, availability: availability, destructive: destructive, kind: kind)
    }
}
