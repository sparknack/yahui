import Foundation

/// When the shortcut hints show (pure; tested; the caller runs the timer it asks for). They show once one or more
/// modifiers are held, at least one of ⌘, ⌃ and ⌥ (⇧ alone never), for `delay` after the first of those three went
/// down with no other key and no mouse button pressed meanwhile; a key or a button before that keeps them away until
/// every modifier is released. Once shown they stay until every modifier is released or the window is no longer the
/// user's (`inactive`): keys, shortcuts, a pending workspace switch and changes of the held set leave them.
public struct ShortcutHintActivation: Equatable, Sendable {
    public static let delay: Duration = .milliseconds(500)
    /// The modifiers that start the wait.
    static let triggers: KeyChord.Modifiers = [.command, .control, .option]

    public enum Event: Equatable, Sendable {
        /// The modifiers held are now these.
        case modifiers(KeyChord.Modifiers)
        case keyDown
        case mouseDown
        /// The timer `start` asked for ran out.
        case elapsed(timer: Int)
        /// The app or the window is no longer active (also: a shortcut field records).
        case inactive
    }

    public enum Effect: Equatable, Sendable {
        case none
        /// Start a timer of `delay`, then send `elapsed(timer:)`.
        case start(timer: Int)
    }

    public private(set) var held: KeyChord.Modifiers = []
    public private(set) var shown = false
    /// A key or a button went down before they showed (or the window went inactive): none until all are released.
    public private(set) var spoiled = false
    private var timer = 0

    public init() {}

    /// The modifiers the hints are drawn for; nil while they are not shown.
    public var shownFor: KeyChord.Modifiers? { shown ? held : nil }

    @discardableResult
    public mutating func send(_ event: Event) -> Effect {
        switch event {
        case .modifiers(let m):
            let before = !held.isDisjoint(with: Self.triggers)
            held = m
            if m.isEmpty {
                shown = false
                spoiled = false
                timer += 1
                return .none
            }
            guard !before, !m.isDisjoint(with: Self.triggers), !shown, !spoiled else { return .none }
            timer += 1
            return .start(timer: timer)
        case .keyDown, .mouseDown:
            guard !shown, !held.isEmpty else { return .none }
            spoiled = true
            timer += 1
            return .none
        case .elapsed(let t):
            guard t == timer, !spoiled, !held.isDisjoint(with: Self.triggers) else { return .none }
            shown = true
            return .none
        case .inactive:
            // Left with modifiers held: none until they are all released (that release may be seen only on the way
            // back). Left with none held (Settings came to the front): the next hold shows them as always.
            shown = false
            spoiled = !held.isEmpty
            timer += 1
            return .none
        }
    }
}

/// One hint: a command's shortcut, the user's own chord, drawn with `KeyChord.display`.
public struct ShortcutHint: Hashable, Sendable {
    public let command: ShortcutCommand
    public let chord: KeyChord
    public var text: String { chord.display }

    public init(command: ShortcutCommand, chord: KeyChord) { self.command = command; self.chord = chord }
}

/// Which hints show where while modifiers are held (pure; tested; for every platform). A command has a hint when it
/// has a chord with modifiers, those contain every held modifier (adding keys reaches it), the command is enabled
/// and it has that target now. The tabs carry Tab 1 to 9 (none on the selected tab), the panes Focus Left, Right, Up,
/// Down on the pane each leads to from the focused one (none while a pane is shown alone), the workspaces' rows Next
/// and Previous Workspace on the workspaces after and before the pending target (else the current workspace), and
/// Workspace 1 to 9 on the first nine; a row with both keeps Next or Previous.
public struct ShortcutHints: Equatable, Sendable {
    public var tabs: [String: [ShortcutHint]] = [:]
    public var panes: [String: [ShortcutHint]] = [:]
    public var workspaces: [WorkspaceRef: ShortcutHint] = [:]

    public init() {}

    /// What the hints are computed from: the window as it is now.
    public struct Context: Sendable {
        /// The displayed workspace's tabs, in order, and the selected one.
        public var tabs: [String]
        public var selectedTab: String?
        /// The displayed tab's layout, its focused pane and its stacked splits (`PaneFit`).
        public var layout: LayoutTree?
        public var focusedPane: String?
        public var stacked: Set<[SplitStep]>
        /// A pane of the displayed tab is shown alone (maximized): the others are not drawn.
        public var shownAlone: Bool
        /// The workspaces in the sidebar's order, and the one the steps go from (the pending target, else the current).
        public var order: [WorkspaceRef]
        public var base: WorkspaceRef?

        public init(tabs: [String] = [], selectedTab: String? = nil, layout: LayoutTree? = nil, focusedPane: String? = nil,
                    stacked: Set<[SplitStep]> = [], shownAlone: Bool = false, order: [WorkspaceRef] = [], base: WorkspaceRef? = nil) {
            self.tabs = tabs; self.selectedTab = selectedTab; self.layout = layout; self.focusedPane = focusedPane
            self.stacked = stacked; self.shownAlone = shownAlone; self.order = order; self.base = base
        }
    }

    /// `command`'s hint while `held` is held, on the user's chords (`chord`); nil when it has none to show.
    public static func hint(_ command: ShortcutCommand, held: KeyChord.Modifiers, chord: (ShortcutCommand) -> KeyChord?) -> ShortcutHint? {
        guard let k = chord(command), !k.modifiers.isEmpty, k.modifiers.isSuperset(of: held) else { return nil }
        return ShortcutHint(command: command, chord: k)
    }

    public static func compute(held: KeyChord.Modifiers, chord: (ShortcutCommand) -> KeyChord?, enabled: (ShortcutCommand) -> Bool,
                               _ c: Context) -> ShortcutHints {
        var out = ShortcutHints()
        guard !held.isEmpty else { return out }
        func shown(_ command: ShortcutCommand) -> ShortcutHint? {
            guard let h = hint(command, held: held, chord: chord), enabled(command) else { return nil }
            return h
        }
        for n in 1...9 {
            guard let command = ShortcutCommand.tab(n), n <= c.tabs.count, c.tabs[n - 1] != c.selectedTab, let h = shown(command) else { continue }
            out.tabs[c.tabs[n - 1], default: []].append(h)
        }
        if let layout = c.layout, let from = c.focusedPane, !c.shownAlone {
            let directions: [(ShortcutCommand, PaneDirection)] = [(.focusLeft, .left), (.focusRight, .right), (.focusUp, .up), (.focusDown, .down)]
            for (command, d) in directions {
                guard let to = PaneNavigation.neighbour(of: from, in: layout, d, stacked: c.stacked), to != from, let h = shown(command) else { continue }
                out.panes[to, default: []].append(h)
            }
        }
        for n in 1...9 {
            guard let command = ShortcutCommand.workspace(n), n <= c.order.count, c.order[n - 1] != c.base, let h = shown(command) else { continue }
            out.workspaces[c.order[n - 1]] = h
        }
        if c.order.count > 1 {
            // Previous first: on a row both lead to (two workspaces), Next is kept.
            for (command, offset) in [(ShortcutCommand.previousWorkspace, -1), (.nextWorkspace, 1)] {
                guard let to = WorkspaceStepping.neighbour(offset, of: c.base, in: c.order), to != c.base, let h = shown(command) else { continue }
                out.workspaces[to] = h
            }
        }
        return out
    }
}

extension AppModel {
    /// The hints while `held` is held (`ShortcutHints`), on this window as it is now; `enabled`: whether a command is
    /// offered now (the menu bar's availability, which the platform's menus own).
    public func shortcutHints(held: KeyChord.Modifiers, enabled: (ShortcutCommand) -> Bool) -> ShortcutHints {
        let tab = displayedTab
        let context = ShortcutHints.Context(
            tabs: tabs.map(\.id), selectedTab: tab?.id, layout: tab?.layout, focusedPane: focusedPaneId,
            stacked: tab.flatMap { window.paneFit(in: $0.id)?.stacked } ?? [], shownAlone: tab.map { shownAlone(in: $0) != nil } ?? false,
            order: workspaceOrder, base: workspaceStepping.target ?? window.selectedWorkspace)
        return ShortcutHints.compute(held: held, chord: { self.shortcuts.chord($0) }, enabled: enabled, context)
    }
}
