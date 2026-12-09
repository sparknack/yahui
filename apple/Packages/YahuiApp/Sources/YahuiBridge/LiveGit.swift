import AppState
import Foundation
import YahuiFFI

// The git API over YahuiKit (docs/01-overview/01.05-changes.md).

extension LiveClient: GitAPI {
    static func version(_ v: FileVersionRecord) -> GitVersion {
        switch v {
        case .worktree: return .worktree
        case .index: return .index
        case .head: return .head
        case .mergeBase(let b): return .mergeBase(b)
        case .commit(let c): return .commit(c)
        }
    }

    static func version(_ v: GitVersion) -> FileVersionRecord {
        switch v {
        case .worktree: return .worktree
        case .index: return .index
        case .head: return .head
        case .mergeBase(let b): return .mergeBase(base: b)
        case .commit(let c): return .commit(commit: c)
        }
    }

    static func side(_ s: GitSideRecord) -> GitSide { GitSide(version: version(s.version), path: s.path) }

    static func file(_ f: ChangedFileRecord) -> ChangedFile {
        ChangedFile(path: f.path, oldPath: f.oldPath, section: f.section, status: f.status, additions: f.additions, deletions: f.deletions,
                    binary: f.binary, submodule: f.submodule, size: f.size, old: f.old.map(side), new: f.new.map(side))
    }

    static func status(_ s: GitStatusRecord) -> GitStatus {
        let r = s.repo
        return GitStatus(root: s.root.dir, comparison: s.comparison,
                         repo: GitRepoState(topLevel: r.topLevel, prefix: r.prefix, head: r.head, branch: r.branch, detached: r.detached,
                                            unborn: r.unborn, upstream: r.upstream, ahead: r.ahead, behind: r.behind, operation: r.operation),
                         stamp: s.stamp,
                         base: GitBase(requested: s.base.requested, ref: s.base.refName, mergeBase: s.base.mergeBase, unavailable: s.base.unavailable),
                         counts: GitCounts(uncommitted: s.counts.uncommitted, conflicted: s.counts.conflicted, staged: s.counts.staged,
                                           unstaged: s.counts.unstaged, untracked: s.counts.untracked, branch: s.counts.branch),
                         files: s.files.map(file), total: s.total, truncated: s.truncated)
    }

    static func content(_ c: SideContentRecord) -> SideContent {
        SideContent(image: c.image, text: c.text, data: c.data, mime: c.mime, size: c.size, revision: c.revision, commit: c.commit)
    }

    static func sideState(_ s: SideStateRecord) -> SideState {
        switch s {
        case .absent: return .absent
        case .loaded(let c): return .loaded(content(c))
        case .unavailable(let code, let message): return .unavailable(code: code, message: message)
        }
    }

    static func load(_ l: FileLoadRecord) -> FileLoad {
        switch l {
        case .loading: return .loading
        case .loaded(let d): return .loaded(FileDiff(file: file(d.file), old: sideState(d.old), new: sideState(d.new), stamp: d.stamp))
        case .failed(let code, let message): return .failed(code: code, message: message)
        }
    }

    static func patch(_ p: GitPatchRecord) -> GitPatch { GitPatch(patch: p.patch, size: p.size, truncated: p.truncated, binary: p.binary) }

    public func changes(machineId: String, workspaceId: String) -> (any ChangesHandle)? {
        LiveChanges(client.changes(machineId: machineId, scope: .workspace(workspaceId: workspaceId)))
    }

    public func readSide(machineId: String, workspaceId: String, side: GitSide) async throws -> SideContent {
        do {
            return Self.content(try await client.gitReadSide(machineId: machineId, scope: .workspace(workspaceId: workspaceId),
                                                             side: GitSideRecord(version: Self.version(side.version), path: side.path)))
        } catch { throw Self.error(error) }
    }

    public func gitDiff(machineId: String, workspaceId: String, file: ChangedFile, mergeBase: String?) async throws -> GitPatch {
        do {
            return Self.patch(try await client.gitDiff(machineId: machineId, scope: .workspace(workspaceId: workspaceId), path: file.path,
                                                       oldPath: file.oldPath, section: file.section, mergeBase: mergeBase))
        } catch { throw Self.error(error) }
    }
}

final class LiveChanges: ChangesHandle, @unchecked Sendable {
    let changes: Changes
    init(_ c: Changes) { changes = c }

    func status() -> GitStatus? { changes.status().map(LiveClient.status) }
    func loading() -> Bool { changes.loading() }
    func load() { changes.load() }
    func setComparison(_ comparison: String, base: String?) { changes.setComparison(comparison: comparison, base: base) }
    func file(section: String, path: String) -> FileLoad? { changes.file(section: section, path: path).map(LiveClient.load) }
    func open(section: String, path: String) -> FileLoad? { changes.open(section: section, path: path).map(LiveClient.load) }
    func prefetch(_ count: UInt32) { changes.prefetch(count: count) }
    func patch(section: String, path: String) async throws -> GitPatch {
        do { return LiveClient.patch(try await changes.patch(section: section, path: path)) } catch { throw LiveClient.error(error) }
    }
    func next() async -> ChangesEvent? {
        guard let e = await changes.next() else { return nil }
        switch e {
        case .loaded: return .loaded
        case .failed(let code, let message): return .failed(code: code, message: message)
        case .fileLoaded(let section, let path): return .fileLoaded(section: section, path: path)
        case .fileFailed(let section, let path, let code, let message): return .fileFailed(section: section, path: path, code: code, message: message)
        case .reset: return .reset
        case .lagged: return .lagged
        }
    }
    func close() { changes.close() }
}
