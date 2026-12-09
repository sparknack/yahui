import Testing
@testable import TerminalKit
#if canImport(UIKit)
import UIKit
private typealias PlatformFont = UIFont
#else
import AppKit
private typealias PlatformFont = NSFont
#endif

/// The terminal key bar's layout (design: Input › Terminal keys): ••• opens
/// a grid of more keys above the base row instead of swapping the row; ••• and
/// hide keyboard stay fixed at the row's trailing end.
@Suite("Terminal key bar layout")
struct TerminalKeyBarLayoutTests {
    typealias Layout = TerminalKeyBarLayout

    /// The keys the old ••• row swapped in, in its order: the grid holds the same keys.
    static let oldMoreKeys: [TerminalKeys.Key] =
        ["|", "~", "/", "\\", "-", "_", "`", "{", "}", "[", "]", "$"].map { TerminalKeys.Key.character($0) }
        + (1...12).map { TerminalKeys.Key.named("F\($0)")! }
        + ["Home", "End", "PageUp", "PageDown", "Delete", "Insert"].map { TerminalKeys.Key.named($0)! }

    static func keys(_ items: [Layout.Item]) -> [TerminalKeys.Key] {
        items.compactMap { if case let .key(_, k, _) = $0 { return k } else { return nil } }
    }

    static func opened(pad: Bool, hardwareKeyboard: Bool = false) -> Layout {
        var l = Layout(pad: pad, hardwareKeyboard: hardwareKeyboard)
        l.toggleMore()
        return l
    }

    @Test func moreOpensAndClosesTheGridAndHidingTheKeyboardClosesIt() {
        var l = Layout(pad: false)
        #expect(!l.expanded)
        #expect(l.rows(width: 402).isEmpty && l.gridHeight(width: 402) == 0)
        #expect(l.height(width: 402) == Layout.rowHeight)
        l.toggleMore()
        #expect(l.expanded && !l.rows(width: 402).isEmpty)
        // The base row stays as it was under the grid.
        #expect(l.base == Layout(pad: false).base)
        #expect(l.height(width: 402) == Layout.rowHeight + l.gridHeight(width: 402))
        l.toggleMore()
        #expect(!l.expanded && l.rows(width: 402).isEmpty)
        l.toggleMore()
        l.keyboardHidden()
        #expect(!l.expanded)
    }

    /// ••• and hide keyboard sit at the row's trailing end, outside its
    /// scrolling, hide keyboard last, open or closed.
    @Test func hideKeyboardIsAlwaysTheLastFixedKey() {
        #expect(Layout.fixed == [.more, .hideKeyboard])
    }

    @Test func everyMoreKeyIsShownExactlyOnce() {
        for pad in [false, true] {
            for hw in [false, true] {
                for width in [320.0, 402, 874, 820, 1366] {
                    let l = Self.opened(pad: pad, hardwareKeyboard: hw)
                    let shown = Self.keys(l.base) + Self.keys(l.rows(width: width).flatMap { $0 })
                    for k in Self.oldMoreKeys {
                        #expect(shown.filter { $0 == k }.count == 1, "\(k) once (pad \(pad), hw \(hw), width \(width))")
                    }
                    // The grid has no key the base row already has, and nothing else.
                    let grid = Self.keys(l.rows(width: width).flatMap { $0 })
                    #expect(Set(grid.map { $0.name ?? $0.character! }).count == grid.count)
                    #expect(grid.allSatisfy { Self.oldMoreKeys.contains($0) })
                }
            }
        }
    }

    @Test func iPadsBaseSymbolsAreNotRepeatedInTheGrid() {
        let l = Self.opened(pad: true)
        let grid = Self.keys(l.gridKeys)
        for c in ["|", "~", "/", "-", "`"] { #expect(!grid.contains(.character(c))) }
        #expect(grid.count == Self.oldMoreKeys.count - 5)
        #expect(Self.keys(Self.opened(pad: false).gridKeys) == Self.oldMoreKeys)
    }

    @Test func rowsFitTheWidthAndAreEven() {
        for (pad, width) in [(false, 320.0), (false, 402), (false, 874), (true, 744), (true, 1032), (true, 1366)] {
            let l = Self.opened(pad: pad)
            let rows = l.rows(width: width)
            let cols = l.columns(width: width)
            let perRow = rows[0].count
            #expect(rows.allSatisfy { $0.count <= cols }, "every row fits \(width)")
            #expect(rows.dropLast().allSatisfy { $0.count == perRow }, "rows as long as the first")
            #expect(rows.last!.count <= perRow && rows.last!.count > 0)
            // The fewest rows that fit.
            #expect(rows.count == (l.gridKeys.count + cols - 1) / cols)
            // Keys at their narrowest still fit across.
            let needed = Double(perRow) * l.minKeyWidth + Double(perRow - 1) * Layout.spacing + 2 * Layout.inset
            #expect(needed <= width)
            #expect(l.gridHeight(width: width) == Double(rows.count) * (l.keyHeight + Layout.spacing))
        }
    }

    @Test func aWiderBarHasFewerRows() {
        let l = Self.opened(pad: false)
        // iPhone portrait (402 pt): 9 fit, 30 keys in 4 rows of 8; landscape: 2 rows.
        #expect(l.columns(width: 402) == 9)
        #expect(l.rows(width: 402).map(\.count) == [8, 8, 8, 6])
        #expect(l.rows(width: 756).count == 2)
        #expect(l.rows(width: 402).count > l.rows(width: 756).count)
    }

    @Test func aHardwareKeyboardLeavesEscInTheRow() {
        let l = Layout(pad: false, hardwareKeyboard: true)
        #expect(Self.keys(l.base) == [TerminalKeys.Key.named("Esc")!])
    }

    /// A key of the grid is the same key the old ••• row sent: the surface
    /// encodes it as before, with the sticky modifiers.
    @Test func gridKeysSendWhatTheOldRowSent() {
        let l = Self.opened(pad: false)
        let grid = l.rows(width: 402).flatMap { $0 }
        #expect(Self.keys(grid) == Self.oldMoreKeys)
        let f5 = Self.keys(grid).first { $0.name == "F5" }!
        #expect(f5.macKeyCode == 96)
        let ctrlF5 = TerminalKeys.semanticEvent(f5, [.control])
        #expect(ctrlF5.name == "F5" && ctrlF5.modifiers == 2 && ctrlF5.physicalKey == 96)
        let pipe = Self.keys(grid).first { $0.character == "|" }!
        #expect(pipe == TerminalKeys.Key.character("|") && pipe.macKeyCode == 42)
        // A latched ⌃ goes with the next grid key and releases.
        var bar = TerminalKeyBarState()
        bar.tap(.control)
        #expect(bar.consume() == [.control] && bar.active.isEmpty)
        // Grid keys do not repeat; the base row's arrows do.
        #expect(grid.allSatisfy { if case let .key(_, _, r) = $0 { return !r } else { return false } })
        #expect(l.base.contains { if case let .key(_, k, r) = $0 { return k.name == "Up" && r } else { return false } })
    }
}

/// A grid key's label is one line ("home", not "ho/me"): the grid picks one
/// font size at which every label fits its key, never below the floor.
@Suite("Terminal key bar grid labels")
struct TerminalKeyBarLabelTests {
    typealias Layout = TerminalKeyBarLayout

    /// The label's width at `size`, the system font's medium weight as the view draws it.
    static func measure(_ title: String, _ size: Double) -> Double {
        Double(ceil((title as NSString).size(withAttributes: [.font: PlatformFont.systemFont(ofSize: size, weight: .medium)]).width))
    }

    static func titles(_ l: Layout) -> [String] {
        l.gridKeys.compactMap { if case let .key(t, _, _) = $0 { return t } else { return nil } }
    }

    @Test func everyGridLabelFitsItsKeyOnOneLine() {
        for (pad, width) in [(false, 320.0), (false, 375), (false, 402), (false, 440), (false, 874), (true, 744), (true, 1366)] {
            var l = Layout(pad: pad)
            l.toggleMore()
            let size = l.gridLabelFontSize(width: width, measure: Self.measure)
            let room = l.gridKeyWidth(width: width) - 2 * Layout.labelInset
            #expect(size >= Layout.minLabelFontSize && size <= Layout.labelFontSize)
            for t in Self.titles(l) {
                #expect(Self.measure(t, size) <= room, "\(t) at \(size) pt in \(room) pt (pad \(pad), width \(width))")
            }
        }
    }

    /// The narrowest a grid key can be still holds every label at the floor size.
    @Test func theNarrowestKeyHoldsEveryLabelAtTheFloor() {
        for pad in [false, true] {
            let l = Layout(pad: pad)
            for t in Self.titles(l) {
                #expect(Self.measure(t, Layout.minLabelFontSize) <= l.minKeyWidth - 2 * Layout.labelInset, "\(t)")
            }
        }
    }

    /// The iPhone 17 Pro's 402 pt: keys of 43.5 pt, "pgup" the widest label.
    @Test func aKeyIsAsWideAsItsShareOfTheRow() {
        var l = Layout(pad: false)
        l.toggleMore()
        #expect(l.gridKeyWidth(width: 402) == 43.5)
        // A measure where nothing fits keeps the floor; where all fit, the full size.
        #expect(l.gridLabelFontSize(width: 402, measure: { _, _ in 1000 }) == Layout.minLabelFontSize)
        #expect(l.gridLabelFontSize(width: 402, measure: { _, _ in 1 }) == Layout.labelFontSize)
    }
}
