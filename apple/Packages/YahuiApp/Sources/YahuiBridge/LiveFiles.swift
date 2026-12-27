import AppState
import Foundation
import YahuiFFI

// The files API over YahuiKit (docs/01-overview/01.04-files.md).

extension LiveClient: FilesAPI {
    static func scope(_ s: FileScope) -> FileScopeRecord {
        switch s {
        case .workspace(let w): return .workspace(workspaceId: w)
        case .link(let t, let c): return .link(terminalId: t, conversationId: c)
        }
    }

    static func scope(_ s: FileScopeRecord) -> FileScope {
        switch s {
        case .workspace(let w): return .workspace(w)
        case .link(let t, let c): return .link(terminalId: t, conversationId: c)
        }
    }

    static func root(_ r: FileRootRecord) -> FileRoot { FileRoot(scope: scope(r.scope), dir: r.dir) }

    static func stat(_ s: FileStatRecord) -> FileStat { FileStat(kind: s.kind, size: s.size, mtimeMs: s.mtimeMs, revision: s.revision) }

    static func dir(_ d: DirRecord) -> FileDir {
        FileDir(path: d.path, revision: d.revision, entries: d.entries.map(entry), total: d.total, nextCursor: d.nextCursor)
    }

    static func entry(_ e: FileEntryRecord) -> FileEntry {
        FileEntry(name: e.name, kind: e.kind, targetKind: e.targetKind, outsideRoot: e.outsideRoot, size: e.size,
                  mtimeMs: e.mtimeMs, hidden: e.hidden, children: e.children)
    }

    static func error(_ e: Error) -> FilesError {
        guard let f = e as? FfiError else { return FilesError(code: "failed", message: "\(e)") }
        switch f {
        case .Refused(let code, let message, _): return FilesError(code: code, message: message)
        case .NoRoute: return FilesError(code: "no_route", message: "\(f)")
        case .Disconnected, .Timeout: return FilesError(code: "runtime_offline", message: "\(f)")
        default: return FilesError(code: "failed", message: "\(f)")
        }
    }

    public func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? {
        LiveFileTree(client.fileTree(machineId: machineId, scope: Self.scope(scope)))
    }

    public func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                             conversationId: String?) async throws -> ResolvedFile {
        do {
            let r = try await client.filesResolve(machineId: machineId, link: link, workspaceId: workspaceId,
                                                  terminalId: terminalId, conversationId: conversationId)
            return ResolvedFile(root: Self.root(r.root), scope: Self.scope(r.scope), path: r.path, absolute: r.absolute,
                                line: r.line.map(Int.init), column: r.column.map(Int.init), stat: Self.stat(r.stat))
        } catch { throw Self.error(error) }
    }

    public func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat {
        do {
            return Self.stat(try await client.filesStat(machineId: machineId, scope: Self.scope(scope), path: path, revision: nil).stat)
        } catch { throw Self.error(error) }
    }

    public func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?,
                          revision: String?) async throws -> FileChunk {
        do {
            let c = try await client.filesRead(machineId: machineId, scope: Self.scope(scope), path: path, offset: offset,
                                               maxBytes: maxBytes, revision: revision)
            return FileChunk(root: Self.root(c.root), path: c.path, kind: c.kind, mime: c.mime, size: c.size, mtimeMs: c.mtimeMs,
                             revision: c.revision, offset: c.offset, nextOffset: c.nextOffset, eof: c.eof, text: c.text,
                             data: c.data.map { Data($0) }, width: c.width.map(Int.init), height: c.height.map(Int.init))
        } catch { throw Self.error(error) }
    }

    public func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? {
        LiveFileWatch(client.watchFile(machineId: machineId, scope: Self.scope(scope), path: path))
    }

    public func filesList(machineId: String, scope: FileScope, path: String, depth: UInt32?,
                          cursor: String?) async throws -> FileDirPage {
        do {
            let l = try await client.filesList(machineId: machineId, scope: Self.scope(scope), path: path, depth: depth, cursor: cursor)
            return FileDirPage(root: Self.root(l.root), dirs: l.dirs.map(Self.dir))
        } catch { throw Self.error(error) }
    }

    public func filesStream(machineId: String, scope: FileScope, path: String, revision: String, offset: UInt64,
                            length: UInt64?) async throws -> any FileStreamHandle {
        do {
            return LiveFileStream(try await client.filesStream(machineId: machineId, scope: Self.scope(scope), path: path,
                                                               revision: revision, offset: offset, length: length))
        } catch { throw Self.error(error) }
    }

    public func filesCheck(machineId: String, links: [String], workspaceId: String?, terminalId: String?,
                           conversationId: String?) async -> [CheckedPath] {
        await client.filesCheck(machineId: machineId, links: links, workspaceId: workspaceId, terminalId: terminalId,
                                conversationId: conversationId).map { CheckedPath(link: $0.link, kind: $0.kind, size: $0.size) }
    }
}

/// The client library's rule for paths in chat messages, for the apps' chat (`MessagePaths.candidates`).
public enum MessagePathRule {
    /// Called once at launch by each app (the demo too).
    public static func install() {
        MessagePaths.candidates = { text, codeSpan in
            pathCandidates(text: text, codeSpan: codeSpan).map { PathCandidate(start: Int($0.start), length: Int($0.length), link: $0.link) }
        }
    }
}

/// A media file's byte range (YahuiKit's `FileStream`; the library resumes a cut itself).
final class LiveFileStream: FileStreamHandle {
    let stream: FileStream
    init(_ s: FileStream) { stream = s }

    func next() async throws -> Data? {
        do { return try await stream.next() } catch { throw LiveClient.error(error) }
    }
    func cancel() { stream.cancel() }
}

final class LiveFileTree: FileTreeHandle, @unchecked Sendable {
    let tree: FileTree
    init(_ t: FileTree) { tree = t }

    func root() -> FileRoot? { tree.root().map(LiveClient.root) }
    func dir(_ path: String) -> FileDir? { tree.dir(path: path).map(LiveClient.dir) }
    func loading(_ path: String) -> Bool { tree.loading(path: path) }
    @discardableResult func expand(_ path: String) -> FileDir? { tree.expand(path: path).map(LiveClient.dir) }
    func collapse(_ path: String) { tree.collapse(path: path) }
    func refresh() { tree.refresh() }
    func loadMore(_ path: String) async throws -> FileDir? {
        do { return try await tree.loadMore(path: path).map(LiveClient.dir) } catch { throw LiveClient.error(error) }
    }
    func next() async -> FileTreeEvent? {
        guard let e = await tree.next() else { return nil }
        switch e {
        case .loaded(let paths): return .loaded(paths)
        case .failed(let path, let code, let message): return .failed(path: path, code: code, message: message)
        case .reset: return .reset
        case .lagged: return .lagged
        }
    }
    func close() { tree.close() }
}

final class LiveFileWatch: FileWatchHandle, @unchecked Sendable {
    let watch: FileWatch
    init(_ w: FileWatch) { watch = w }

    func next() async -> FileWatchEvent? {
        guard let e = await watch.next() else { return nil }
        switch e {
        case .changed(_, let stat): return .changed(stat.map(LiveClient.stat))
        case .closed(let reason): return .closed(reason)
        case .lagged: return .lagged
        }
    }
    func close() { watch.close() }
}
