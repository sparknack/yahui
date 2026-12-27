import AppState
import Foundation

/// The paths written in a chat message (docs/01-overview/01.04-files.md, "Paths in messages"): which of them the chat
/// asks its machine about, and which of the verified ones show as tiles under the message.
public enum ZeroKitMessagePaths {
    /// Tiles drawn under a message; with more, the last place is a "+N" tile.
    public static let tilesShown = 6
    /// A picture larger than this stays a link without a tile (the chat's image read cap).
    public static let pictureCap: UInt64 = 15 * 1024 * 1024

    /// The `.path` links of `blocks` in the order written, each once, at most `MessagePaths.perMessage`.
    public static func links(in blocks: [ZeroKitMarkdown.Block]) -> [String] {
        var out: [String] = []
        var seen: Set<String> = []
        func visit(_ inlines: [ZeroKitMarkdown.InlineNode]) {
            for case .text(_, let style) in inlines {
                guard out.count < MessagePaths.perMessage else { return }
                if case .path(let link)? = style.target, seen.insert(link).inserted { out.append(link) }
            }
        }
        for block in blocks {
            switch block {
            case .heading(_, let inlines), .paragraph(let inlines), .listItem(_, _, _, let inlines, _), .quote(_, let inlines):
                visit(inlines)
            case .table(let headers, _, let rows):
                headers.forEach(visit)
                rows.forEach { $0.forEach(visit) }
            default:
                break
            }
        }
        return out
    }

    /// The tiles under a message: its verified pictures (up to `pictureCap`) and videos, in the order written, without
    /// a file the message already shows as an image or holds as an attachment (`shownPaths`), each file once.
    public static func tiles(blocks: [ZeroKitMarkdown.Block], shownPaths: [String],
                             verified: (String) -> CheckedPath?) -> [ZeroKitMarkdown.PathTile] {
        var shown = Set(shownPaths.map(normalized))
        for case .image(.localPath(let path, _, _), _) in blocks { shown.insert(normalized(path)) }
        var out: [ZeroKitMarkdown.PathTile] = []
        for link in links(in: blocks) {
            guard let checked = verified(link) else { continue }
            let isVideo = checked.kind == "video"
            guard isVideo || (checked.kind == "image" && checked.size <= pictureCap) else { continue }
            let tile = ZeroKitMarkdown.PathTile(link: link, isVideo: isVideo)
            guard shown.insert(normalized(tile.path)).inserted else { continue }
            out.append(tile)
        }
        return out
    }

    /// A path as two writings of one file compare: without a leading `./` or `file://`.
    static func normalized(_ path: String) -> String {
        var p = Substring(path)
        if p.hasPrefix("file://") { p = p.dropFirst(7) }
        while p.hasPrefix("./") { p = p.dropFirst(2) }
        return String(p)
    }

    /// A message row with its tiles (`.pathTiles`, after its blocks); any other row as it is.
    static func withTiles(_ row: ZeroKitChatTimeline.DisplayRow, verified: (String) -> CheckedPath?) -> ZeroKitChatTimeline.DisplayRow {
        let entry = row.entry
        let kind: ZeroKitChatTimeline.EntryKind
        switch entry.kind {
        case .userMessage(let blocks, let preview, let lines, let attachments, let delivery):
            let t = tiles(blocks: blocks, shownPaths: attachments.compactMap(\.path), verified: verified)
            guard !t.isEmpty else { return row }
            kind = .userMessage(blocks: blocks + [.pathTiles(t)], previewBlocks: preview, totalLines: lines, attachments: attachments,
                                delivery: delivery)
        case .assistantMessage(let blocks, let phase, let streaming, let author, let ending):
            let t = tiles(blocks: blocks, shownPaths: [], verified: verified)
            guard !t.isEmpty else { return row }
            kind = .assistantMessage(blocks: blocks + [.pathTiles(t)], phase: phase, streaming: streaming, author: author, ending: ending)
        default:
            return row
        }
        var out = row
        out.entry = ZeroKitChatTimeline.Entry(id: entry.id, position: entry.position, revision: entry.revision, turnId: entry.turnId,
                                              createdAt: entry.createdAt, kind: kind, rawMarkdown: entry.rawMarkdown, prompt: entry.prompt,
                                              subagentTarget: entry.subagentTarget, contentSignature: entry.contentSignature,
                                              displayClass: entry.displayClass)
        return out
    }

    /// The written paths of a message row (`links(in:)`); none for any other row.
    static func links(of row: ZeroKitChatTimeline.DisplayRow) -> [String] {
        switch row.entry.kind {
        case .userMessage(let blocks, _, _, _, _), .assistantMessage(let blocks, _, _, _, _): return links(in: blocks)
        default: return []
        }
    }
}
