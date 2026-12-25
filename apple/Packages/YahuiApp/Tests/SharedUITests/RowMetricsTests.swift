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

    /// The default: a two-line row 50 points high, 5 points above and under its text.
    @Test func standardIsTwoLinesFiftyPointsHigh() {
        let m = RowDensity.standard.metrics
        #expect(m.twoLines && m.homeRow == 50 && m.homeInset == 5 && m.rowInset == 4)
        #expect(m.inspectorRow == 38)
    }

    @Test func roomyIsTwoLinesHigherStill() {
        let m = RowDensity.roomy.metrics
        #expect(m.twoLines && m.homeRow == 60 && m.homeInset == 10 && m.rowInset == nil)
        #expect(m.inspectorRow == DesignTokens.Layout.touchRow)
        #expect(m.inspectorRow == 44)
    }

    @Test func homeRowsGrowWithEachStepAndKeepTheTouchTarget() {
        let rows = RowDensity.allCases.map(\.metrics.homeRow)
        #expect(rows == rows.sorted() && Set(rows).count == 3 && rows.allSatisfy { $0 >= DesignTokens.Layout.touchTarget })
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
