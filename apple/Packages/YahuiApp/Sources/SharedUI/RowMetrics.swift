import AppState
import CoreGraphics
import DesignSystem

/// What a Row density step means for the rows drawn (iPhone and iPad): the Home lists (the
/// iPad's sidebar) and the inspector's Files and Changes rows on touch. Every step draws the Home rows flat on the
/// list's ground, without separators; the steps differ in height and in where the secondary text goes. A one-line
/// Home row is never under the 44-point touch target.
public struct RowMetrics: Equatable, Sendable {
    /// A Home row's secondary text on a second line under the title; otherwise after the title
    /// on the same line, smaller and grey. The inspector's Changes rows on touch put their folder
    /// the same way.
    public let twoLines: Bool
    /// A Home row's least height (a one-line row has it too); Dynamic Type grows a row past it. Never under the
    /// 44-point touch target.
    public let homeRow: CGFloat
    /// A Home row's top and bottom inset inside that height.
    public let homeInset: CGFloat
    /// An inspector Worktrees row's top and bottom inset on touch; nil: the list style's own.
    public let rowInset: CGFloat?
    /// Height of an inspector Files or Changes row on touch.
    public let inspectorRow: CGFloat
}

extension RowDensity {
    public var metrics: RowMetrics {
        switch self {
        case .compact:
            RowMetrics(twoLines: false, homeRow: DesignTokens.Layout.touchRow, homeInset: 4, rowInset: nil,
                       inspectorRow: DesignTokens.Layout.touchRowCompact)
        case .standard:
            // Two lines at the touch target: a 16-point title over a 13-point line, 3 points above and under.
            RowMetrics(twoLines: true, homeRow: DesignTokens.Layout.touchRow, homeInset: 3,
                       rowInset: DesignTokens.Layout.touchRowInsetStandard, inspectorRow: DesignTokens.Layout.touchRowStandard)
        case .roomy:
            RowMetrics(twoLines: true, homeRow: 54, homeInset: 8, rowInset: nil, inspectorRow: DesignTokens.Layout.touchRow)
        }
    }
}
