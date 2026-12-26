import Foundation

// Editing Workspace Groups on the Mac and the iPad (docs/01-overview/01.08 › Mac sidebar): `+`,
// the group button's menu, the workspace menu's Add to Workspace Group and Remove from, the sheets,
// and Settings › Sidebar › Keep New Groups On. Every write goes through `SidebarStore` (a toast on
// failure); nothing changes on screen until the store's snapshot arrives. None of it is offered
// while `GroupEditing.offered` is off.

/// A Workspace Group name as the protocol takes it (`validate_name`): trimmed, 1 to 64 Unicode
/// scalars, no control characters.
public enum GroupName {
    public static let maxScalars = 64

    public enum Check: Equatable, Sendable {
        case empty
        /// Too long, or a line break or another control character.
        case invalid
        /// The trimmed name.
        case ok(String)
    }

    public static func check(_ draft: String) -> Check {
        let t = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        if t.isEmpty { return .empty }
        if t.unicodeScalars.count > maxScalars || t.unicodeScalars.contains(where: { $0.properties.generalCategory == .control }) {
            return .invalid
        }
        return .ok(t)
    }
}

/// One group in a workspace's Add to Workspace Group menu.
public struct GroupMembership: Equatable, Sendable, Identifiable {
    public var group: SidebarGroupRow
    /// The checkmark: the group holds the workspace (choosing it removes it).
    public var holds: Bool
    /// Disabled, with the reason, while the group is not editable.
    public var availability: Availability
    public var id: String { group.id }
}

/// A machine Settings › Sidebar › Keep New Groups On offers.
public struct GroupHomeChoice: Equatable, Sendable, Identifiable {
    public var id: String
    public var label: String
}

/// The rules of the group menus (pure; tested).
public enum GroupEditing {
    /// Workspace Groups are offered: off, the sidebar store keeps no group of the projection
    /// (`SidebarStore.groupsOffered`), so no group filter, chip, tab, list or search hit is shown, and
    /// no way into the feature (`+`, the menus' group items, Keep New Groups On) is drawn.
    public static let offered = false

    /// Rename, Delete, Add/Remove and Remove Closed: enabled while the group is editable, else
    /// disabled with why (its store is offline, or this device can only view it).
    public static func availability(_ g: SidebarGroupRow) -> Availability {
        if g.editable { return .enabled }
        return .disabled(L10n.t(g.offline ? "sidebar.group.offlineHelp" : "sidebar.group.readOnlyHelp", g.name))
    }

    /// `+` and New Workspace Group…: disabled while no reachable machine keeps groups, or while this
    /// device can only view the group home.
    public static func newGroup(groupHome: String?, machine: (String) -> MachineInfo?) -> Availability {
        guard let home = groupHome else { return .disabled(L10n.t("sidebar.filter.noGroupStore")) }
        if let m = machine(home), m.readOnly { return .disabled(L10n.t("common.readOnly", m.name)) }
        return .enabled
    }

    /// Every group, in the projection's order, with a checkmark on those holding the workspace.
    public static func memberships(_ groups: [SidebarGroupRow], of ref: WorkspaceRef) -> [GroupMembership] {
        groups.map { GroupMembership(group: $0, holds: $0.holds(ref), availability: availability($0)) }
    }

    /// Whether the workspace menu shows Add to Workspace Group: some group exists or one can be made.
    public static func offersGroups(_ tree: SidebarTree) -> Bool { !tree.groups.isEmpty || tree.groupHome != nil }

    /// Remove Closed Workspaces (N): offered only with N > 0; removes exactly the closed members.
    public static func closedToRemove(_ g: SidebarGroupRow) -> [GroupMemberRef]? { g.closed.isEmpty ? nil : g.closed }

    /// Keep New Groups On's machines, in the sidebar's machine order: those that speak `groups`,
    /// keep a group now, or are the group home, and the saved choice even while it is gone. A
    /// machine this device can only view takes no new group and is left out (unless chosen). Each is
    /// named by `machineName` (`AppModel.machineName`).
    public static func homeChoices(machines: [MachineInfo], order: [String], groups: [SidebarGroupRow],
                                   groupHome: String?, chosen: String?, machineName: (String) -> String) -> [GroupHomeChoice] {
        var wanted = Set(machines.filter { $0.speaksGroups && !$0.readOnly }.map(\.id))
        wanted.formUnion(groups.map(\.storeMachineId))
        if let groupHome { wanted.insert(groupHome) }
        if let chosen { wanted.insert(chosen) }
        let byId = Dictionary(machines.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        wanted = wanted.filter { $0 == chosen || byId[$0]?.readOnly != true }
        var ids = order.filter(wanted.contains)
        ids += machines.map(\.id).filter { wanted.contains($0) && !ids.contains($0) }
        ids += wanted.filter { !ids.contains($0) }.sorted()
        return ids.map { GroupHomeChoice(id: $0, label: machineName($0)) }
    }
}

extension SidebarGroupRow {
    /// The projection's id of a group (`group:<store machine>/<group id>`): the saved filter.
    public static func rowId(store: String, groupId: String) -> String { "group:\(store)/\(groupId)" }
}

extension AppModel {
    /// `+` and New Workspace Group….
    public var newGroupAvailability: Availability {
        GroupEditing.newGroup(groupHome: sidebar.shape.groupHome) { connection.machine($0) }
    }

    /// The group whose list the window shows (its filter), if any.
    public var filterGroup: SidebarGroupRow? {
        if case .group(let id) = sidebarFilter { return sidebar.shape.group(id) }
        return nil
    }

    /// Makes a group on the group home and selects it in this window: the filter names it now and
    /// shows it when the store's snapshot arrives (`SidebarFilter.resolved`). False when it failed
    /// (a toast says why).
    @discardableResult
    public func createGroup(named name: String, members: [GroupMemberRef] = []) async -> Bool {
        let store = sidebar.tree.groupHome
        guard let groupId = await sidebar.createGroup(name: name, members: members), let store else { return false }
        window.setSidebarFilter(.group(SidebarGroupRow.rowId(store: store, groupId: groupId)))
        return true
    }

    /// A group chosen in Add to Workspace Group: a checked one lets the workspace go, another takes it.
    public func toggleMembership(_ group: SidebarGroupRow, _ ref: WorkspaceRef) async {
        guard group.editable else { return }
        if group.holds(ref) {
            await sidebar.removeFromGroup(group, [ref])
        } else {
            await sidebar.addToGroup(group, ref)
        }
    }

    // MARK: Sheets

    /// New Workspace Group… from a workspace's menu: a name, then a group holding the workspace.
    public func beginNewGroup(with members: [GroupMemberRef]) {
        guard newGroupAvailability.isEnabled else { return }
        dialogs.closeSheets(.superseded)
        dialogs.groupSheet = GroupSheet(kind: .create(members))
    }

    public func beginRenameGroup(_ group: SidebarGroupRow) {
        guard group.editable else { return }
        dialogs.closeSheets(.superseded)
        dialogs.groupSheet = GroupSheet(kind: .rename(group), draft: group.name)
    }

    /// Delete Group…: asks first.
    public func beginDeleteGroup(_ group: SidebarGroupRow) {
        guard group.editable else { return }
        dialogs.closeSheets(.superseded)
        dialogs.groupSheet = GroupSheet(kind: .delete(group))
    }

    public func cancelGroupSheet() {
        guard dialogs.groupSheet != nil else { return }
        dialogs.groupSheet = nil
        dialogs.closed(.cancelled)
    }

    /// The sheet's primary: closes it when the write is taken; keeps it open (a toast says why) when not.
    public func submitGroupSheet() async {
        guard var sheet = dialogs.groupSheet, !sheet.submitting else { return }
        var name = ""
        if case .delete = sheet.kind {} else {
            guard case .ok(let n) = sheet.nameCheck else { return }
            name = n
        }
        sheet.submitting = true
        dialogs.groupSheet = sheet
        let ok: Bool
        switch sheet.kind {
        case .create(let members):
            ok = await createGroup(named: name, members: members)
        case .rename(let g):
            let current = sidebar.shape.group(g.id) ?? g
            if name == current.name { ok = true } else { ok = await sidebar.renameGroup(current, to: name) }
        case .delete(let g):
            ok = await sidebar.deleteGroup(sidebar.shape.group(g.id) ?? g)
        }
        guard dialogs.groupSheet?.id == sheet.id else { return }
        if ok {
            dialogs.groupSheet = nil
            dialogs.closed(.succeeded)
        } else {
            dialogs.groupSheet?.submitting = false
        }
    }
}
