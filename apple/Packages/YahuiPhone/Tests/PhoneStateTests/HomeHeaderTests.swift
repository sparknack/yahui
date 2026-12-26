import AppState
import Foundation
import Testing
@testable import PhoneState

/// A machine's section title is its name alone; a machine with two runtimes has one section per
/// runtime, which carries the runtime and its instance apart (`HomeSection.detail`: a second line in
/// the iPad's sidebar, joined after the name on iPhone Home).
@MainActor @Suite struct HomeHeaderTests {
    @Test func aRuntimeIsTheHeadersSecondLine() {
        let r1 = RuntimeInfo(id: "r1", backend: "herdr", sessionName: "default")
        let r2 = RuntimeInfo(id: "r2", backend: "herdr-core", sessionName: "nightly")
        let c = CatalogSnapshot(
            machineId: "m1", runtimes: [r1, r2],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "meadow"),
                         WorkspaceInfo(id: "w2", runtimeId: "r2", label: "carousel")])
        let name = "build-box-in-the-north-rack"
        let tree = SidebarTree(machines: [SidebarRow(id: "m", kind: .machine, title: name, machineId: "m1", children: [
            SidebarRow(id: "w1", kind: .workspace, title: "meadow", machineId: "m1", runtimeId: "r1", workspaceId: "w1"),
            SidebarRow(id: "w2", kind: .workspace, title: "carousel", machineId: "m1", runtimeId: "r2", workspaceId: "w2"),
        ])])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: ["m1": c], tree: tree, machines: [MachineInfo(id: "m1", label: name, reachable: true)]))
        m.flushNow()
        let sections = HomeModel.sections(.machines, model: m)
        #expect(sections.map(\.title) == [name, name], "the machine's name alone, never joined to the runtime")
        #expect(sections.map(\.detail) == ["herdr · default", "herdr-core · nightly"])
        #expect(sections.map(\.machineId) == ["m1", "m1"])
    }

    /// A home workspace on each runtime: the library gives a Home row per runtime, and each is in
    /// the section of the runtime it carries.
    @Test func homeIsInEachRuntimesSection() {
        let r1 = RuntimeInfo(id: "r1", backend: "herdr", sessionName: "default")
        let r2 = RuntimeInfo(id: "r2", backend: "herdr-core", sessionName: "nightly")
        let c = CatalogSnapshot(
            machineId: "m1", runtimes: [r1, r2],
            workspaces: [WorkspaceInfo(id: "h1", runtimeId: "r1", label: "home-a"), WorkspaceInfo(id: "h2", runtimeId: "r2", label: "home-b"),
                         WorkspaceInfo(id: "w2", runtimeId: "r2", label: "carousel")])
        func ws(_ id: String, _ rt: String, _ title: String) -> SidebarRow {
            SidebarRow(id: id, kind: .workspace, title: title, machineId: "m1", runtimeId: rt, workspaceId: id)
        }
        func home(_ rt: String, _ ws: SidebarRow) -> SidebarRow {
            SidebarRow(id: "m/home/\(rt)", kind: .home, title: "Home", machineId: "m1", runtimeId: rt, children: [ws])
        }
        let tree = SidebarTree(machines: [SidebarRow(id: "m", kind: .machine, title: "studio", machineId: "m1", children: [
            home("r1", ws("h1", "r1", "home-a")), home("r2", ws("h2", "r2", "home-b")),
            ws("w2", "r2", "carousel"),
        ])])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: ["m1": c], tree: tree, machines: [MachineInfo(id: "m1", label: "studio", reachable: true)]))
        m.flushNow()
        let sections = HomeModel.sections(.machines, model: m)
        #expect(sections.map(\.detail) == ["herdr · default", "herdr-core · nightly"])
        #expect(sections.map { $0.rows.map(\.id) } == [["m/home/r1"], ["m/home/r2", "w2"]])
        #expect(sections.map { $0.rows[0].children.map(\.id) } == [["h1"], ["h2"]])
    }

    /// Under Projects a machine is the Mac sidebar's header, not a row: its workspaces follow it at its level; a machine
    /// with more than one runtime is headed by the runtime of its rows while "Show backends" is on (the Mac's header id
    /// and words), one header without the runtime while it is off. A machine's section still names its runtime with the
    /// session.
    @Test func aProjectsMachineIsTheMacsHeaderAndASectionNamesItsRuntime() {
        let r1 = RuntimeInfo(id: "r1", backend: "herdr", sessionName: "default")
        let r2 = RuntimeInfo(id: "r2", backend: "herdr-core", sessionName: "default")
        let c = CatalogSnapshot(machineId: "m1", runtimes: [r1, r2],
                                workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "meadow"),
                                             WorkspaceInfo(id: "w2", runtimeId: "r2", label: "notes")])
        func ws(_ id: String, _ m: String, _ rt: String, _ title: String) -> SidebarRow {
            SidebarRow(id: id, kind: .workspace, title: title, machineId: m, runtimeId: rt, workspaceId: id)
        }
        let project = SidebarRow(id: "project:meadow", kind: .project, title: "meadow", children: [
            SidebarRow(id: "project:meadow/machine:m1", kind: .machine, title: "machine-a", machineId: "m1", children: [ws("w1", "m1", "r1", "meadow")]),
            SidebarRow(id: "project:meadow/machine:m2", kind: .machine, title: "machine-b", machineId: "m2", children: [ws("v1", "m2", "q1", "meadow")]),
        ])
        let tree = SidebarTree(sharedProjects: [project], machines: [
            SidebarRow(id: "machine:m1", kind: .machine, title: "machine-a", machineId: "m1", children: [ws("w2", "m1", "r2", "notes")]),
        ])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: ["m1": c], tree: tree, machines: [MachineInfo(id: "m1", label: "machine-a", reachable: true),
                                                                          MachineInfo(id: "m2", label: "machine-b", reachable: true)]))
        m.flushNow()
        let p = HomeModel.sections(.projects, model: m).first?.rows.first
        #expect(p?.id == "project:meadow" && p?.kind == .group)
        #expect(p?.lines.map(\.id) == ["project:meadow/machine:m1#r1", "w1", "project:meadow/machine:m2", "v1"])
        #expect(p?.children.map(\.kind) == [.header(machineId: "m1"), .header(machineId: "m2")])
        #expect(p?.children.map(\.subtitle) == [r1.displayName, nil], "the runtime after the name, as the Mac's header")
        #expect(m.sidebarItems.filter { $0.kind == .machine && $0.section == .projects }.map(\.id) == p?.children.map(\.id),
                "the Mac's headers")
        m.preferences.showBackends = false
        let one = HomeModel.sections(.projects, model: m).first?.rows.first
        #expect(one?.lines.map(\.id) == ["project:meadow/machine:m1", "w1", "project:meadow/machine:m2", "v1"])
        #expect(one?.children.map(\.subtitle) == [nil, nil])
        m.preferences.showBackends = true
        let machines = HomeModel.sections(.machines, model: m)
        #expect(machines.map(\.title) == ["machine-a"])
        #expect(machines.map(\.detail) == ["herdr-core · default"])
    }

    /// Only the Mac's sidebar draws a workspace's colour block: the touch lists draw a workspace with a hue, and a
    /// linked worktree with its own, as they did (the folder and the worktree glyph).
    @Test func theTouchListsDrawAWorkspaceWithAHueAsBefore() {
        let c = CatalogSnapshot(machineId: "m1", runtimes: [RuntimeInfo(id: "r1", backend: "herdr", sessionName: "default")],
                                workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "meadow"),
                                             WorkspaceInfo(id: "w2", runtimeId: "r1", label: "notes")])
        let tree = SidebarTree(machines: [SidebarRow(id: "m", kind: .machine, title: "studio", machineId: "m1", children: [
            SidebarRow(id: "w1", kind: .workspace, title: "meadow", machineId: "m1", runtimeId: "r1", workspaceId: "w1", hue: 5),
            SidebarRow(id: "w2", kind: .workspace, title: "notes", machineId: "m1", runtimeId: "r1", workspaceId: "w2",
                       linkedWorktree: true, hue: 185),
        ])])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: ["m1": c], tree: tree, machines: [MachineInfo(id: "m1", label: "studio", reachable: true)]))
        m.flushNow()
        let rows = HomeModel.sections(.machines, model: m).flatMap(\.rows)
        #expect(rows.map(\.id) == ["w1", "w2"])
        #expect(rows.map(\.icon) == ["folder", "branch"])
    }

    @Test func oneRuntimeHasNoSecondLine() {
        let c = CatalogSnapshot(machineId: "m1", runtimes: [RuntimeInfo(id: "r1", backend: "herdr", sessionName: "default")],
                                workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "meadow")])
        let tree = SidebarTree(machines: [SidebarRow(id: "m", kind: .machine, title: "studio", machineId: "m1", children: [
            SidebarRow(id: "w1", kind: .workspace, title: "meadow", machineId: "m1", runtimeId: "r1", workspaceId: "w1"),
        ])])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: ["m1": c], tree: tree, machines: [MachineInfo(id: "m1", label: "studio", reachable: true)]))
        m.flushNow()
        let sections = HomeModel.sections(.machines, model: m)
        #expect(sections.map(\.title) == ["studio"])
        #expect(sections.map(\.detail) == [nil])
    }
}
