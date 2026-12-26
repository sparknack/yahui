import AppState
import Foundation
import DesignSystem
import Testing
@testable import SharedUI

/// Row density (Settings › Appearance › Sidebar) → how Home rows and the inspector's rows are drawn.
@Suite struct RowMetricsTests {
    @Test func compactIsOneLineAtTheTouchTarget() {
        let m = RowDensity.compact.metrics
        #expect(!m.twoLines && m.homeRow == 44 && m.homeInset == 4 && m.rowInset == nil)
        #expect(m.inspectorRow == 32)
    }

    /// The default: two lines at the touch target, 3 points above and under its text.
    @Test func standardIsTwoLinesAtTheTouchTarget() {
        let m = RowDensity.standard.metrics
        #expect(m.twoLines && m.homeRow == 44 && m.homeInset == 3 && m.rowInset == 4)
        #expect(m.inspectorRow == 38)
    }

    @Test func roomyIsTwoLinesHigherStill() {
        let m = RowDensity.roomy.metrics
        #expect(m.twoLines && m.homeRow == 54 && m.homeInset == 8 && m.rowInset == nil)
        #expect(m.inspectorRow == DesignTokens.Layout.touchRow)
        #expect(m.inspectorRow == 44)
    }

    /// Compact and Standard both at the touch target (Compact puts the secondary text on the title's line), Roomy higher.
    @Test func homeRowsNeverShrinkWithAStepAndKeepTheTouchTarget() {
        let rows = RowDensity.allCases.map(\.metrics.homeRow)
        #expect(rows == rows.sorted() && Set(rows).count == 2 && rows.allSatisfy { $0 >= DesignTokens.Layout.touchTarget })
    }

    @Test func inspectorRowsGrowWithEachStep() {
        let rows = RowDensity.allCases.map(\.metrics.inspectorRow)
        #expect(rows == rows.sorted() && Set(rows).count == 3)
    }

    /// Kept with the other appearance preferences; Standard until chosen, and a saved value a
    /// build does not know falls back to Standard.
    @MainActor @Test func persistsWithTheAppearancePreferences() {
        let storage = MemoryStorage()
        #expect(AppPreferences(storage: storage).rowDensity == .standard)
        AppPreferences(storage: storage).rowDensity = .compact
        #expect(AppPreferences(storage: storage).rowDensity == .compact)
        storage.set(Data(#"{"rowDensity":"huge","showHooks":true}"#.utf8), forKey: PreferenceKey.appearance)
        let p = AppPreferences(storage: storage)
        #expect(p.rowDensity == .standard && p.showHooks)
    }
}
