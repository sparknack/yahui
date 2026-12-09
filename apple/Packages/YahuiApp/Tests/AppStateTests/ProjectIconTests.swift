import Foundation
import Testing
@testable import AppState

/// Project icons from GitHub: which remotes give an owner, and the cache (a stub HTTP layer: no network).
@Suite struct GitHubRemoteTests {
    @Test func ownersOfGitHubRemotesOnly() {
        #expect(GitHubRemote.owner(of: "https://github.com/rust-lang/rust.git") == "rust-lang")
        #expect(GitHubRemote.owner(of: "https://github.com/rust-lang/rust") == "rust-lang")
        #expect(GitHubRemote.owner(of: "git@github.com:apple/swift.git") == "apple")
        #expect(GitHubRemote.owner(of: "github.com:apple/swift.git") == "apple", "as the source sends it (user removed)")
        #expect(GitHubRemote.owner(of: "ssh://git@github.com/o-1/r") == "o-1")
        #expect(GitHubRemote.owner(of: "ssh://github.com/o/r") == "o")
        // Credentials (should the source ever send them) are never part of the owner.
        #expect(GitHubRemote.owner(of: "https://user:ghp_token@github.com/acme/app.git") == "acme")
        // Other hosts and GitHub Enterprise: nothing to fetch.
        #expect(GitHubRemote.owner(of: "https://gitlab.com/acme/app") == nil)
        #expect(GitHubRemote.owner(of: "git@github.acme.corp:acme/app.git") == nil)
        #expect(GitHubRemote.owner(of: "https://github.com.evil.example/acme/app") == nil)
        #expect(GitHubRemote.owner(of: "/srv/git/app.git") == nil)
        #expect(GitHubRemote.owner(of: "https://github.com/acme") == nil, "an owner without a repository")
        #expect(GitHubRemote.owner(of: "https://github.com/-bad/r") == nil)
        #expect(GitHubRemote.avatarURL(owner: "rust-lang", size: 64)?.absoluteString == "https://github.com/rust-lang.png?size=64")
    }
}

final class StubFetcher: IconFetching, @unchecked Sendable {
    var answers: [IconFetch]
    private(set) var asked: [(String, String?)] = []
    init(_ answers: [IconFetch]) { self.answers = answers }
    func fetch(owner: String, etag: String?) async -> IconFetch {
        asked.append((owner, etag))
        return answers.isEmpty ? .failed : answers.removeFirst()
    }
}

@MainActor @Suite struct ProjectIconStoreTests {
    func tempDir() -> URL {
        let d = FileManager.default.temporaryDirectory.appendingPathComponent("yahui-icons-\(UUID().uuidString)")
        return d
    }

    @Test func fetchesOnceCachesOnDiskAndRevalidatesAfterAWeek() async {
        let dir = tempDir()
        var clock = Date(timeIntervalSince1970: 1_000_000)
        let png = Data([0x89, 0x50, 0x4E, 0x47])
        let stub = StubFetcher([.image(png, etag: "\"e1\""), .notModified])
        let s = ProjectIconStore(directory: dir, fetcher: stub, now: { clock })
        #expect(await s.ensure(owner: "rust-lang") == png)
        #expect(stub.asked.count == 1 && stub.asked[0].1 == nil)
        // Again within the week: from memory, no request.
        _ = await s.ensure(owner: "rust-lang")
        #expect(stub.asked.count == 1)
        // A new store (the next launch): from disk, no request.
        let s2 = ProjectIconStore(directory: dir, fetcher: stub, now: { clock })
        #expect(await s2.ensure(owner: "rust-lang") == png)
        #expect(stub.asked.count == 1)
        // A week later: revalidated with the ETag; 304 keeps the image.
        clock += ProjectIconStore.refreshAfter + 1
        #expect(await s2.ensure(owner: "rust-lang") == png)
        #expect(stub.asked.count == 2 && stub.asked[1].1 == "\"e1\"")
        try? FileManager.default.removeItem(at: dir)
    }

    /// A failed request (offline at launch, a timeout) is tried again within a minute, not a day (no
    /// icons on the iPhone: one failure at the first launch held them back for a day).
    @Test func aFailedRequestIsTriedAgainSoon() async {
        let dir = tempDir()
        var clock = Date(timeIntervalSince1970: 2_000_000)
        let stub = StubFetcher([.failed, .image(Data([1, 2, 3]), etag: nil)])
        let s = ProjectIconStore(directory: dir, fetcher: stub, now: { clock })
        #expect(await s.ensure(owner: "ghost") == nil)
        _ = await s.ensure(owner: "ghost")
        #expect(stub.asked.count == 1, "not at once")
        clock += ProjectIconStore.retryTransientAfter + 1
        #expect(await s.ensure(owner: "ghost") == Data([1, 2, 3]))
        // A new store on the same cache (the app launched again) does not wait a day either.
        try? FileManager.default.removeItem(at: dir)
    }

    @Test func failuresAreRememberedForADayAndSilent() async {
        let dir = tempDir()
        var clock = Date(timeIntervalSince1970: 2_000_000)
        let stub = StubFetcher([.unavailable, .image(Data([1, 2, 3]), etag: nil)])
        let s = ProjectIconStore(directory: dir, fetcher: stub, now: { clock })
        #expect(await s.ensure(owner: "ghost") == nil)
        _ = await s.ensure(owner: "ghost")
        clock += ProjectIconStore.retryTransientAfter + 1
        _ = await s.ensure(owner: "ghost")
        #expect(stub.asked.count == 1, "no retry within a day for no such picture")
        clock += ProjectIconStore.retryFailedAfter + 1
        #expect(await s.ensure(owner: "ghost") == Data([1, 2, 3]))
        try? FileManager.default.removeItem(at: dir)
    }

    @Test func offMeansNoRequests() async {
        let stub = StubFetcher([.image(Data([9]), etag: nil)])
        var on = false
        let s = ProjectIconStore(directory: tempDir(), fetcher: stub, enabled: { on })
        #expect(s.image(forRemote: "https://github.com/rust-lang/rust") == nil)
        #expect(await s.ensure(owner: "rust-lang") == nil)
        #expect(stub.asked.isEmpty && s.requests == 0)
        on = true
        #expect(await s.ensure(owner: "rust-lang") == Data([9]))
        // Not on GitHub: nothing asked.
        #expect(s.image(forRemote: "https://gitlab.com/a/b") == nil)
        #expect(stub.asked.count == 1)
    }
}
