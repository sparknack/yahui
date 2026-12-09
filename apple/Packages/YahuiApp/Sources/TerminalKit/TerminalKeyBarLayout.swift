import Foundation

/// What the terminal key bar shows (design: Input › Terminal keys), apart
/// from drawing it: the base row above the keyboard, the two keys fixed at
/// its trailing end (••• and hide keyboard), and the grid of more keys that
/// ••• opens above the row. Platform-neutral so it is tested anywhere; the
/// UIKit view (`TerminalKeyBarView`) draws exactly this.
public struct TerminalKeyBarLayout: Equatable, Sendable {
    /// One item of the base row or the grid.
    public enum Item: Equatable, Sendable {
        /// A key: its title, the key it sends, whether it repeats while held.
        case key(String, TerminalKeys.Key, repeats: Bool)
        /// A sticky modifier.
        case mod(TerminalKeys.Mods)
        /// A thin rule between groups of the base row.
        case separator
    }

    /// The keys fixed at the base row's trailing end, outside its sideways
    /// scrolling: always visible, whether the grid is open or not.
    public enum Fixed: Equatable, Sendable { case more, hideKeyboard }

    public var pad: Bool
    public var hardwareKeyboard: Bool
    /// Whether ••• opened the grid above the base row.
    public private(set) var expanded = false

    public init(pad: Bool, hardwareKeyboard: Bool = false) {
        self.pad = pad
        self.hardwareKeyboard = hardwareKeyboard
    }

    /// ••• opens the grid; again closes it. Keys pressed in the grid leave it open.
    public mutating func toggleMore() { expanded.toggle() }

    /// The keyboard went away: the next time it comes back, the grid is closed.
    public mutating func keyboardHidden() { expanded = false }

    // MARK: Keys

    static func key(_ title: String, _ name: String, repeats: Bool = false) -> Item {
        .key(title, .named(name)!, repeats: repeats)
    }

    static func char(_ c: String) -> Item { .key(c, .character(c), repeats: false) }

    static let arrows: [Item] = [("←", "Left"), ("↓", "Down"), ("↑", "Up"), ("→", "Right")]
        .map { TerminalKeyBarLayout.key($0.0, $0.1, repeats: true) }

    /// The iPad's base row has room for these symbols.
    static let padSymbols = ["|", "~", "/", "-", "`"]

    /// Every key the grid can hold, in order: symbols, F1–F12, navigation.
    public static let moreKeys: [Item] = {
        typealias L = TerminalKeyBarLayout
        let symbols = ["|", "~", "/", "\\", "-", "_", "`", "{", "}", "[", "]", "$"].map { L.char($0) }
        let functions = (1...12).map { L.key("F\($0)", "F\($0)") }
        let navigation = [L.key("home", "Home"), L.key("end", "End"), L.key("pgup", "PageUp"),
                          L.key("pgdn", "PageDown"), L.key("del", "Delete"), L.key("ins", "Insert")]
        return symbols + functions + navigation
    }()

    /// The base row (it scrolls sideways when it does not fit; the fixed
    /// keys follow it). iPhone: esc ⇥ | ⌃ ⌥ ⌘ ⇧ | ← ↓ ↑ →; iPad adds
    /// | ~ / - `; with a hardware keyboard only esc.
    public var base: [Item] {
        if hardwareKeyboard { return [Self.key("esc", "Esc")] }
        var r: [Item] = [Self.key("esc", "Esc"), Self.key("⇥", "Tab"), .separator]
        r += TerminalKeyBarState.order.map { Item.mod($0) }
        r.append(.separator)
        if pad {
            r += Self.padSymbols.map { Self.char($0) }
            r.append(.separator)
        }
        r += Self.arrows
        return r
    }

    /// The trailing keys: ••• then hide keyboard, the last key of the row.
    public static let fixed: [Fixed] = [.more, .hideKeyboard]

    /// The grid's keys: the more keys the base row does not already have.
    public var gridKeys: [Item] {
        let shown = base
        return Self.moreKeys.filter { !shown.contains($0) }
    }

    // MARK: Grid geometry

    /// The narrowest key and the gaps (points), as the view draws them.
    public var minKeyWidth: Double { pad ? 52 : 38 }
    public var keyHeight: Double { pad ? 40 : 36 }
    public static let spacing: Double = 6
    public static let inset: Double = 6
    /// The base row's height.
    public static let rowHeight: Double = 48

    /// How many keys fit across `width` (the bar's width inside the safe area).
    public func columns(width: Double) -> Int {
        let n = Int(((width - 2 * Self.inset + Self.spacing) / (minKeyWidth + Self.spacing)).rounded(.down))
        return max(1, n)
    }

    /// The grid's rows for `width`: the grid keys in order, in the fewest
    /// rows that fit, every row as long as the first except a shorter last
    /// one. Empty when the grid is closed.
    public func rows(width: Double) -> [[Item]] {
        expanded ? gridRows(width: width) : []
    }

    /// The grid's rows for `width`, open or closed.
    private func gridRows(width: Double) -> [[Item]] {
        let keys = gridKeys
        guard !keys.isEmpty else { return [] }
        let fit = columns(width: width)
        let rowCount = (keys.count + fit - 1) / fit
        let perRow = (keys.count + rowCount - 1) / rowCount
        return stride(from: 0, to: keys.count, by: perRow).map { Array(keys[$0..<min($0 + perRow, keys.count)]) }
    }

    /// Keys per grid row at `width` (the last row may have fewer).
    public func gridColumns(width: Double) -> Int { rows(width: width).first?.count ?? 0 }

    /// The grid's height above the base row (0 when closed): a gap above
    /// each row; the base row's own margin is the gap under the last.
    public func gridHeight(width: Double) -> Double {
        Double(rows(width: width).count) * (keyHeight + Self.spacing)
    }

    // MARK: Grid labels

    /// A grid key's label is one line: this size, or smaller so that every
    /// grid label fits its key (all of them the same size), never below
    /// `minLabelFontSize`.
    public static let labelFontSize: Double = 15
    public static let minLabelFontSize: Double = 11
    /// The room between a grid key's label and its sides.
    public static let labelInset: Double = 4

    /// The width of a grid key at `width`: every row's keys share the row's
    /// width as the first row does (a shorter last row keeps its columns).
    public func gridKeyWidth(width: Double) -> Double {
        let n = Double(max(1, gridRows(width: width).first?.count ?? 1))
        return (width - 2 * Self.inset - (n - 1) * Self.spacing) / n
    }

    /// The grid labels' font size at `width`: the largest size, in half
    /// points from `labelFontSize` down to `minLabelFontSize`, at which every
    /// grid label fits on one line inside its key. `measure(title, size)` is
    /// the label's width in points at that font size.
    public func gridLabelFontSize(width: Double, measure: (String, Double) -> Double) -> Double {
        let room = gridKeyWidth(width: width) - 2 * Self.labelInset
        let titles = gridKeys.compactMap { item -> String? in
            if case let .key(title, _, _) = item { return title } else { return nil }
        }
        var size = Self.labelFontSize
        while size > Self.minLabelFontSize, titles.contains(where: { measure($0, size) > room }) { size -= 0.5 }
        return size
    }

    /// The whole bar's height: the grid and the base row.
    public func height(width: Double) -> Double { gridHeight(width: width) + Self.rowHeight }
}
