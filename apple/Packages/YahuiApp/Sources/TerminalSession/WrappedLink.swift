import AppState
import Foundation

/// What a surface shows (rendered views): the grid the server pinned and the facts of the frame
/// fed last, i.e. where the cells of a link found on it stand in the terminal. A session reads
/// them to find the rest of a wrapped link (`TabTerminalSession.resolveLink`), and the cells drawn
/// under a link to see whether they changed between showing it and acting on it.
@MainActor public protocol TerminalFrameSource: AnyObject {
    var grid: (cols: Int, rows: Int)? { get }
    var frameFacts: TerminalFrameFacts? { get }
    /// The text drawn from `start` to `end` (viewport cells, both included, in reading order) as a
    /// selection reads it; nil when nothing is drawn.
    func drawnText(from start: ViewportCell, to end: ViewportCell) -> String?
}

/// A plain link (a URL or path matched in the drawn text) that the terminal wrapped onto the rows
/// around the one it was matched on. A rendered frame carries no wrap flags, so the view matches a
/// long URL on each row by itself; the terminal knows its own lines, and
/// `terminal.view.read_selection` returns them with the wraps joined. An OSC 8 link carries its
/// whole URI in every cell, and a stream view's emulator parsed the wraps itself: neither needs this.
///
/// The text found is never longer than the terminal's own line: whenever anything is in doubt (a
/// read refused or late, the frame moved, the lines read no longer hold the hit, the whole link would
/// be longer than a link may be) the link is the hit's own text.
public enum WrappedLink {
    /// A link's text as joined around its hit: the hit's text with the link characters taken before
    /// it (`head`) and after it (`tail`) from the rows around; both empty when nothing was joined.
    public struct Joined: Equatable, Sendable {
        public var head: String
        public var link: String
        public var tail: String
        public var text: String { head + link + tail }

        public init(head: String = "", link: String, tail: String = "") {
            self.head = head; self.link = link; self.tail = tail
        }
    }

    /// The two reads around a hit, at the content revision of the frame it was found on.
    public struct Reads: Equatable, Sendable {
        /// From column 0 of the row `span` rows above the hit's first row (at most the terminal's
        /// first row) to the hit's last cell: its last line ends with the hit.
        public var before: TerminalSelectionRequest
        /// From the hit's first cell to the last column of the row `span` rows below the hit's last
        /// row (at most the frame's last row): its first line starts with the hit.
        public var after: TerminalSelectionRequest
    }

    /// Rows read above and below the hit: a link that goes on past them is cut there.
    public static let span = 8
    /// How long the two reads may take together; later, the link is the hit's text.
    public static let deadline: Duration = .seconds(1)

    /// The reads that may find the rest of `hit` on a `cols` × `rows` grid showing the frame
    /// `facts`; nil when there is nothing to find: an OSC 8 link, a hit that neither starts at
    /// column 0 nor ends at the last column, a frame without its `topRow`, or cells off the grid.
    public static func reads(_ hit: TerminalLinkHit, cols: Int, rows: Int, facts: TerminalFrameFacts) -> Reads? {
        guard !hit.osc8, let top = facts.topRow, cols > 0, rows > 0,
              hit.start.row >= 0, hit.start.col >= 0, hit.end.row < rows, hit.end.col < cols,
              hit.start.row < hit.end.row || (hit.start.row == hit.end.row && hit.start.col <= hit.end.col),
              hit.start.col == 0 || hit.end.col == cols - 1
        else { return nil }
        let first = top + UInt64(hit.start.row), last = top + UInt64(hit.end.row), span = UInt64(Self.span)
        return Reads(
            before: TerminalSelectionRequest(
                anchor: TerminalCellPoint(row: first >= span ? first - span : 0, col: 0),
                cursor: TerminalCellPoint(row: last, col: UInt16(clamping: hit.end.col)),
                contentRevision: facts.contentRevision),
            after: TerminalSelectionRequest(
                anchor: TerminalCellPoint(row: first, col: UInt16(clamping: hit.start.col)),
                cursor: TerminalCellPoint(row: min(top + UInt64(rows - 1), last + span), col: UInt16(clamping: cols - 1)),
                contentRevision: facts.contentRevision))
    }

    /// The link's text from the answers to `reads` (nil: refused or none), made at the frame
    /// `asked` while the surface now shows `shown`. The last line of `before` must end with the
    /// hit and the first line of `after` start with it. A hit at column 0 takes the link
    /// characters before it on its line (from the first URL scheme among them, if any; not when the
    /// hit starts with a scheme itself); a hit at the last column takes those after it, less a
    /// trailing `.`, `,` or `:`. Link characters are the drawn text's (`[\w\-.~:/?#@!$&*+,;=%]`);
    /// a scheme URL also keeps a bracketed word such as `(video_game)`, never an unbalanced bracket.
    /// Otherwise, when the frame moved, and when the whole would be longer than `LinkRules.maxLength`,
    /// the hit's text.
    public static func join(_ hit: TerminalLinkHit, cols: Int, asked: TerminalFrameFacts, shown: TerminalFrameFacts?,
                            before: String?, after: String?) -> Joined {
        let alone = Joined(link: hit.text)
        guard !hit.osc8, shown == asked, let before, let after else { return alone }
        let link = Array(hit.text.unicodeScalars)
        let lineBefore = lastLine(before), lineAfter = firstLine(after)
        guard !link.isEmpty, lineBefore.count >= link.count, lineBefore.suffix(link.count).elementsEqual(link),
              lineAfter.starts(with: link)
        else { return alone }
        var head: [Unicode.Scalar] = []
        if hit.start.col == 0, !startsWithScheme(link[...]) {
            let text = Array(lineBefore.dropLast(link.count))
            head = run(before: text, brackets: true)
            if !startsWithScheme(head[...]) { head = run(before: text, brackets: false) }
        }
        var tail: [Unicode.Scalar] = []
        if hit.end.col == cols - 1 {
            tail = run(after: Array(lineAfter.dropFirst(link.count)), brackets: startsWithScheme((head + link)[...]))
        }
        guard !head.isEmpty || !tail.isEmpty, head.count + link.count + tail.count <= LinkRules.maxLength else { return alone }
        return Joined(head: string(head), link: hit.text, tail: string(tail))
    }

    private static func string(_ scalars: [Unicode.Scalar]) -> String {
        var s = String.UnicodeScalarView()
        s.append(contentsOf: scalars)
        return String(s)
    }

    /// The text drawn under a link that was `joined` around `hit` (`read`: a surface's drawn text of viewport
    /// cells, `drawnText`): its hit's cells, and for a joined link the last of the characters drawn on the
    /// rows above the hit (as many as its `head` has; rows joined) and the first below it (as many as its
    /// `tail` has), up to `span` rows away. Read when the link was resolved and again when it is acted on: a
    /// change means the cells under the link changed between showing it and acting on it.
    public static func cells(_ joined: Joined, hit: TerminalLinkHit, cols: Int, rows: Int,
                             read: (ViewportCell, ViewportCell) -> String?) -> [String?] {
        /// The cells' text with the rows joined.
        func flat(_ from: ViewportCell, _ to: ViewportCell) -> [Unicode.Scalar]? {
            read(from, to).map { Array($0.unicodeScalars).filter { $0 != "\n" && $0 != "\r" } }
        }
        var out: [String?] = [read(hit.start, hit.end)]
        let head = joined.head.unicodeScalars.count, tail = joined.tail.unicodeScalars.count
        if head > 0 {
            let above = hit.start.row > 0
                ? flat(ViewportCell(col: 0, row: max(0, hit.start.row - span)), ViewportCell(col: cols - 1, row: hit.start.row - 1)) : []
            out.append(above.map { string(Array($0.suffix(head))) })
        }
        if tail > 0 {
            let below = hit.end.row + 1 < rows
                ? flat(ViewportCell(col: 0, row: hit.end.row + 1), ViewportCell(col: cols - 1, row: min(rows - 1, hit.end.row + span))) : []
            out.append(below.map { string(Array($0.prefix(tail))) })
        }
        return out
    }

    // MARK: - Lines and runs

    static func lastLine(_ text: String) -> [Unicode.Scalar] {
        let s = Array(text.unicodeScalars)
        return Array(s[(s.lastIndex(of: "\n").map { $0 + 1 } ?? 0)...])
    }

    static func firstLine(_ text: String) -> [Unicode.Scalar] {
        let s = Array(text.unicodeScalars)
        return Array(s[..<(s.firstIndex(of: "\n") ?? s.count)])
    }

    /// A word character (`\w`): a letter, a mark, a decimal digit or a connector such as `_`.
    static func isWord(_ s: Unicode.Scalar) -> Bool {
        switch s.properties.generalCategory {
        case .uppercaseLetter, .lowercaseLetter, .titlecaseLetter, .modifierLetter, .otherLetter,
             .nonspacingMark, .spacingMark, .enclosingMark, .decimalNumber, .connectorPunctuation: true
        default: false
        }
    }

    /// A character a URL or a path is matched over (`[\w\-.~:/?#@!$&*+,;=%]`).
    static func isLink(_ s: Unicode.Scalar) -> Bool {
        isWord(s) || "-.~:/?#@!$&*+,;=%".unicodeScalars.contains(s)
    }

    private static func isOpening(_ s: Unicode.Scalar) -> Bool { s == "(" || s == "[" }
    private static func isClosing(_ s: Unicode.Scalar) -> Bool { s == ")" || s == "]" }

    /// Whether `s` starts with a URL scheme: ASCII letters and `://`, or one of the schemes
    /// written without `//` (`mailto:`, `file:`, `tel:`, `news:`, `magnet:`, `ssh:`).
    static func startsWithScheme(_ s: ArraySlice<Unicode.Scalar>) -> Bool {
        var i = s.startIndex
        while i < s.endIndex, s[i].isASCII, s[i].properties.isAlphabetic { i += 1 }
        guard i > s.startIndex, i < s.endIndex, s[i] == ":" else { return false }
        if s[(i + 1)...].starts(with: "//".unicodeScalars) { return true }
        var name = String.UnicodeScalarView()
        name.append(contentsOf: s[s.startIndex..<i])
        return ["mailto", "file", "tel", "news", "magnet", "ssh"].contains(String(name).lowercased())
    }

    /// The link characters at the end of `text`, with the bracketed words between them when
    /// `brackets`; from the first URL scheme among them (a whole run of letters) when there is one.
    static func run(before text: [Unicode.Scalar], brackets: Bool) -> [Unicode.Scalar] {
        var i = text.count
        while true {
            while i > 0, isLink(text[i - 1]) { i -= 1 }
            guard brackets, i > 0, isClosing(text[i - 1]) else { break }
            var k = i - 1
            while k > 0, isWord(text[k - 1]) { k -= 1 }
            // A bracketed word follows link characters.
            guard k > 1, isOpening(text[k - 1]), isLink(text[k - 2]) else { break }
            i = k - 1
        }
        let found = Array(text[i...])
        let letter = { (s: Unicode.Scalar) in s.isASCII && s.properties.isAlphabetic }
        guard let scheme = found.indices.first(where: { j in
            (j == 0 || !letter(found[j - 1])) && startsWithScheme(found[j...])
        }) else { return found }
        return Array(found[scheme...])
    }

    /// The link characters at the start of `text`, with the bracketed words between them when
    /// `brackets`, less a trailing `.`, `,` or `:`.
    static func run(after text: [Unicode.Scalar], brackets: Bool) -> [Unicode.Scalar] {
        var i = 0
        while true {
            while i < text.count, isLink(text[i]) { i += 1 }
            guard brackets, i < text.count, isOpening(text[i]) else { break }
            var k = i + 1
            while k < text.count, isWord(text[k]) { k += 1 }
            guard k < text.count, isClosing(text[k]) else { break }
            i = k + 1
        }
        var found = Array(text[..<i])
        while let last = found.last, last == "." || last == "," || last == ":" { found.removeLast() }
        return found
    }

    // MARK: - Deadline

    /// `work`'s result, or nil when it has none within `limit` (it then finishes unseen).
    @MainActor static func within<T: Sendable>(_ limit: Duration, _ work: @escaping @MainActor @Sendable () async -> T) async -> T? {
        let once = Once<T>()
        return await withCheckedContinuation { c in
            once.continuation = c
            once.timer = Task { @MainActor in
                do { try await Task.sleep(for: limit) } catch { return }
                once.finish(nil)
            }
            Task { @MainActor in once.finish(await work()) }
        }
    }

    /// The first of the work and the timer to end answers.
    @MainActor private final class Once<T: Sendable> {
        var continuation: CheckedContinuation<T?, Never>?
        var timer: Task<Void, Never>?

        func finish(_ value: T?) {
            timer?.cancel()
            continuation?.resume(returning: value)
            continuation = nil
        }
    }
}
