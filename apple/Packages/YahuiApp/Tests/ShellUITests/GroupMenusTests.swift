import AppState
import Foundation
import Testing
@testable import ShellUI

/// Editing Workspace Groups from the Mac and iPad sidebar (docs/01-overview/01.08 › Mac sidebar):
/// the Add to Workspace Group submenu, the group button's menu, `+`, the sheets and Keep New
/// Groups On. The menus' look and their opening on right-click or long-press are checked by real
/// clicks and touches, not here.
@Suite("Group menus", .serialized) @MainActor
struct GroupMenusTests {
    /// A client whose group writes are recorded as "op store group args" and change nothing (the
    /// store's snapshot would).
    final class Stub: ClientAPI, @unchecked Sendable {
        let lock = NSLock()
        var tree: SidebarTree
        var machineList: [MachineInfo]
        var calls: [String] = []
        init(_ tree: SidebarTree, machines: [MachineInfo]) { self.tree = tree; machineList = machines }

        func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
        func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g", connected: true)] }
        func machines() -> [MachineInfo] { lock.withLock { machineList } }
        func discoverySettled() -> Bool { true }
        func catalog(machineId: String) -> CatalogSnapshot? { nil }
        func watchCatalog(machineId: String) {}
        func unwatchCatalog(machineId: String) {}
        func sidebar(preferences: SidebarPreferences) -> SidebarTree { lock.withLock { tree } }
        func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
            SubmitOutcome(commandId: "c", status: .accepted)
        }
        func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { [] }
        func command(machineId: String, commandId: String) async throws -> CommandRecordInfo {
            CommandRecordInfo(id: commandId, kind: "", state: .accepted)
        }
        func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
            throw ViewInputError.closed(code: "unreachable")
        }
        func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
            throw ViewInputError.closed(code: "unreachable")
        }
        func shutdown() {}

        private func record(_ call: String) { lock.withLock { calls.append(call) } }
        private static func refs(_ m: [GroupMemberRef]) -> String { m.map { "\($0.machineId)/\($0.workspaceId)" }.joined(separator: ",") }
        func groupsCreate(store: String, name: String, members: [GroupMemberRef]) async throws -> String {
            record("create \(store) \(name) [\(Self.refs(members))]")
            return "grp_new"
        }
        func groupsRename(store: String, groupId: String, name: String) async throws { record("rename \(store) \(groupId) \(name)") }
        func groupsDelete(store: String, groupId: String) async throws { record("delete \(store) \(groupId)") }
        func groupsAddMember(store: String, groupId: String, member: GroupMemberRef) async throws {
            record("add \(store) \(groupId) [\(Self.refs([member]))]")
        }
        func groupsRemoveMembers(store: String, groupId: String, members: [GroupMemberRef]) async throws {
            record("remove \(store) \(groupId) [\(Self.refs(members))]")
        }
        var recorded: [String] { lock.withLock { calls } }
    }

    static let w1 = WorkspaceRef(machineId: "A", workspaceId: "w1")
    static let w2 = WorkspaceRef(machineId: "B", workspaceId: "w2")

    static func row(_ ref: WorkspaceRef) -> SidebarRow {
        SidebarRow(id: "workspace:\(ref.workspaceId)", kind: .workspace, title: ref.workspaceId, machineId: ref.machineId,
                   runtimeId: "rt", workspaceId: ref.workspaceId)
    }

    /// Release (on A, holds w1, two closed members), Frontend (on B, offline), Docs (on C, read only).
    static let release = SidebarGroupRow(id: "group:A/g1", groupId: "g1", storeMachineId: "A", name: "Release",
                                         members: [row(w1)],
                                         closed: [WorkspaceRef(machineId: "A", workspaceId: "w9"), WorkspaceRef(machineId: "B", workspaceId: "w8")])
    static let frontend = SidebarGroupRow(id: "group:B/g2", groupId: "g2", storeMachineId: "B", name: "Frontend", editable: false,
                                          offline: true, members: [row(w1)])
    static let docs = SidebarGroupRow(id: "group:C/g3", groupId: "g3", storeMachineId: "C", name: "Docs", editable: false)

    static let machines = [
        MachineInfo(id: "A", label: "Mac A", reachable: true, speaksGroups: true),
        MachineInfo(id: "B", label: "Mac B", reachable: false, speaksGroups: true),
        MachineInfo(id: "C", label: "Mac C", reachable: true, readOnly: true, speaksGroups: true),
        MachineInfo(id: "D", label: "Mac D", reachable: true),
    ]

    static func tree(groupHome: String? = "A") -> SidebarTree {
        let machineRows = ["A", "B", "C", "D"].map { SidebarRow(id: "machine:\($0)", kind: .machine, title: "Mac \($0)", machineId: $0) }
        return SidebarTree(machines: machineRows, groups: [release, frontend, docs], groupHome: groupHome)
    }

    private func started(_ stub: Stub) async -> AppModel {
        let model = AppModel(storage: MemoryStorage())
        model.sidebar.groupsOffered = true
        model.attach(stub)
        for _ in 0..<100 where model.sidebar.shape.groups.isEmpty { try? await Task.sleep(for: .milliseconds(20)) }
        return model
    }

    // MARK: Add to Workspace Group

    @Test func theSubmenuListsEveryGroupWithCheckmarks() {
        let m = GroupEditing.memberships(Self.tree().groups, of: Self.w1)
        #expect(m.map(\.group.name) == ["Release", "Frontend", "Docs"], "every group, in the projection's order")
        #expect(m.map(\.holds) == [true, true, false], "a checkmark on the groups holding the workspace")
        #expect(GroupEditing.memberships(Self.tree().groups, of: Self.w2).map(\.holds) == [false, false, false])
        let closed = GroupEditing.memberships(Self.tree().groups, of: WorkspaceRef(machineId: "A", workspaceId: "w9"))
        #expect(closed.map(\.holds) == [true, false, false], "a closed member is still held")
    }

    @Test func offlineOrReadOnlyGroupsAreDisabledWithWhy() {
        let m = GroupEditing.memberships(Self.tree().groups, of: Self.w1)
        #expect(m.map(\.availability.isEnabled) == [true, false, false])
        #expect(m[1].availability.reason == L10n.t("sidebar.group.offlineHelp", "Frontend"))
        #expect(m[2].availability.reason == L10n.t("sidebar.group.readOnlyHelp", "Docs"))
        #expect(GroupEditing.availability(Self.release) == .enabled)
    }

    @Test func theSubmenuShowsWhileAGroupExistsOrOneCanBeMade() {
        #expect(GroupEditing.offersGroups(Self.tree()))
        #expect(GroupEditing.offersGroups(SidebarTree(groupHome: "A")), "New Workspace Group… alone")
        #expect(!GroupEditing.offersGroups(SidebarTree()), "no group and no machine to keep one")
    }

    @Test func togglingAddsOrRemovesAndNeverEditsALockedGroup() async {
        let stub = Stub(Self.tree(), machines: Self.machines)
        let model = await started(stub)
        await model.toggleMembership(Self.release, Self.w1)
        await model.toggleMembership(Self.release, Self.w2)
        await model.toggleMembership(Self.frontend, Self.w1)
        await model.toggleMembership(Self.docs, Self.w2)
        #expect(stub.recorded == ["remove A g1 [A/w1]", "add A g1 [B/w2]"],
                "a checked group lets the workspace go, another takes it; offline and read-only groups are not written")
        #expect(model.sidebar.shape.group("group:A/g1")?.members.count == 1, "nothing changes before the store's snapshot")
    }

    @Test func newWorkspaceGroupHoldsTheWorkspaceAndIsSelected() async {
        let stub = Stub(Self.tree(), machines: Self.machines)
        let model = await started(stub)
        model.beginNewGroup(with: [Self.w2])
        #expect(model.dialogs.groupSheet?.kind == .create([Self.w2]))
        #expect(stub.recorded.isEmpty, "a name first")
        model.dialogs.groupSheet?.draft = "  Infra  "
        await model.submitGroupSheet()
        #expect(stub.recorded == ["create A Infra [B/w2]"], "on the group home, trimmed, with the workspace")
        #expect(model.dialogs.groupSheet == nil)
        #expect(model.window.sidebarFilter == .group("group:A/grp_new"), "selected; shown when its snapshot arrives")
    }

    @Test func theSheetRefusesANameTheProtocolRefuses() async {
        let stub = Stub(Self.tree(), machines: Self.machines)
        let model = await started(stub)
        model.beginNewGroup(with: [Self.w1])
        for bad in ["", "   ", "a\nb", String(repeating: "x", count: 65)] {
            model.dialogs.groupSheet?.draft = bad
            await model.submitGroupSheet()
        }
        #expect(stub.recorded.isEmpty)
        #expect(model.dialogs.groupSheet != nil, "the sheet stays")
    }

    // MARK: `+`

    @Test func plusIsDisabledWithoutAStoreOrOnAReadOnlyOne() {
        let lookup = { (id: String) in Self.machines.first { $0.id == id } }
        #expect(GroupEditing.newGroup(groupHome: nil, machine: lookup) == .disabled(L10n.t("sidebar.filter.noGroupStore")))
        #expect(GroupEditing.newGroup(groupHome: "C", machine: lookup) == .disabled(L10n.t("common.readOnly", "Mac C")))
        #expect(GroupEditing.newGroup(groupHome: "A", machine: lookup) == .enabled)
    }

    @Test func plusCreatesAnEmptyGroupOnTheGroupHome() async {
        let stub = Stub(Self.tree(groupHome: "A"), machines: Self.machines)
        let model = await started(stub)
        #expect(await model.createGroup(named: "Release 2"))
        #expect(stub.recorded == ["create A Release 2 []"])
        #expect(model.window.sidebarFilter == .group("group:A/grp_new"))
        #expect(model.sidebarFilter == .all, "until the snapshot holds it, the list is All")
    }

    @Test func withoutAGroupHomeNewWorkspaceGroupOpensNothing() async {
        let stub = Stub(Self.tree(groupHome: nil), machines: Self.machines)
        let model = await started(stub)
        model.beginNewGroup(with: [Self.w1])
        #expect(model.dialogs.groupSheet == nil)
    }

    // MARK: The group button's menu

    @Test func removeClosedIsOfferedOnlyWithClosedMembersAndSendsExactlyThem() async throws {
        #expect(GroupEditing.closedToRemove(Self.frontend) == nil, "N = 0: not offered")
        let closed = try #require(GroupEditing.closedToRemove(Self.release))
        #expect(closed == Self.release.closed)
        let stub = Stub(Self.tree(), machines: Self.machines)
        let model = await started(stub)
        await model.sidebar.removeFromGroup(Self.release, closed)
        #expect(stub.recorded == ["remove A g1 [A/w9,B/w8]"], "the closed members in one change, the shown one kept")
    }

    @Test func deleteAsksFirst() async {
        let stub = Stub(Self.tree(), machines: Self.machines)
        let model = await started(stub)
        model.beginDeleteGroup(Self.release)
        #expect(model.dialogs.groupSheet?.kind == .delete(Self.release))
        #expect(stub.recorded.isEmpty, "nothing deleted before the confirmation")
        model.cancelGroupSheet()
        #expect(model.dialogs.groupSheet == nil && stub.recorded.isEmpty, "Cancel deletes nothing")
        model.beginDeleteGroup(Self.release)
        await model.submitGroupSheet()
        #expect(stub.recorded == ["delete A g1"])
        #expect(model.dialogs.groupSheet == nil)
    }

    @Test func aLockedGroupOpensNoSheet() async {
        let stub = Stub(Self.tree(), machines: Self.machines)
        let model = await started(stub)
        model.beginRenameGroup(Self.frontend)
        model.beginDeleteGroup(Self.docs)
        #expect(model.dialogs.groupSheet == nil)
    }

    @Test func renameSendsOnlyANewName() async {
        let stub = Stub(Self.tree(), machines: Self.machines)
        let model = await started(stub)
        model.beginRenameGroup(Self.release)
        #expect(model.dialogs.groupSheet?.draft == "Release", "prefilled")
        model.dialogs.groupSheet?.draft = "Release "
        await model.submitGroupSheet()
        #expect(stub.recorded.isEmpty && model.dialogs.groupSheet == nil, "the same name closes without a write")
        model.beginRenameGroup(Self.release)
        model.dialogs.groupSheet?.draft = "Shipping"
        await model.submitGroupSheet()
        #expect(stub.recorded == ["rename A g1 Shipping"])
    }

    @Test func aGroupsListKnowsItsGroupForRemoveFrom() async {
        let stub = Stub(Self.tree(), machines: Self.machines)
        let model = await started(stub)
        #expect(model.filterGroup == nil)
        model.window.setSidebarFilter(.group(Self.release.id))
        #expect(model.filterGroup?.name == "Release", "the group the list shows")
    }

    // MARK: Names and Keep New Groups On

    @Test func namesFollowTheProtocol() {
        #expect(GroupName.check("") == .empty)
        #expect(GroupName.check("  \t ") == .empty)
        #expect(GroupName.check(" Release ") == .ok("Release"))
        #expect(GroupName.check(String(repeating: "x", count: 64)) == .ok(String(repeating: "x", count: 64)))
        #expect(GroupName.check(String(repeating: "x", count: 65)) == .invalid)
        #expect(GroupName.check("a\nb") == .invalid)
        #expect(GroupName.check("👨‍👩‍👧") == .ok("👨‍👩‍👧"), "a joiner is not a control character")
        #expect(GroupName.check(String(repeating: "👨‍👩‍👧", count: 13)) == .invalid, "counted in scalars: 13 × 5 = 65")
    }

    @Test func keepNewGroupsOnListsTheMachinesThatCanKeepThem() {
        let t = Self.tree()
        let order = t.machines.compactMap(\.machineId)
        let name = { (id: String) in "Mac \(id)" }
        let choices = GroupEditing.homeChoices(machines: Self.machines, order: order, groups: [Self.release], groupHome: "A", chosen: nil,
                                               machineName: name)
        #expect(choices.map(\.id) == ["A", "B"], "speaks groups; read only and without groups left out")
        #expect(choices.map(\.label) == ["Mac A", "Mac B"])
        let chosen = GroupEditing.homeChoices(machines: Self.machines, order: order, groups: [], groupHome: "A", chosen: "Z",
                                              machineName: name)
        #expect(chosen.map(\.id) == ["A", "B", "Z"], "a saved choice that is gone stays listed")
        let reversed = GroupEditing.homeChoices(machines: Self.machines, order: ["B", "A"], groups: [], groupHome: nil, chosen: nil,
                                                machineName: name)
        #expect(reversed.map(\.id) == ["B", "A"], "the sidebar's machine order")
        let stores = GroupEditing.homeChoices(machines: [MachineInfo(id: "E", label: "Mac E", reachable: true)], order: ["E"],
                                              groups: [SidebarGroupRow(id: "group:E/g", groupId: "g", storeMachineId: "E", name: "x")],
                                              groupHome: nil, chosen: nil, machineName: name)
        #expect(stores.map(\.id) == ["E"], "a machine keeping a group is listed")
    }
}
