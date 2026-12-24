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
}
