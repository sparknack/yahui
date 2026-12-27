import AppState
import Foundation

/// Platform-independent GFM Markdown, LaTeX math, Mermaid, Herdr-address and path parser
/// for the ZeroKit Metal chat renderer.
public enum ZeroKitMarkdown {
    public enum InlineTarget: Equatable, Sendable {
        case link(url: String)
        /// Text shaped like a pane's address, as written: a link only while a pane has it.
        case herdr(address: String)
        /// A path written in inline code or prose (`MessagePaths.candidates`), as written with its `:line[:col]`
        /// suffix: a link only once its machine has said the file exists (`ZeroKitChatController.verifiedPath`).
        case path(link: String)
        case remoteImage(url: String, alt: String, host: String)

        /// Written text that is a link only once its far side confirms it (a pane's address, a path): drawn as the
        /// text around it, so becoming a link moves nothing.
        public var isWrittenReference: Bool {
            switch self {
            case .herdr, .path: return true
            case .link, .remoteImage: return false
            }
        }
    }

    /// One of a message's verified pictures and videos written as paths, drawn as a tile under it, or a video written
    /// as a Markdown image, drawn as a tile in the image's place (`Block.pathTiles`).
    public struct PathTile: Equatable, Hashable, Sendable {
        /// The link as written (with its suffix): what a tap opens.
        public var link: String
        /// The link without its `:line[:col]` suffix: the picture read for the tile.
        public var path: String
        public var isVideo: Bool
        /// The image's alt text for a tile in an image's place; empty for a written path.
        public var label: String
        public var name: String { (path as NSString).lastPathComponent }
        /// What the tile says: its label, else its file's name.
        public var title: String { label.isEmpty ? name : label }

        public init(link: String, isVideo: Bool, label: String = "") {
            self.link = link
            self.isVideo = isVideo
            self.label = label
            path = Self.withoutSuffix(link)
        }

        /// `link` without a trailing `:line` or `:line:col`.
        public static func withoutSuffix(_ link: String) -> String {
            var s = Substring(link)
            for _ in 0..<2 {
                guard let colon = s.lastIndex(of: ":"), colon > s.startIndex else { break }
                let tail = s[s.index(after: colon)...]
                guard !tail.isEmpty, tail.allSatisfy(\.isASCII), tail.allSatisfy(\.isNumber) else { break }
                s = s[..<colon]
            }
            return String(s)
        }
    }

    public struct InlineStyle: Equatable, Sendable {
        public var isBold: Bool
        public var isItalic: Bool
        public var isStrikethrough: Bool
        public var isCode: Bool
        public var target: InlineTarget?

        public init(
            isBold: Bool = false,
            isItalic: Bool = false,
            isStrikethrough: Bool = false,
            isCode: Bool = false,
            target: InlineTarget? = nil
        ) {
            self.isBold = isBold
            self.isItalic = isItalic
            self.isStrikethrough = isStrikethrough
            self.isCode = isCode
            self.target = target
        }

        public static let plain = InlineStyle()
    }

    public enum InlineNode: Equatable, Sendable {
        case text(String, InlineStyle)
        case inlineMath(tex: String, raw: String)
        case inlineLocalImage(path: String, alt: String)

        public var plainText: String {
            switch self {
            case .text(let s, _): return s
            case .inlineMath(_, let raw): return raw
            case .inlineLocalImage(let path, let alt): return alt.isEmpty ? (path as NSString).lastPathComponent : alt
            }
        }

        public var markdownText: String {
            switch self {
            case .text(let s, let style):
                var out = s
                if style.isCode {
                    let ticks = s.contains("`") ? "`` " : "`"
                    let close = s.contains("`") ? " ``" : "`"
                    out = "\(ticks)\(s)\(close)"
                } else {
                    if style.isStrikethrough { out = "~~\(out)~~" }
                    if style.isItalic { out = "*\(out)*" }
                    if style.isBold { out = "**\(out)**" }
                }
                if let target = style.target {
                    switch target {
                    case .link(let url):
                        if s != url { out = "[\(out)](\(url))" }
                    case .remoteImage(let url, let alt, _):
                        out = "![\(alt)](\(url))"
                    case .herdr(let addr):
                        if s != addr { out = addr }
                    case .path:
                        break
                    }
                }
                return out
            case .inlineMath(_, let raw):
                return raw
            case .inlineLocalImage(let path, let alt):
                return "![\(alt)](\(path))"
            }
        }
    }

    public enum TableAlignment: Equatable, Sendable {
        case leading, center, trailing
    }

    public enum TaskCheckState: Equatable, Sendable {
        case unchecked, checked
    }

    public enum ImageSource: Equatable, Hashable, Sendable {
        case contentRef(id: String, version: String, size: UInt64, mime: String?, name: String?)
        case localPath(path: String, mime: String?, name: String?)
        case remoteURL(url: String, host: String, alt: String)
    }

    public enum Block: Equatable, Sendable {
        case heading(level: Int, inlines: [InlineNode])
        case paragraph(inlines: [InlineNode])
        /// `column`: for each level up to the item's, the widest marker of that level in its list (digits as 0;
        /// empty for task items), so every item of a level puts its text at one edge (`listLayout`).
        case listItem(indent: Int, marker: String, task: TaskCheckState?, inlines: [InlineNode], column: [String])
        case quote(depth: Int, inlines: [InlineNode])
        case codeBlock(language: String?, lines: [String], isClosed: Bool)
        case mermaid(source: String)
        case mathBlock(tex: String)
        case table(headers: [[InlineNode]], alignments: [TableAlignment], rows: [[[InlineNode]]])
        case image(source: ImageSource, alt: String)
        /// A message's verified pictures and videos written as paths, as tiles under it (all of them: the drawing shows
        /// the first `ZeroKitChatController.pathTilesShown`, then "+N"), or the video an image names, in the image's
        /// place. Added by the chat, never parsed.
        case pathTiles([PathTile])
        case thematicBreak
        /// A message's text or pasted block held by reference: drawn as a card of its lines as far as they are read.
        case referenced(ZeroKitChatTimeline.ContentBody)

        public var plainText: String {
            switch self {
            case .heading(_, let inlines): return inlines.map(\.plainText).joined()
            case .paragraph(let inlines): return inlines.map(\.plainText).joined()
            case .listItem(_, let marker, let task, let inlines, _):
                let prefix = task.map { $0 == .checked ? "[x] " : "[ ] " } ?? "\(marker) "
                return prefix + inlines.map(\.plainText).joined()
            case .quote(let depth, let inlines):
                return String(repeating: "> ", count: max(1, depth)) + inlines.map(\.plainText).joined()
            case .codeBlock(_, let lines, _):
                return lines.joined(separator: "\n")
            case .referenced(let body):
                return body.preview ?? ""
            case .mermaid(let source):
                return source
            case .mathBlock(let tex):
                return "$$\n\(tex)\n$$"
            case .table(let headers, _, let rows):
                let h = headers.map { $0.map(\.plainText).joined() }.joined(separator: " | ")
                let r = rows.map { row in row.map { $0.map(\.plainText).joined() }.joined(separator: " | ") }
                return ([h] + r).joined(separator: "\n")
            case .image(let source, let alt):
                switch source {
                case .localPath(let p, _, _): return alt.isEmpty ? p : alt
                case .remoteURL(let u, _, _): return alt.isEmpty ? u : alt
                case .contentRef(_, _, _, _, let name): return alt.isEmpty ? (name ?? "Image") : alt
                }
            case .pathTiles:
                return ""
            case .thematicBreak:
                return "---"
            }
        }

        /// The Markdown a text block writes before its text: a heading's `#`s, a quote's `> `s, a list item's indent
        /// and marker; empty for a paragraph and for blocks that are not text. A bullet is drawn as "•" but written
        /// as "-"; an ordered item keeps its number. A nested item is indented by the width of each parent level's
        /// marker and its space, so it stays nested under an ordered parent too.
        public var markdownLead: String {
            switch self {
            case .heading(let level, _):
                return String(repeating: "#", count: max(1, min(6, level))) + " "
            case .quote(let depth, _):
                return String(repeating: "> ", count: max(1, depth))
            case .listItem(let indent, let marker, let task, _, let column):
                let pad = (0..<max(0, indent)).map { level in
                    let width = level < column.count && !column[level].isEmpty ? (column[level] as NSString).length + 1 : 2
                    return String(repeating: " ", count: width)
                }.joined()
                let written = task.map { $0 == .checked ? "- [x] " : "- [ ] " } ?? (marker.first?.isNumber == true ? "\(marker) " : "- ")
                return pad + written
            default:
                return ""
            }
        }

        public var markdownText: String {
            switch self {
            case .heading(_, let inlines), .paragraph(let inlines), .listItem(_, _, _, let inlines, _), .quote(_, let inlines):
                return markdownLead + inlines.map(\.markdownText).joined()
            case .codeBlock(let language, let lines, _):
                let fence = lines.contains(where: { $0.contains("```") }) ? "````" : "```"
                return "\(fence)\(language ?? "")\n" + lines.joined(separator: "\n") + "\n\(fence)"
            case .referenced(let body):
                return "```\n\(body.preview ?? "")\n```"
            case .mermaid(let source):
                return "```mermaid\n\(source)\n```"
            case .mathBlock(let tex):
                return "$$\n\(tex)\n$$"
            case .table(let headers, let alignments, let rows):
                let escCell: ([InlineNode]) -> String = { nodes in
                    nodes.map(\.markdownText).joined().replacingOccurrences(of: "|", with: "\\|")
                }
                let headerLine = "| " + headers.map(escCell).joined(separator: " | ") + " |"
                let sepLine = "| " + headers.indices.map { i in
                    switch i < alignments.count ? alignments[i] : .leading {
                    case .leading: return ":---"
                    case .center: return ":---:"
                    case .trailing: return "---:"
                    }
                }.joined(separator: " | ") + " |"
                let bodyLines = rows.map { row in
                    "| " + headers.indices.map { i in
                        i < row.count ? escCell(row[i]) : ""
                    }.joined(separator: " | ") + " |"
                }
                return ([headerLine, sepLine] + bodyLines).joined(separator: "\n")
            case .image(let source, let alt):
                switch source {
                case .localPath(let p, _, _): return "![\(alt)](\(p))"
                case .remoteURL(let u, _, _): return "![\(alt)](\(u))"
                case .contentRef(_, _, _, _, let name): return "![\(alt.isEmpty ? (name ?? "image") : alt)]()"
                }
            case .pathTiles:
                return ""
            case .thematicBreak:
                return "---"
            }
        }
    }

    // MARK: - Selectable Text

    /// The text a reader can select in a run of blocks, exactly as plain copy returns it: blocks joined by a
    /// newline, the cells of a table row by a tab and its rows by a newline. List markers, quote bars and
    /// images are drawn but are not text, so they are not part of it. Every drawn selectable line maps to a
    /// range of `text`, so a selection's `(utf16Offset)` bounds index this string directly.
    public struct SelectionText: Sendable {
        public struct Piece: Sendable {
            public let block: Block
            /// The block's range in `text` (empty for blocks with no text).
            public let range: NSRange
            /// Tables only: per row (header first), the range of each cell in `text`.
            public let cellRanges: [[NSRange]]
        }

        public let text: String
        /// One piece per block, in block order.
        public let pieces: [Piece]

        public init(blocks: [Block]) {
            var out = ""
            var len = 0
            var pieces: [Piece] = []
            pieces.reserveCapacity(blocks.count)
            func append(_ s: String) {
                out += s
                len += (s as NSString).length
            }
            for block in blocks {
                let cells: [[String]]?
                let body: String
                switch block {
                case .heading(_, let inlines), .paragraph(let inlines), .listItem(_, _, _, let inlines, _), .quote(_, let inlines):
                    body = inlines.map(\.plainText).joined()
                    cells = nil
                case .codeBlock(_, let lines, _):
                    body = lines.joined(separator: "\n")
                    cells = nil
                case .referenced(let b):
                    body = b.preview ?? ""
                    cells = nil
                case .mermaid(let source):
                    body = source
                    cells = nil
                case .mathBlock(let tex):
                    body = "$$\(tex)$$"
                    cells = nil
                case .table(let headers, _, let rows):
                    let all = ([headers] + rows).map { row in row.map { $0.map(\.plainText).joined() } }
                    cells = all
                    body = all.map { $0.joined(separator: "\t") }.joined(separator: "\n")
                case .image, .pathTiles, .thematicBreak:
                    body = ""
                    cells = nil
                }
                guard !body.isEmpty else {
                    pieces.append(Piece(block: block, range: NSRange(location: len, length: 0), cellRanges: []))
                    continue
                }
                if len > 0 { append("\n") }
                let start = len
                var cellRanges: [[NSRange]] = []
                if let cells {
                    var pos = start
                    for (r, row) in cells.enumerated() {
                        if r > 0 { pos += 1 }
                        var rowRanges: [NSRange] = []
                        for (c, cell) in row.enumerated() {
                            if c > 0 { pos += 1 }
                            let cl = (cell as NSString).length
                            rowRanges.append(NSRange(location: pos, length: cl))
                            pos += cl
                        }
                        cellRanges.append(rowRanges)
                    }
                }
                append(body)
                pieces.append(Piece(block: block, range: NSRange(location: start, length: len - start), cellRanges: cellRanges))
            }
            self.text = out
            self.pieces = pieces
        }

        /// Markdown for the part of `text` in `selection`: a block held whole gives its Markdown; part of a
        /// text block gives that text with its inline marks; whole rows of a table give a table of those rows;
        /// any other part of a table gives the cell texts (tab and newline separated). A block the selection
        /// starts or ends in while reaching past it keeps its form: a heading, quote or list item gets its lead
        /// (`markdownLead`), part of a code block or diagram source its fence. Inside one block the part is
        /// inline text, so a word copied from a heading or a list item pastes as a word. `beyondText`: the
        /// selection goes on outside `text` (into other rows), so no block holds all of it.
        public func markdown(in selection: NSRange, beyondText: Bool) -> String {
            let ns = text as NSString
            let selLo = max(0, selection.location)
            let selHi = min(ns.length, NSMaxRange(selection))
            var out = ""
            var previous: Block?
            for piece in pieces where piece.range.length > 0 {
                let lo = max(selLo, piece.range.location)
                let hi = min(selHi, NSMaxRange(piece.range))
                guard hi > lo else { continue }
                let part: String
                if lo == piece.range.location && hi == NSMaxRange(piece.range) {
                    part = piece.block.markdownText
                } else {
                    let local = NSRange(location: lo - piece.range.location, length: hi - lo)
                    let reachesPast = beyondText || selLo < piece.range.location || selHi > NSMaxRange(piece.range)
                    let sub = ns.substring(with: NSRange(location: lo, length: hi - lo))
                    switch piece.block {
                    case .heading(_, let inlines), .paragraph(let inlines), .listItem(_, _, _, let inlines, _), .quote(_, let inlines):
                        part = (reachesPast ? piece.block.markdownLead : "") + Self.markdown(of: inlines, in: local)
                    case .codeBlock(let language, _, _) where reachesPast:
                        part = Block.codeBlock(language: language, lines: sub.components(separatedBy: "\n"), isClosed: true).markdownText
                    case .mermaid where reachesPast:
                        part = Block.mermaid(source: sub).markdownText
                    case .table(let headers, let alignments, let rows):
                        part = Self.tableMarkdown(rows: [headers] + rows, alignments: alignments, cellRanges: piece.cellRanges,
                                                  lo: lo, hi: hi) ?? sub
                    default:
                        part = sub
                    }
                }
                if let previous {
                    if case .listItem = previous, case .listItem = piece.block {
                        out += "\n"
                    } else {
                        out += "\n\n"
                    }
                }
                out += part
                previous = piece.block
            }
            return out
        }

        static func markdown(of nodes: [InlineNode], in local: NSRange) -> String {
            var out = ""
            var pos = 0
            for node in nodes {
                let plain = node.plainText as NSString
                let a = max(local.location, pos)
                let b = min(NSMaxRange(local), pos + plain.length)
                defer { pos += plain.length }
                guard b > a else { continue }
                if a == pos && b == pos + plain.length {
                    out += node.markdownText
                    continue
                }
                let sub = plain.substring(with: NSRange(location: a - pos, length: b - a))
                if case .text(_, let style) = node {
                    if case .herdr? = style.target {
                        out += sub
                    } else {
                        out += marked(sub, style: style)
                    }
                } else {
                    out += sub
                }
            }
            return out
        }

        /// Wraps a run's text in its marks, keeping surrounding spaces outside them.
        private static func marked(_ s: String, style: InlineStyle) -> String {
            let core = s.trimmingCharacters(in: .whitespaces)
            guard !core.isEmpty else { return s }
            let lead = String(s.prefix(while: { $0 == " " || $0 == "\t" }))
            let trail = String(s.reversed().prefix(while: { $0 == " " || $0 == "\t" }).reversed())
            return lead + InlineNode.text(core, style).markdownText + trail
        }

        /// A table of the selected rows when the selection holds whole rows (the first selected row heads it), else nil.
        private static func tableMarkdown(rows: [[[InlineNode]]], alignments: [TableAlignment], cellRanges: [[NSRange]],
                                          lo: Int, hi: Int) -> String? {
            let rowSpans = cellRanges.map { r -> NSRange in
                guard let first = r.first, let last = r.last else { return NSRange(location: 0, length: 0) }
                return NSRange(location: first.location, length: NSMaxRange(last) - first.location)
            }
            guard let r0 = rowSpans.firstIndex(where: { NSMaxRange($0) > lo }),
                  let r1 = rowSpans.lastIndex(where: { $0.location < hi }),
                  r0 <= r1, lo <= rowSpans[r0].location, hi >= NSMaxRange(rowSpans[r1]), r0 < rows.count, r1 < rows.count else {
                return nil
            }
            let columns = rows[0].count
            let picked = Array(rows[r0...r1])
            let head = picked[0]
            return Block.table(headers: head, alignments: Array(alignments.prefix(columns)), rows: Array(picked.dropFirst())).markdownText
        }
    }

    // MARK: - Link & Herdr Helpers

    /// What may be a pane's address, by a loose shape: Herdr's two to four `:`-separated parts whose last two start
    /// with `t` and `p` (`machine-a:w1:t2:p3`, `w1:t2:p3`, `t2:p3`); herdr-core's `machine/` and a terminal ID
    /// (`machine-a/t2w`), or the ID alone (`t2w`: `t`, a digit, letters and digits). A candidate is a link only
    /// while a pane has it (`ZeroKitChatController.herdrAddressNamesAPane`); the shape alone decides nothing else.
    private static let herdrPattern = #"(?:(?:(?:[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?:)?[A-Za-z0-9]+:)?t[A-Za-z0-9]+:p[A-Za-z0-9]+|(?:[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?/)?t[0-9][A-Za-z0-9]*)"#
    private static let herdrWholeRegex = try! NSRegularExpression(pattern: "^\(herdrPattern)$")
    private static let herdrInlineRegex = try! NSRegularExpression(
        pattern: #"(?<![A-Za-z0-9_.:/@\\~-])"# + herdrPattern + #"(?![A-Za-z0-9_:/@\\~-]|\.[A-Za-z0-9_])"#
    )
    private static let bareURLRegex = try! NSRegularExpression(pattern: #"\b(?:https?://|file:///?)[^\s<>"'`]+"#, options: [.caseInsensitive])

    public enum ClassifiedLink: Equatable, Sendable {
        case web(url: String, host: String)
        case local(url: String, path: String)
    }

    public static func classifyLink(_ rawHref: String) -> ClassifiedLink? {
        let href = rawHref.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !href.isEmpty, !href.hasPrefix("#") else { return nil }
        let lower = href.lowercased()
        if lower.hasPrefix("http://") || lower.hasPrefix("https://") || lower.hasPrefix("mailto:") {
            let host = URL(string: href)?.host ?? ""
            return .web(url: href, host: host)
        }
        if lower.hasPrefix("file:") {
            guard let url = URL(string: href) else { return nil }
            return .local(url: href, path: url.path)
        }
        if let colon = href.firstIndex(of: ":"), colon > href.startIndex {
            let scheme = String(href[..<colon])
            let validScheme = scheme.unicodeScalars.first.map { CharacterSet.letters.contains($0) } == true
                && scheme.unicodeScalars.allSatisfy { CharacterSet.alphanumerics.contains($0) || $0 == "+" || $0 == "." || $0 == "-" }
            if validScheme { return nil }
        }
        let decoded = href.removingPercentEncoding ?? href
        return .local(url: href, path: decoded)
    }

    /// `s` is shaped like a pane's address (a candidate, not yet a link).
    public static func isHerdrAddress(_ s: String) -> Bool {
        let ns = s as NSString
        return herdrWholeRegex.firstMatch(in: s, range: NSRange(location: 0, length: ns.length)) != nil
    }

    public static func linkifyPlainText(_ text: String, allowHerdr: Bool = true) -> [InlineNode] {
        var nodes: [InlineNode] = []
        let ns = text as NSString
        let matches = bareURLRegex.matches(in: text, range: NSRange(location: 0, length: ns.length))
        var cursor = 0
        for m in matches {
            if m.range.location > cursor {
                let prefix = ns.substring(with: NSRange(location: cursor, length: m.range.location - cursor))
                nodes.append(contentsOf: splitHerdrInPlain(prefix, style: .plain, allowHerdr: allowHerdr))
            }
            var rawUrl = ns.substring(with: m.range)
            while let last = rawUrl.last {
                if ".,;:!?'".contains(last) {
                    rawUrl.removeLast()
                } else if last == ")" {
                    let opens = rawUrl.filter { $0 == "(" }.count
                    let closes = rawUrl.filter { $0 == ")" }.count
                    if closes > opens { rawUrl.removeLast() } else { break }
                } else {
                    break
                }
            }
            if let cls = classifyLink(rawUrl) {
                let targetUrl: String = switch cls {
                case .web(let u, _): u
                case .local(let u, _): u
                }
                nodes.append(.text(rawUrl, InlineStyle(target: .link(url: targetUrl))))
            } else {
                nodes.append(.text(rawUrl, .plain))
            }
            cursor = m.range.location + (rawUrl as NSString).length
        }
        if cursor < ns.length {
            let tail = ns.substring(from: cursor)
            nodes.append(contentsOf: splitHerdrInPlain(tail, style: .plain, allowHerdr: allowHerdr))
        }
        return nodes.isEmpty ? [.text(text, .plain)] : mergeAdjacentText(nodes)
    }

    // MARK: - Block Parser

    /// `hardBreaks`: a line break inside a paragraph, a list item or a quote is kept as a line break (`"\n"` in the
    /// text, which starts a line where it is drawn), else it joins the lines with a space.
    public static func parse(_ source: String, allowHerdr: Bool = true, hardBreaks: Bool = false) -> [Block] {
        let lineJoin = hardBreaks ? "\n" : " "
        let lines = source.replacingOccurrences(of: "\r\n", with: "\n").components(separatedBy: "\n")
        var blocks: [Block] = []
        var i = 0

        func isBlank(_ idx: Int) -> Bool {
            lines[idx].trimmingCharacters(in: .whitespaces).isEmpty
        }

        while i < lines.count {
            let line = lines[i]
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            if trimmed.isEmpty {
                i += 1
                continue
            }

            // 1. Fenced code block (``` or ~~~)
            if let (fenceChar, fenceCount, lang) = parseFenceOpen(trimmed) {
                var codeLines: [String] = []
                i += 1
                var closed = false
                while i < lines.count {
                    let cur = lines[i].trimmingCharacters(in: .whitespaces)
                    if isFenceClose(cur, char: fenceChar, minCount: fenceCount) {
                        closed = true
                        i += 1
                        break
                    }
                    codeLines.append(lines[i])
                    i += 1
                }
                let normalizedLang = lang?.isEmpty == true ? nil : lang
                if closed, normalizedLang?.lowercased() == "mermaid" {
                    blocks.append(.mermaid(source: codeLines.joined(separator: "\n")))
                } else {
                    blocks.append(.codeBlock(language: normalizedLang, lines: codeLines, isClosed: closed))
                }
                continue
            }

            // 2. Display math block: $$ ... $$ or \[ ... \]
            if let (mathTex, nextIdx) = parseMathBlock(lines: lines, start: i) {
                blocks.append(.mathBlock(tex: mathTex))
                i = nextIdx
                continue
            }

            // 3. ATX Heading (# ... ######)
            if let (level, headingText) = parseATXHeading(trimmed) {
                blocks.append(.heading(level: level, inlines: parseInline(headingText, allowHerdr: allowHerdr)))
                i += 1
                continue
            }

            // 4. Thematic break (---, ***, ___)
            if isThematicBreak(trimmed) {
                blocks.append(.thematicBreak)
                i += 1
                continue
            }

            // 5. GFM Pipe Table (header row + separator row)
            if i + 1 < lines.count,
               let alignments = parseTableSeparator(lines[i + 1]),
               let headerCells = splitTableRow(lines[i]),
               headerCells.count == alignments.count {
                let headers = headerCells.map { parseInline($0, allowHerdr: allowHerdr) }
                i += 2
                var rows: [[[InlineNode]]] = []
                while i < lines.count && !isBlank(i) {
                    let rowTrim = lines[i].trimmingCharacters(in: .whitespaces)
                    if !rowTrim.contains("|") { break }
                    if let cells = splitTableRow(lines[i]) {
                        var padded = cells.prefix(alignments.count).map { parseInline($0, allowHerdr: allowHerdr) }
                        while padded.count < alignments.count { padded.append([]) }
                        rows.append(padded)
                        i += 1
                    } else {
                        break
                    }
                }
                blocks.append(.table(headers: headers, alignments: alignments, rows: rows))
                continue
            }

            // 6. Blockquote (> ...)
            if trimmed.hasPrefix(">") {
                var quoteLines: [(depth: Int, text: String)] = []
                while i < lines.count {
                    let qt = lines[i].trimmingCharacters(in: .whitespaces)
                    guard qt.hasPrefix(">") else { break }
                    quoteLines.append(parseQuoteLine(qt))
                    i += 1
                }
                var grouped: [(depth: Int, parts: [String])] = []
                for ql in quoteLines {
                    if ql.text.isEmpty {
                        if let last = grouped.last, !last.parts.isEmpty {
                            grouped.append((ql.depth, []))
                        }
                        continue
                    }
                    if let lastIdx = grouped.indices.last, grouped[lastIdx].depth == ql.depth, !grouped[lastIdx].parts.isEmpty {
                        grouped[lastIdx].parts.append(ql.text)
                    } else {
                        grouped.append((ql.depth, [ql.text]))
                    }
                }
                for g in grouped where !g.parts.isEmpty {
                    let joined = g.parts.joined(separator: lineJoin)
                    blocks.append(.quote(depth: g.depth, inlines: parseInline(joined, allowHerdr: allowHerdr)))
                }
                continue
            }

            // 7. Unordered / Ordered / Task List Items
            if let firstItem = parseListStart(lines[i]) {
                var itemText = firstItem.text
                i += 1
                while i < lines.count && !isBlank(i) {
                    let nextTrim = lines[i].trimmingCharacters(in: .whitespaces)
                    if parseListStart(lines[i]) != nil || parseATXHeading(nextTrim) != nil ||
                        parseFenceOpen(nextTrim) != nil || nextTrim.hasPrefix(">") || isThematicBreak(nextTrim) {
                        break
                    }
                    if lines[i].hasPrefix("  ") || lines[i].hasPrefix("\t") {
                        itemText += lineJoin + nextTrim
                        i += 1
                    } else {
                        break
                    }
                }
                blocks.append(.listItem(indent: firstItem.indent, marker: firstItem.marker, task: firstItem.task,
                                        inlines: parseInline(itemText, allowHerdr: allowHerdr), column: []))
                continue
            }

            // 8. Paragraph (also checks Setext heading underline on next line)
            var paraLines: [String] = [line]
            i += 1
            if i < lines.count, let setextLevel = parseSetextUnderline(lines[i].trimmingCharacters(in: .whitespaces)) {
                blocks.append(.heading(level: setextLevel, inlines: parseInline(trimmed, allowHerdr: allowHerdr)))
                i += 1
                continue
            }
            while i < lines.count && !isBlank(i) {
                let nextTrim = lines[i].trimmingCharacters(in: .whitespaces)
                if parseFenceOpen(nextTrim) != nil || parseATXHeading(nextTrim) != nil ||
                    nextTrim.hasPrefix(">") || isThematicBreak(nextTrim) ||
                    parseListStart(lines[i]) != nil || parseMathBlockStart(nextTrim) {
                    break
                }
                if i + 1 < lines.count,
                   let alignments = parseTableSeparator(lines[i + 1]),
                   let cells = splitTableRow(lines[i]), cells.count == alignments.count {
                    break
                }
                paraLines.append(nextTrim)
                i += 1
            }

            for pLine in paraLines {
                let parsedInlines = parseInline(pLine, allowHerdr: allowHerdr)
                if parsedInlines.count == 1, case .inlineLocalImage(let path, let alt) = parsedInlines[0] {
                    blocks.append(.image(source: .localPath(path: path, mime: nil, name: (path as NSString).lastPathComponent), alt: alt))
                } else if parsedInlines.count == 1,
                          case .text(_, let style) = parsedInlines[0],
                          case .remoteImage(let url, let alt, let host)? = style.target {
                    blocks.append(.image(source: .remoteURL(url: url, host: host, alt: alt), alt: alt))
                } else if let last = blocks.last, case .paragraph(let prev) = last, paraLines.count > 1 && pLine != paraLines.first {
                    blocks[blocks.count - 1] = .paragraph(inlines: mergeAdjacentText(prev + [.text(lineJoin, .plain)] + parsedInlines))
                } else {
                    blocks.append(.paragraph(inlines: parsedInlines))
                }
            }
        }

        return withListColumns(blocks)
    }

    /// Each list (a run of list items) gets the widest marker of each of its levels.
    static func withListColumns(_ blocks: [Block]) -> [Block] {
        var out = blocks
        var i = 0
        while i < out.count {
            guard case .listItem = out[i] else { i += 1; continue }
            var j = i
            var widest: [String] = []
            while j < out.count, case .listItem(let indent, let marker, let task, _, _) = out[j] {
                let template = task == nil ? String(marker.map { $0.isNumber ? "0" : $0 }) : ""
                while widest.count <= indent { widest.append("") }
                if template.count > widest[indent].count { widest[indent] = template }
                j += 1
            }
            for k in i..<j {
                if case .listItem(let indent, let marker, let task, let inlines, _) = out[k] {
                    out[k] = .listItem(indent: indent, marker: marker, task: task, inlines: inlines, column: Array(widest.prefix(indent + 1)))
                }
            }
            i = j
        }
        return out
    }

    /// Where a list item's marker ends and its text starts, from the left of its list: a level's column holds its
    /// widest marker after a 5 pt lead and before a 5 pt gap (at least 20 pt); a nested level starts 2 pt before its
    /// parent's text. Markers are drawn flush right, so the dots of 9. and 10. line up.
    public static func listLayout(indent: Int, marker: String, column: [String], measure: (String) -> Float) -> (markerRight: Float, text: Float) {
        var start: Float = 0
        var right: Float = 5
        var text: Float = 20
        for level in 0...max(0, indent) {
            var w = level < column.count && !column[level].isEmpty ? measure(column[level]) : 0
            if level == indent { w = max(w, measure(marker)) }
            right = start + 5 + w
            text = start + max(20, w + 10)
            start = text - 2
        }
        return (right, text)
    }

    // MARK: - Block Line Helpers

    private static func parseFenceOpen(_ trimmed: String) -> (Character, Int, String?)? {
        guard let first = trimmed.first, first == "`" || first == "~" else { return nil }
        var count = 0
        for ch in trimmed {
            if ch == first { count += 1 } else { break }
        }
        guard count >= 3 else { return nil }
        let rest = String(trimmed.dropFirst(count)).trimmingCharacters(in: .whitespaces)
        if first == "`" && rest.contains("`") { return nil }
        let lang = rest.split(whereSeparator: { $0.isWhitespace }).first.map(String.init)
        return (first, count, lang)
    }

    private static func isFenceClose(_ trimmed: String, char: Character, minCount: Int) -> Bool {
        var count = 0
        for ch in trimmed {
            if ch == char { count += 1 } else { return false }
        }
        return count >= minCount
    }

    private static let mathEnvNames: Set<String> = [
        "equation", "equation*", "align", "align*", "aligned",
        "gather", "gather*", "gathered", "multline", "multline*",
        "pmatrix", "bmatrix", "vmatrix", "Bmatrix", "cases", "split"
    ]

    private static func parseLatexEnvName(_ trimmed: String, prefix: String) -> String? {
        guard trimmed.hasPrefix(prefix) else { return nil }
        let rest = trimmed.dropFirst(prefix.count)
        guard let close = rest.firstIndex(of: "}") else { return nil }
        let env = String(rest[..<close])
        return mathEnvNames.contains(env) ? env : nil
    }

    private static func parseMathBlockStart(_ trimmed: String) -> Bool {
        trimmed.hasPrefix("$$") || trimmed.hasPrefix("\\[") || parseLatexEnvName(trimmed, prefix: "\\begin{") != nil
    }

    private static func parseMathBlock(lines: [String], start: Int) -> (String, Int)? {
        let trimmed = lines[start].trimmingCharacters(in: .whitespaces)
        let openDelim: String
        let closeDelim: String
        let isEnv: Bool
        if trimmed.hasPrefix("$$") {
            openDelim = "$$"; closeDelim = "$$"; isEnv = false
        } else if trimmed.hasPrefix("\\[") {
            openDelim = "\\["; closeDelim = "\\]"; isEnv = false
        } else if let env = parseLatexEnvName(trimmed, prefix: "\\begin{") {
            openDelim = "\\begin{\(env)}"; closeDelim = "\\end{\(env)}"; isEnv = true
        } else {
            return nil
        }

        let afterOpen = String(trimmed.dropFirst(openDelim.count))
        if let closeRange = afterOpen.range(of: closeDelim),
           afterOpen[closeRange.upperBound...].trimmingCharacters(in: .whitespaces).isEmpty {
            let inner = String(afterOpen[..<closeRange.lowerBound]).trimmingCharacters(in: .whitespacesAndNewlines)
            if !inner.isEmpty {
                let tex = isEnv ? "\(openDelim)\(inner)\(closeDelim)" : inner
                return (tex, start + 1)
            }
            return nil
        }

        var collected: [String] = []
        if isEnv {
            collected.append(lines[start])
        } else if !afterOpen.trimmingCharacters(in: .whitespaces).isEmpty {
            collected.append(afterOpen)
        }
        var j = start + 1
        while j < lines.count {
            let curTrim = lines[j].trimmingCharacters(in: .whitespaces)
            if let closeRange = curTrim.range(of: closeDelim),
               curTrim[closeRange.upperBound...].trimmingCharacters(in: .whitespaces).isEmpty {
                if isEnv {
                    collected.append(lines[j])
                } else {
                    let tail = String(curTrim[..<closeRange.lowerBound])
                    if !tail.isEmpty { collected.append(tail) }
                }
                let tex = collected.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
                return tex.isEmpty ? nil : (tex, j + 1)
            }
            collected.append(lines[j])
            j += 1
        }
        return nil
    }

    private static func parseATXHeading(_ trimmed: String) -> (Int, String)? {
        var lvl = 0
        for ch in trimmed {
            if ch == "#" { lvl += 1 } else { break }
        }
        guard (1...6).contains(lvl), trimmed.count > lvl else { return nil }
        let after = trimmed.index(trimmed.startIndex, offsetBy: lvl)
        guard trimmed[after] == " " || trimmed[after] == "\t" else { return nil }
        var body = String(trimmed[trimmed.index(after: after)...]).trimmingCharacters(in: .whitespaces)
        while body.hasSuffix("#") {
            let dropped = body.dropLast()
            if dropped.last == " " || dropped.isEmpty {
                body = String(dropped).trimmingCharacters(in: .whitespaces)
            } else {
                break
            }
        }
        return (lvl, body)
    }

    private static func parseSetextUnderline(_ trimmed: String) -> Int? {
        guard !trimmed.isEmpty else { return nil }
        if trimmed.allSatisfy({ $0 == "=" }) { return 1 }
        if trimmed.count >= 2 && trimmed.allSatisfy({ $0 == "-" }) { return 2 }
        return nil
    }

    private static func isThematicBreak(_ trimmed: String) -> Bool {
        let noSpace = trimmed.filter { !$0.isWhitespace }
        guard noSpace.count >= 3, let ch = noSpace.first, ch == "-" || ch == "*" || ch == "_" else { return false }
        return noSpace.allSatisfy { $0 == ch }
    }

    private static func parseQuoteLine(_ trimmed: String) -> (Int, String) {
        var depth = 0
        var idx = trimmed.startIndex
        while idx < trimmed.endIndex {
            if trimmed[idx] == ">" {
                depth += 1
                idx = trimmed.index(after: idx)
                if idx < trimmed.endIndex && trimmed[idx] == " " {
                    idx = trimmed.index(after: idx)
                }
            } else if trimmed[idx] == " " {
                idx = trimmed.index(after: idx)
            } else {
                break
            }
        }
        return (max(1, depth), String(trimmed[idx...]).trimmingCharacters(in: .whitespaces))
    }

    private static func parseListStart(_ line: String) -> (indent: Int, marker: String, task: TaskCheckState?, text: String)? {
        var spaces = 0
        var i = line.startIndex
        while i < line.endIndex && (line[i] == " " || line[i] == "\t") {
            spaces += (line[i] == "\t") ? 2 : 1
            i = line.index(after: i)
        }
        let indent = min(5, spaces / 2)
        let rest = line[i...]
        if rest.hasPrefix("- ") || rest.hasPrefix("* ") || rest.hasPrefix("+ ") || rest.hasPrefix("• ") {
            let body = String(rest.dropFirst(2))
            if body.hasPrefix("[ ] ") {
                return (indent, "•", .unchecked, String(body.dropFirst(4)))
            }
            if body.hasPrefix("[x] ") || body.hasPrefix("[X] ") {
                return (indent, "•", .checked, String(body.dropFirst(4)))
            }
            return (indent, "•", nil, body)
        }
        var dEnd = rest.startIndex
        while dEnd < rest.endIndex && rest[dEnd].isNumber {
            dEnd = rest.index(after: dEnd)
        }
        if dEnd > rest.startIndex && dEnd < rest.endIndex && (rest[dEnd] == "." || rest[dEnd] == ")") {
            let after = rest.index(after: dEnd)
            if after < rest.endIndex && rest[after] == " " {
                let marker = String(rest[rest.startIndex...dEnd])
                let body = String(rest[rest.index(after: after)...])
                return (indent, marker, nil, body)
            }
        }
        return nil
    }

    // MARK: - GFM Table Helpers

    private static func splitTableRow(_ line: String) -> [String]? {
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        guard trimmed.contains("|") else { return nil }
        var body = trimmed
        if body.hasPrefix("|") { body.removeFirst() }
        if body.hasSuffix("|") && !body.hasSuffix("\\|") { body.removeLast() }

        var cells: [String] = []
        var cur = ""
        var inCode = false
        var idx = body.startIndex
        while idx < body.endIndex {
            let ch = body[idx]
            if ch == "\\" {
                let next = body.index(after: idx)
                if next < body.endIndex && body[next] == "|" {
                    cur.append("|")
                    idx = body.index(after: next)
                    continue
                }
            }
            if ch == "`" {
                inCode.toggle()
            } else if ch == "|" && !inCode {
                cells.append(cur.trimmingCharacters(in: .whitespaces))
                cur.removeAll(keepingCapacity: true)
                idx = body.index(after: idx)
                continue
            }
            cur.append(ch)
            idx = body.index(after: idx)
        }
        cells.append(cur.trimmingCharacters(in: .whitespaces))
        return cells.isEmpty ? nil : cells
    }

    private static func parseTableSeparator(_ line: String) -> [TableAlignment]? {
        guard let rawCells = splitTableRow(line), !rawCells.isEmpty else { return nil }
        var aligns: [TableAlignment] = []
        for cell in rawCells {
            let t = cell.trimmingCharacters(in: .whitespaces)
            guard !t.isEmpty else { return nil }
            let leftColon = t.hasPrefix(":")
            let rightColon = t.hasSuffix(":")
            let inner = t.dropFirst(leftColon ? 1 : 0).dropLast(rightColon ? 1 : 0)
            guard !inner.isEmpty, inner.allSatisfy({ $0 == "-" }) else { return nil }
            if leftColon && rightColon {
                aligns.append(.center)
            } else if rightColon {
                aligns.append(.trailing)
            } else {
                aligns.append(.leading)
            }
        }
        return aligns
    }

    // MARK: - Inline Parser

    public static func parseInline(_ source: String, baseStyle: InlineStyle = .plain, allowHerdr: Bool = true) -> [InlineNode] {
        var nodes: [InlineNode] = []
        var plain = ""
        var i = source.startIndex

        func flushPlain() {
            guard !plain.isEmpty else { return }
            nodes.append(contentsOf: splitBareURLsAndHerdr(plain, style: baseStyle, allowHerdr: allowHerdr))
            plain.removeAll(keepingCapacity: true)
        }

        while i < source.endIndex {
            let ch = source[i]

            // 1. Backslash escape
            if ch == "\\" {
                let next = source.index(after: i)
                if next < source.endIndex {
                    let nch = source[next]
                    // \( ... \) inline math
                    if nch == "(" {
                        if let close = source[source.index(after: next)...].range(of: "\\)") {
                            let tex = String(source[source.index(after: next)..<close.lowerBound]).trimmingCharacters(in: .whitespacesAndNewlines)
                            if !tex.isEmpty {
                                flushPlain()
                                let raw = String(source[i..<close.upperBound])
                                nodes.append(.inlineMath(tex: tex, raw: raw))
                                i = close.upperBound
                                continue
                            }
                        }
                    }
                    if "*_`~$\\[]()!#|<>-".contains(nch) {
                        plain.append(nch)
                        i = source.index(after: next)
                        continue
                    }
                }
            }

            // 2. Code spans (`...` or ``...``)
            if ch == "`" {
                var ticks = 0
                var tIdx = i
                while tIdx < source.endIndex && source[tIdx] == "`" {
                    ticks += 1
                    tIdx = source.index(after: tIdx)
                }
                let fence = String(repeating: "`", count: ticks)
                if let close = source[tIdx...].range(of: fence) {
                    var content = String(source[tIdx..<close.lowerBound])
                    if content.count >= 2 && content.hasPrefix(" ") && content.hasSuffix(" ") && !content.allSatisfy({ $0 == " " }) {
                        content = String(content.dropFirst().dropLast())
                    }
                    flushPlain()
                    var codeStyle = baseStyle
                    codeStyle.isCode = true
                    if allowHerdr && isHerdrAddress(content) {
                        codeStyle.target = .herdr(address: content)
                    } else if allowHerdr, let path = MessagePaths.candidates(content, true).first {
                        codeStyle.target = .path(link: path.link)
                    }
                    nodes.append(.text(content, codeStyle))
                    i = close.upperBound
                    continue
                }
            }

            // 3. Inline math $...$ (currency-safe)
            if ch == "$" {
                if let (tex, raw, endIdx) = matchInlineDollarMath(in: source, from: i) {
                    flushPlain()
                    nodes.append(.inlineMath(tex: tex, raw: raw))
                    i = endIdx
                    continue
                }
            }

            // 4. Markdown Image ![alt](href)
            if ch == "!", source.index(after: i) < source.endIndex, source[source.index(after: i)] == "[" {
                if let (alt, href, endIdx) = matchBracketParen(in: source, bracketStart: source.index(after: i)) {
                    flushPlain()
                    if let cls = classifyLink(href) {
                        switch cls {
                        case .web(let url, let host):
                            let label = "Image: " + (host.isEmpty ? url : host)
                            var st = baseStyle
                            st.target = .remoteImage(url: url, alt: alt, host: host)
                            nodes.append(.text(label, st))
                        case .local(_, let path):
                            nodes.append(.inlineLocalImage(path: path, alt: alt))
                        }
                    } else {
                        nodes.append(.text(alt.isEmpty ? href : alt, baseStyle))
                    }
                    i = endIdx
                    continue
                }
            }

            // 5. Markdown Link [label](href)
            if ch == "[" {
                if let (label, href, endIdx) = matchBracketParen(in: source, bracketStart: i) {
                    flushPlain()
                    if let cls = classifyLink(href) {
                        let url = switch cls {
                        case .web(let u, _): u
                        case .local(let u, _): u
                        }
                        var linkStyle = baseStyle
                        linkStyle.target = .link(url: url)
                        nodes.append(contentsOf: parseInline(label, baseStyle: linkStyle, allowHerdr: false))
                    } else {
                        nodes.append(contentsOf: parseInline(label, baseStyle: baseStyle, allowHerdr: allowHerdr))
                    }
                    i = endIdx
                    continue
                }
            }

            // 6. Autolink <https://...>
            if ch == "<" {
                if let close = source[source.index(after: i)...].firstIndex(of: ">") {
                    let inside = String(source[source.index(after: i)..<close])
                    if !inside.contains(" "), let cls = classifyLink(inside), case .web(let url, _) = cls {
                        flushPlain()
                        var linkStyle = baseStyle
                        linkStyle.target = .link(url: url)
                        nodes.append(.text(inside, linkStyle))
                        i = source.index(after: close)
                        continue
                    }
                }
            }

            // 7. Strikethrough ~~...~~
            if ch == "~", source.index(after: i) < source.endIndex, source[source.index(after: i)] == "~" {
                let start = source.index(i, offsetBy: 2)
                if let close = source[start...].range(of: "~~"), close.lowerBound > start {
                    flushPlain()
                    var st = baseStyle
                    st.isStrikethrough = true
                    let inner = String(source[start..<close.lowerBound])
                    nodes.append(contentsOf: parseInline(inner, baseStyle: st, allowHerdr: allowHerdr))
                    i = close.upperBound
                    continue
                }
            }

            // 8. Bold + Italic ***...***
            if ch == "*", source.distance(from: i, to: source.endIndex) >= 6,
               source[i...].hasPrefix("***") {
                let start = source.index(i, offsetBy: 3)
                if let close = source[start...].range(of: "***"), close.lowerBound > start {
                    flushPlain()
                    var st = baseStyle
                    st.isBold = true
                    st.isItalic = true
                    let inner = String(source[start..<close.lowerBound])
                    nodes.append(contentsOf: parseInline(inner, baseStyle: st, allowHerdr: allowHerdr))
                    i = close.upperBound
                    continue
                }
            }

            // 9. Bold **...** or __...__
            if (ch == "*" || ch == "_"), source.index(after: i) < source.endIndex, source[source.index(after: i)] == ch {
                let delim = String(repeating: ch, count: 2)
                let start = source.index(i, offsetBy: 2)
                if let close = source[start...].range(of: delim), close.lowerBound > start {
                    let validWordBound = ch == "*" || isValidUnderscoreBoundary(in: source, open: i, closeEnd: close.upperBound)
                    if validWordBound {
                        flushPlain()
                        var st = baseStyle
                        st.isBold = true
                        let inner = String(source[start..<close.lowerBound])
                        nodes.append(contentsOf: parseInline(inner, baseStyle: st, allowHerdr: allowHerdr))
                        i = close.upperBound
                        continue
                    }
                }
            }

            // 10. Italic *...* or _..._
            if ch == "*" || ch == "_" {
                let start = source.index(after: i)
                if start < source.endIndex && !source[start].isWhitespace {
                    if let close = findSingleDelimiterClose(in: source, from: start, delim: ch) {
                        let validWordBound = ch == "*" || isValidUnderscoreBoundary(in: source, open: i, closeEnd: source.index(after: close))
                        if validWordBound {
                            flushPlain()
                            var st = baseStyle
                            st.isItalic = true
                            let inner = String(source[start..<close])
                            nodes.append(contentsOf: parseInline(inner, baseStyle: st, allowHerdr: allowHerdr))
                            i = source.index(after: close)
                            continue
                        }
                    }
                }
            }

            plain.append(ch)
            i = source.index(after: i)
        }

        flushPlain()
        return mergeAdjacentText(nodes)
    }

    private static func matchInlineDollarMath(in source: String, from dollarIdx: String.Index) -> (tex: String, raw: String, endIdx: String.Index)? {
        let afterOpen = source.index(after: dollarIdx)
        guard afterOpen < source.endIndex else { return nil }
        let first = source[afterOpen]
        // Not $$ and not starting with whitespace
        if first == "$" || first.isWhitespace { return nil }

        var cur = afterOpen
        while cur < source.endIndex {
            let ch = source[cur]
            if ch == "\n" { return nil }
            if ch == "\\" {
                let next = source.index(after: cur)
                if next < source.endIndex {
                    cur = source.index(after: next)
                    continue
                }
                return nil
            }
            if ch == "$" {
                let prev = source[source.index(before: cur)]
                if prev.isWhitespace { return nil }
                let afterClose = source.index(after: cur)
                if afterClose < source.endIndex {
                    let nextChar = source[afterClose]
                    if nextChar.isLetter || nextChar.isNumber || nextChar == "_" {
                        return nil
                    }
                }
                let tex = String(source[afterOpen..<cur]).trimmingCharacters(in: .whitespaces)
                guard !tex.isEmpty else { return nil }
                let raw = String(source[dollarIdx..<afterClose])
                return (tex, raw, afterClose)
            }
            cur = source.index(after: cur)
        }
        return nil
    }

    private static func matchBracketParen(in source: String, bracketStart: String.Index) -> (String, String, String.Index)? {
        var idx = source.index(after: bracketStart)
        var bracketDepth = 1
        while idx < source.endIndex {
            let ch = source[idx]
            if ch == "\\" {
                let next = source.index(after: idx)
                if next < source.endIndex { idx = source.index(after: next); continue }
            }
            if ch == "[" { bracketDepth += 1 }
            else if ch == "]" {
                bracketDepth -= 1
                if bracketDepth == 0 { break }
            }
            idx = source.index(after: idx)
        }
        guard bracketDepth == 0, idx < source.endIndex else { return nil }
        let afterBracket = source.index(after: idx)
        guard afterBracket < source.endIndex, source[afterBracket] == "(" else { return nil }

        var pIdx = source.index(after: afterBracket)
        var parenDepth = 1
        while pIdx < source.endIndex {
            let ch = source[pIdx]
            if ch == "\\" {
                let next = source.index(after: pIdx)
                if next < source.endIndex { pIdx = source.index(after: next); continue }
            }
            if ch == "(" { parenDepth += 1 }
            else if ch == ")" {
                parenDepth -= 1
                if parenDepth == 0 { break }
            }
            pIdx = source.index(after: pIdx)
        }
        guard parenDepth == 0, pIdx < source.endIndex else { return nil }

        let label = String(source[source.index(after: bracketStart)..<idx])
        var href = String(source[source.index(after: afterBracket)..<pIdx]).trimmingCharacters(in: .whitespaces)
        if href.hasPrefix("<") && href.hasSuffix(">") && href.count >= 2 {
            href = String(href.dropFirst().dropLast())
        }
        return (label, href, source.index(after: pIdx))
    }

    private static func isValidUnderscoreBoundary(in source: String, open: String.Index, closeEnd: String.Index) -> Bool {
        if open > source.startIndex {
            let prev = source[source.index(before: open)]
            if prev.isLetter || prev.isNumber { return false }
        }
        if closeEnd < source.endIndex {
            let next = source[closeEnd]
            if next.isLetter || next.isNumber { return false }
        }
        return true
    }

    private static func findSingleDelimiterClose(in source: String, from start: String.Index, delim: Character) -> String.Index? {
        var idx = start
        while idx < source.endIndex {
            let ch = source[idx]
            if ch == "\\" {
                let next = source.index(after: idx)
                if next < source.endIndex { idx = source.index(after: next); continue }
            }
            if ch == "`" {
                let next = source.index(after: idx)
                if let endCode = source[next...].firstIndex(of: "`") {
                    idx = source.index(after: endCode)
                    continue
                }
            }
            if ch == delim {
                let prev = source[source.index(before: idx)]
                let next = source.index(after: idx)
                if !prev.isWhitespace && !(next < source.endIndex && source[next] == delim) {
                    return idx
                }
            }
            idx = source.index(after: idx)
        }
        return nil
    }

    private static func splitBareURLsAndHerdr(_ text: String, style: InlineStyle, allowHerdr: Bool) -> [InlineNode] {
        guard style.target == nil && !style.isCode else {
            return [.text(text, style)]
        }
        var out: [InlineNode] = []
        let ns = text as NSString
        let matches = bareURLRegex.matches(in: text, range: NSRange(location: 0, length: ns.length))
        var cursor = 0
        for m in matches {
            if m.range.location > cursor {
                let prefix = ns.substring(with: NSRange(location: cursor, length: m.range.location - cursor))
                out.append(contentsOf: splitHerdrInPlain(prefix, style: style, allowHerdr: allowHerdr))
            }
            var rawUrl = ns.substring(with: m.range)
            while let last = rawUrl.last {
                if ".,;:!?'".contains(last) {
                    rawUrl.removeLast()
                } else if last == ")" {
                    let opens = rawUrl.filter { $0 == "(" }.count
                    let closes = rawUrl.filter { $0 == ")" }.count
                    if closes > opens { rawUrl.removeLast() } else { break }
                } else {
                    break
                }
            }
            if let cls = classifyLink(rawUrl) {
                let url = switch cls {
                case .web(let u, _): u
                case .local(let u, _): u
                }
                var ls = style
                ls.target = .link(url: url)
                out.append(.text(rawUrl, ls))
            } else {
                out.append(.text(rawUrl, style))
            }
            cursor = m.range.location + (rawUrl as NSString).length
        }
        if cursor < ns.length {
            out.append(contentsOf: splitHerdrInPlain(ns.substring(from: cursor), style: style, allowHerdr: allowHerdr))
        }
        return out
    }

    private static func splitHerdrInPlain(_ text: String, style: InlineStyle, allowHerdr: Bool) -> [InlineNode] {
        guard allowHerdr && style.target == nil && !style.isCode else {
            return text.isEmpty ? [] : [.text(text, style)]
        }
        let ns = text as NSString
        let matches = herdrInlineRegex.matches(in: text, range: NSRange(location: 0, length: ns.length))
        guard !matches.isEmpty else { return splitPathsInPlain(text, style: style) }
        var out: [InlineNode] = []
        var cursor = 0
        for m in matches {
            if m.range.location > cursor {
                out.append(contentsOf: splitPathsInPlain(ns.substring(with: NSRange(location: cursor, length: m.range.location - cursor)), style: style))
            }
            let addr = ns.substring(with: m.range)
            var hs = style
            hs.target = .herdr(address: addr)
            out.append(.text(addr, hs))
            cursor = m.range.location + m.range.length
        }
        if cursor < ns.length {
            out.append(contentsOf: splitPathsInPlain(ns.substring(from: cursor), style: style))
        }
        return out
    }

    /// Prose without URLs or pane addresses: the paths the client library's rule finds in it (`MessagePaths`) as
    /// `.path` targets, the rest as it is.
    private static func splitPathsInPlain(_ text: String, style: InlineStyle) -> [InlineNode] {
        let ns = text as NSString
        var out: [InlineNode] = []
        var cursor = 0
        for c in MessagePaths.candidates(text, false) where c.start >= cursor && c.length > 0 && c.start + c.length <= ns.length {
            if c.start > cursor { out.append(.text(ns.substring(with: NSRange(location: cursor, length: c.start - cursor)), style)) }
            var ps = style
            ps.target = .path(link: c.link)
            out.append(.text(ns.substring(with: NSRange(location: c.start, length: c.length)), ps))
            cursor = c.start + c.length
        }
        if cursor < ns.length { out.append(.text(cursor == 0 ? text : ns.substring(from: cursor), style)) }
        return out
    }

    private static func mergeAdjacentText(_ nodes: [InlineNode]) -> [InlineNode] {
        var merged: [InlineNode] = []
        for node in nodes {
            if case .text(let s, let st) = node, !s.isEmpty {
                if let last = merged.last, case .text(let prev, let pst) = last, pst == st {
                    merged[merged.count - 1] = .text(prev + s, st)
                } else {
                    merged.append(node)
                }
            } else if case .text(let s, _) = node, s.isEmpty {
                continue
            } else {
                merged.append(node)
            }
        }
        return merged
    }
}
