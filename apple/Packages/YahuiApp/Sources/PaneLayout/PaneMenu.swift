#if os(iOS)
import UIKit
#endif
import AppState
import SwiftUI

extension AppModel {
    /// The pane menu of `paneId` (shown in `tab`) as it is now (`PaneMenuContent`).
    public func paneMenu(_ machineId: String, tab: TabInfo, paneId: String, maximized: Bool) -> [[PaneMenuEntry]] {
        let target = MenuTarget(machineId: machineId, workspaceId: tab.workspaceId, tabId: tab.id, paneId: paneId)
        let c = catalog.catalog(machineId)
        let commands = Dictionary(uniqueKeysWithValues: PaneMenuContent.commands.map { ($0, entry($0, on: target).availability) })
        return PaneMenuContent.sections(PaneMenuContent.Input(
            commands: commands,
            startAgent: canStartAgent(machineId, paneId),
            named: !(c?.pane(paneId)?.title ?? "").isEmpty,
            swap: canSwapPane(machineId, paneId),
            otherPanes: tab.paneIds.filter { $0 != paneId }.map { .init(id: $0, name: paneName($0, machineId: machineId)) },
            move: canMovePane(machineId, paneId),
            otherTabs: (c?.tabs(of: tab.workspaceId) ?? []).filter { $0.id != tab.id }.map { t in
                .init(id: t.id, name: tabName(t), availability: canMovePane(machineId, paneId, toTab: t.id))
            },
            maximized: maximized,
            showsChat: paneMode(machineId, paneId) == .chat,
            // Observed (`ChatComposerLink`): a menu drawn while open follows a toggle made elsewhere.
            composerHidden: ChatViewRegistry.shared.existing(machineId: machineId, paneId: paneId, model: self)?.composerLink.hidden ?? false,
            muted: isPaneMuted(machineId, paneId),
            remedyCommand: chatRemedyCommand(machineId, paneId),
            herdrAddress: herdrAddress(machineId, paneId),
            hide: canHidePane(machineId, paneId)))
    }

    /// Does what a pane menu entry of `paneId` says. A registry command is read again as it runs
    /// (`perform`), so a menu made earlier never runs a stale one.
    public func run(_ action: PaneMenuAction, machineId: String, tab: TabInfo, paneId: String) {
        switch action {
        case .command(let c):
            perform(c, on: MenuTarget(machineId: machineId, workspaceId: tab.workspaceId, tabId: tab.id, paneId: paneId))
        case .startAgent:
            openStartAgent(machineId, paneId)
        case .clearName:
            beginRename(.pane, machineId: machineId, id: paneId, draft: "")
            Task { await commitRename() }
        case .swap(let other):
            Task { await swapPane(machineId, paneId, with: other) }
        case .move(let destination):
            Task { await movePane(machineId, paneId, to: destination) }
        case .copy(let text):
            Platform.copy(text)
        case .hide:
            Task { await hidePane(machineId, paneId) }
        }
    }
}

/// The pane menu in SwiftUI: the menu bar's Pane menu and the plate header's
/// menus on the Mac, and the touch header's •••. A pointer's secondary click
/// on a touch header draws the same entries as a `UIMenu` (`PaneMenuUIKit`).
public struct PaneMenu: View {
    let model: AppModel
    let machineId: String
    let tab: TabInfo
    let paneId: String
    let maximized: Bool

    public init(model: AppModel, machineId: String, tab: TabInfo, paneId: String, maximized: Bool) {
        self.model = model; self.machineId = machineId; self.tab = tab; self.paneId = paneId; self.maximized = maximized
    }

    public var body: some View {
        let (model, machineId, tab, paneId) = (model, machineId, tab, paneId)
        PaneMenuEntries(sections: model.paneMenu(machineId, tab: tab, paneId: paneId, maximized: maximized), shortcuts: model.shortcuts) {
            model.run($0, machineId: machineId, tab: tab, paneId: paneId)
        }
    }
}

/// Pane menu sections as SwiftUI menu items, with dividers between them. A
/// disabled submenu is a disabled `Menu` with its reason as the help tag on
/// the Mac; by touch, where an empty submenu is not shown at all, a plain
/// disabled item that says why.
private struct PaneMenuEntries: View {
    let sections: [[PaneMenuEntry]]
    let shortcuts: ShortcutStore
    let run: (PaneMenuAction) -> Void

    var body: some View {
        ForEach(Array(sections.enumerated()), id: \.offset) { n, section in
            if n > 0 { Divider() }
            ForEach(section) { item($0) }
        }
    }

    @ViewBuilder private func item(_ e: PaneMenuEntry) -> some View {
        switch e.kind {
        case .action(let action):
            ActionItem(e.title, e.availability, symbol: e.symbol, shortcut: e.command.flatMap { shortcuts.chord($0) },
                       role: e.destructive ? .destructive : nil) { run(action) }
        case .submenu(let children):
            if !Platform.isMac, !e.availability.isEnabled {
                Button {} label: { MenuItemLabel(e.title, symbol: e.symbol, reason: e.availability.reason) }
                    .disabled(true)
            } else {
                Menu {
                    AnyView(PaneMenuEntries(sections: children, shortcuts: shortcuts, run: run))
                } label: {
                    MenuItemLabel(e.title, symbol: e.symbol, reason: e.availability.reason)
                }
                .disabled(!e.availability.isEnabled)
                .help(e.availability.reason ?? "")
            }
        }
    }
}

#if os(iOS)
/// The pane menu as a `UIMenu` (a pointer's secondary click on a touch header): each
/// section inline, each entry with its symbol, a disabled one with its reason
/// as the subtitle, a disabled submenu as a plain disabled item.
@MainActor enum PaneMenuUIKit {
    static func menu(_ sections: [[PaneMenuEntry]], run: @escaping @MainActor @Sendable (PaneMenuAction) -> Void) -> UIMenu {
        UIMenu(children: inline(sections, run))
    }

    private static func inline(_ sections: [[PaneMenuEntry]], _ run: @escaping @MainActor @Sendable (PaneMenuAction) -> Void) -> [UIMenuElement] {
        sections.map { s in UIMenu(options: .displayInline, children: s.map { element($0, run) }) }
    }

    private static func element(_ e: PaneMenuEntry, _ run: @escaping @MainActor @Sendable (PaneMenuAction) -> Void) -> UIMenuElement {
        let image = e.symbol.flatMap { UIImage(systemName: $0) }
        if case .submenu(let children) = e.kind, e.availability.isEnabled {
            return UIMenu(title: e.title, image: image, children: inline(children, run))
        }
        var attributes: UIMenuElement.Attributes = []
        if !e.availability.isEnabled { attributes.insert(.disabled) }
        if e.destructive { attributes.insert(.destructive) }
        let action: PaneMenuAction? = if case .action(let a) = e.kind { a } else { nil }
        return UIAction(title: e.title, subtitle: e.availability.reason, image: image, attributes: attributes) { _ in
            guard let action else { return }
            MainActor.assumeIsolated { run(action) }
        }
    }
}
#endif
