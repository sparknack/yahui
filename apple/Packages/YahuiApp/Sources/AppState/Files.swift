import Foundation
import UniformTypeIdentifiers

// Read-only file browsing (docs/01-overview/01.04-files.md): the values the
// stores and the views use, and the seam to the client library (`ClientAPI`
// below; YahuiBridge maps YahuiKit's `files_*`, `file_tree`, `watch_file`).

/// What a request is about: a workspace's root (paths relative to it), or the
/// files a terminal's or a conversation's messages link to (absolute paths).
public enum FileScope: Hashable, Codable, Sendable {
    case workspace(String)
    case link(terminalId: String?, conversationId: String?)

    public var workspaceId: String? { if case .workspace(let w) = self { return w }; return nil }
}

/// The root an answer is for (`dir`: a workspace's canonical directory).
public struct FileRoot: Hashable, Sendable {
    public var scope: FileScope
    public var dir: String?
    public init(scope: FileScope, dir: String?) { self.scope = scope; self.dir = dir }
}

public struct FileEntry: Hashable, Sendable, Identifiable {
    public var name: String
    /// `file`, `dir`, `symlink`, `other`.
    public var kind: String
    /// Symlinks: `file`, `dir`, `other`, `missing`.
    public var targetKind: String?
    public var outsideRoot: Bool
    public var size: UInt64?
    public var mtimeMs: Int64?
    public var hidden: Bool
    /// Directories: `loaded`, `partial`, `not_loaded`, `skipped`.
    public var children: String?

    public var id: String { name }
    public var isDirectory: Bool { kind == "dir" || (kind == "symlink" && targetKind == "dir") }

    public init(name: String, kind: String, targetKind: String? = nil, outsideRoot: Bool = false, size: UInt64? = nil,
                mtimeMs: Int64? = nil, hidden: Bool = false, children: String? = nil) {
        self.name = name; self.kind = kind; self.targetKind = targetKind; self.outsideRoot = outsideRoot; self.size = size
        self.mtimeMs = mtimeMs; self.hidden = hidden; self.children = children
    }
}

/// One directory as loaded so far (dirs first, then by name).
public struct FileDir: Equatable, Sendable {
    /// Relative to the root (`""`: the root).
    public var path: String
    public var revision: String
    public var entries: [FileEntry]
    public var total: UInt64
    public var nextCursor: String?
    public init(path: String, revision: String = "", entries: [FileEntry], total: UInt64? = nil, nextCursor: String? = nil) {
        self.path = path; self.revision = revision; self.entries = entries; self.total = total ?? UInt64(entries.count)
        self.nextCursor = nextCursor
    }
}

public struct FileStat: Equatable, Sendable {
    public var kind: String
    public var size: UInt64
    public var mtimeMs: Int64?
    public var revision: String
    public init(kind: String, size: UInt64, mtimeMs: Int64? = nil, revision: String) {
        self.kind = kind; self.size = size; self.mtimeMs = mtimeMs; self.revision = revision
    }
}

/// `files_resolve`: open `scope` + `path` at `line`/`column`.
public struct ResolvedFile: Equatable, Sendable {
    public var root: FileRoot
    public var scope: FileScope
    public var path: String
    public var absolute: String
    public var line: Int?
    public var column: Int?
    public var stat: FileStat
    public init(root: FileRoot, scope: FileScope, path: String, absolute: String, line: Int? = nil, column: Int? = nil, stat: FileStat) {
        self.root = root; self.scope = scope; self.path = path; self.absolute = absolute; self.line = line; self.column = column
        self.stat = stat
    }
}

/// One chunk of a file: decoded text, or an image's bytes.
public struct FileChunk: Equatable, Sendable {
    public var root: FileRoot
    public var path: String
    /// `text` or `image`.
    public var kind: String
    public var mime: String?
    public var size: UInt64
    public var mtimeMs: Int64?
    public var revision: String
    public var offset: UInt64
    public var nextOffset: UInt64
    public var eof: Bool
    public var text: String?
    public var data: Data?
    /// An image, on the chunk at offset 0: the size its header states, in pixels (both or neither).
    public var width: Int?
    public var height: Int?
    public init(root: FileRoot, path: String, kind: String, mime: String? = nil, size: UInt64, mtimeMs: Int64? = nil, revision: String,
                offset: UInt64, nextOffset: UInt64, eof: Bool, text: String? = nil, data: Data? = nil, width: Int? = nil, height: Int? = nil) {
        self.root = root; self.path = path; self.kind = kind; self.mime = mime; self.size = size; self.mtimeMs = mtimeMs
        self.revision = revision; self.offset = offset; self.nextOffset = nextOffset; self.eof = eof; self.text = text; self.data = data
        self.width = width; self.height = height
    }
}

/// A refusal (the protocol's reason codes: `not_found`, `too_large`,
/// `binary`, `permission_denied`, `forbidden`, `root_gone`, …), `no_route`,
/// or `failed`.
public struct FilesError: Error, Equatable, Sendable {
    public var code: String
    public var message: String
    public init(code: String, message: String = "") { self.code = code; self.message = message }
}

public enum FileTreeEvent: Equatable, Sendable {
    case loaded([String])
    case failed(path: String, code: String, message: String)
    case reset
    case lagged
}

public enum FileWatchEvent: Equatable, Sendable {
    /// The path's facts now (nil: gone); first after every (re)watch.
    case changed(FileStat?)
    case closed(String)
    case lagged
}

/// A panel's tree of one root (yahui-client `FileTree`).
public protocol FileTreeHandle: AnyObject, Sendable {
    func root() -> FileRoot?
    func dir(_ path: String) -> FileDir?
    func loading(_ path: String) -> Bool
    /// What is known now; loads `path` with two levels below and watches it.
    @discardableResult func expand(_ path: String) -> FileDir?
    func collapse(_ path: String)
    func refresh()
    func loadMore(_ path: String) async throws -> FileDir?
    func next() async -> FileTreeEvent?
    func close()
}

public protocol FileWatchHandle: AnyObject, Sendable {
    func next() async -> FileWatchEvent?
    func close()
}

/// The files seam (the live client conforms; test fakes need not):
/// `AppModel.filesAPI`.
public protocol FilesAPI: AnyObject, Sendable {
    func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)?
    func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                      conversationId: String?) async throws -> ResolvedFile
    func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat
    func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?,
                   revision: String?) async throws -> FileChunk
    func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)?
}

/// An image a chat message names, read for the page (`readMessageImage`).
public enum MessageImage: Equatable, Sendable {
    case image(Data, mime: String?)
    /// Larger than the cap asked for (or than the file-read limit).
    case tooLarge
    /// A file-read reason code (`not_found`, `deleted`, …), `outside_workspace` (a read-only device outside
    /// every root), `not_image`, or `unavailable`.
    case failed(String)

    /// The image type the bytes themselves say (PNG, JPEG, GIF, WebP); nil for other bytes.
    public static func sniff(_ d: Data) -> String? {
        let b = [UInt8](d.prefix(12))
        if b.starts(with: [0x89, 0x50, 0x4E, 0x47]) { return "image/png" }
        if b.starts(with: [0xFF, 0xD8]) { return "image/jpeg" }
        if b.starts(with: [0x47, 0x49, 0x46]) { return "image/gif" }
        if b.count >= 12, b.starts(with: [0x52, 0x49, 0x46, 0x46]), b[8] == 0x57, b[9] == 0x45, b[10] == 0x42, b[11] == 0x50 { return "image/webp" }
        return nil
    }

    /// The type an image's data URL is labelled with: the bytes' own type, else the `image/…` type
    /// its block declares, else `application/octet-stream`.
    public static func mime(_ d: Data, declared: String?) -> String {
        if let m = sniff(d) { return m }
        if let m = declared?.lowercased(), m.hasPrefix("image/"), m.count > 6,
           m.dropFirst(6).allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || ".+-".contains($0)) }) { return m }
        return "application/octet-stream"
    }
}

extension AppModel {
    /// The client's files API (nil: a client without it, e.g. a test fake).
    public var filesAPI: (any FilesAPI)? { filesOverride ?? client as? any FilesAPI }

    /// An image a message names, on the conversation's machine (docs/01-overview/01.04 "Images in
    /// messages"), under the same permission as a click on a link to it: an attachment of this
    /// conversation (`attachment`: a block's own file) is read in the link scope at its own path; any
    /// other path (a Markdown image in an answer) is first resolved as the link it is (so `/tmp` is
    /// its canonical `/private/tmp`, a relative path is against the terminal's cwd) and read in the
    /// scope it resolves to: a workspace's (the viewer's roots, symlink rule and limits) or the link
    /// scope, where a read-only device outside every root is refused (`outside_workspace`). Only an
    /// image is read on: a file whose first chunk is neither an image nor text typed as one (an SVG,
    /// `image/svg+xml`) is `not_image`, its other chunks unread. `cap`: a larger file is `tooLarge`.
    /// `sized`: once, right after the first chunk, with the size it states (`width` × `height`) when
    /// it is an image and more chunks follow; never for an image read in one chunk.
    public func readMessageImage(machineId: String, path: String, attachment: Bool, workspaceId: String?, terminalId: String?,
                                 conversationId: String?, cap: Int?, sized: ((Int, Int) -> Void)? = nil) async -> MessageImage {
        guard let api = filesAPI else { return .failed("unavailable") }
        let limit = min(cap ?? 20 * 1024 * 1024, 20 * 1024 * 1024)
        var scope = FileScope.link(terminalId: terminalId, conversationId: conversationId)
        var target = path
        do {
            if !attachment {
                let r = try await api.filesResolve(machineId: machineId, link: path, workspaceId: workspaceId,
                                                   terminalId: terminalId, conversationId: conversationId)
                if r.stat.size > UInt64(limit) { return .tooLarge }
                scope = r.scope
                target = r.path
            }
            var data = Data(), offset: UInt64 = 0, revision: String?, mime: String?
            while data.count <= limit {
                let c = try await api.filesRead(machineId: machineId, scope: scope, path: target, offset: offset, maxBytes: 1024 * 1024,
                                                revision: revision)
                if revision == nil, c.kind != "image" && c.mime?.hasPrefix("image/") != true { return .failed("not_image") }
                if revision == nil, !c.eof, c.kind == "image", let w = c.width, let h = c.height { sized?(w, h) }
                revision = c.revision
                if let m = c.mime { mime = m }
                if let d = c.data { data.append(d) } else if let t = c.text { data.append(Data(t.utf8)) }
                if c.eof || c.nextOffset <= offset { break }
                offset = c.nextOffset
            }
            return data.count > limit ? .tooLarge : .image(data, mime: mime)
        } catch let e as FilesError {
            if e.code == "too_large" { return .tooLarge }
            // Outside every root for a read-only device.
            if e.code == "forbidden" || e.code == "outside_root" { return .failed("outside_workspace") }
            return .failed(e.code)
        } catch {
            return .failed("unavailable")
        }
    }

    /// A file link in a message (or a tool row's path): resolved on that
    /// conversation's machine for its terminal/conversation, then opened in
    /// the viewer pinned at its line (docs/01-overview/01.04 "Opening a link").
    /// A link that does not resolve opens too: its read shows why (not
    /// found, forbidden for a read-only device outside the roots, offline).
    public func openFileLink(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                             conversationId: String?, line: Int?) async {
        guard let api = filesAPI else { return }
        do {
            let r = try await api.filesResolve(machineId: machineId, link: link, workspaceId: workspaceId,
                                               terminalId: terminalId, conversationId: conversationId)
            filePanel.open(FileRef(machineId: machineId, scope: r.scope, path: r.path, absolute: r.absolute),
                           line: r.line ?? line, column: r.column, preview: false)
        } catch {
            filePanel.open(FileRef(machineId: machineId, scope: .link(terminalId: terminalId, conversationId: conversationId),
                                   path: link, absolute: link), line: line, preview: false)
        }
    }
}
