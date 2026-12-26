import AppState
import DesignSystem
import Testing

/// A workspace's colour from its hue, and what leads a sidebar row: its own icon, its colour block, or its symbol.
@Suite struct WorkspaceTintTests {
    private func near(_ c: (red: Double, green: Double, blue: Double), _ want: (Double, Double, Double)) -> Bool {
        abs(c.red - want.0) < 0.003 && abs(c.green - want.1) < 0.003 && abs(c.blue - want.2) < 0.003
    }

    /// Rose, butter yellow, periwinkle, light and dark: one lightness and chroma for every hue (OKLCH).
    @Test func aHueGivesTheSameSoftColourInEachAppearance() {
        let light = [(5, (0.995, 0.699, 0.763)), (95, (0.865, 0.794, 0.525)), (275, (0.725, 0.778, 1.000))]
        let dark = [(5, (0.991, 0.741, 0.793)), (95, (0.879, 0.820, 0.599)), (275, (0.761, 0.807, 1.000))]
        for (hue, want) in light {
            let c = WorkspaceTint.rgb(hue: Double(hue), dark: false)
            #expect(near(c, want), "light \(hue): \(c)")
        }
        for (hue, want) in dark {
            let c = WorkspaceTint.rgb(hue: Double(hue), dark: true)
            #expect(near(c, want), "dark \(hue): \(c)")
        }
        // A whole turn is the same hue.
        #expect(near(WorkspaceTint.rgb(hue: 365, dark: true), (0.991, 0.741, 0.793)))
    }

    @Test func aRowsOwnIconWinsThenItsBlockThenItsSymbol() {
        let ws = SidebarRow(id: "workspace:w1", kind: .workspace, title: "meadow", machineId: "m", workspaceId: "w1", hue: 185)
        #expect(SidebarLeading.of(ws, ownIcon: true) == .ownIcon)
        #expect(SidebarLeading.of(ws, ownIcon: false) == .block(hue: 185))
        var worktree = ws
        worktree.linkedWorktree = true
        worktree.hue = 35
        #expect(SidebarLeading.of(worktree, ownIcon: false) == .block(hue: 35), "a worktree has its own block")
        var older = ws
        older.hue = nil
        #expect(SidebarLeading.of(older, ownIcon: false) == .symbol, "an older source: the folder")
        let machine = SidebarRow(id: "machine:m", kind: .machine, title: "machine-a", machineId: "m", hue: 5)
        #expect(SidebarLeading.of(machine, ownIcon: false) == .symbol)
    }

    /// A project on several machines is led by its first main workspace's mark (its hue from the library), the Home
    /// row that is the home workspace by that workspace's; without one, both have their symbol.
    @Test func aProjectAndTheHomeRowCarryAWorkspacesMark() {
        let project = SidebarRow(id: "project:app", kind: .project, title: "app", hue: 40)
        #expect(SidebarLeading.of(project, ownIcon: false) == .block(hue: 40))
        #expect(SidebarLeading.of(project, ownIcon: true) == .ownIcon)
        var plain = project
        plain.hue = nil
        #expect(SidebarLeading.of(plain, ownIcon: false) == .symbol, "its first main without a mark: the folder")
        let home = SidebarRow(id: "machine:m/home/rt", kind: .workspace, title: "Home", machineId: "m", workspaceId: "h", hue: 210, home: true)
        #expect(SidebarLeading.of(home, ownIcon: false) == .block(hue: 210))
        let container = SidebarRow(id: "machine:m/home/rt", kind: .home, title: "Home", machineId: "m", home: true)
        #expect(SidebarLeading.of(container, ownIcon: false) == .symbol, "no home workspace: the house")
    }
}
