/// A link Ghostty finds at a point of a terminal view (`link(at:)` of the
/// surface views): an OSC 8 hyperlink, or a URL or path matched in the drawn
/// text. The text comes from the program and is untrusted.
public struct TerminalLinkHit: Equatable, Sendable {
    /// OSC 8: the URI. Otherwise the matched text as drawn (a path as
    /// written, with its `:line[:col]`).
    public var text: String
    /// An OSC 8 hyperlink; false: a match of the drawn text.
    public var osc8: Bool
    /// The link's first and last cell in the viewport, both included, in
    /// reading order (a link continuing past the viewport ends at its edge).
    public var start: ViewportCell
    public var end: ViewportCell

    public init(text: String, osc8: Bool, start: ViewportCell, end: ViewportCell) {
        self.text = text; self.osc8 = osc8; self.start = start; self.end = end
    }
}
