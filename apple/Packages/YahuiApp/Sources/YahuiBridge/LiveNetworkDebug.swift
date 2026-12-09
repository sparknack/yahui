import AppState
import Foundation
import YahuiKit

// Network Debug over YahuiKit: the library's report feed (JSON) behind
// AppState's `NetworkDebugStream`. The window decodes and lays it out.

extension LiveClient: NetworkDebugSource {
    public func openNetworkDebug(intervalMs: UInt32) -> any NetworkDebugStream {
        LiveNetworkDebugStream(feed: client.networkDebug(intervalMs: intervalMs))
    }
}

final class LiveNetworkDebugStream: NetworkDebugStream, @unchecked Sendable {
    private let feed: NetworkDebugFeed

    init(feed: NetworkDebugFeed) { self.feed = feed }

    func next() async -> String? { await feed.next() }

    func reset() async throws { try await feed.reset() }

    func close() { feed.close() }

    deinit { feed.close() }
}
