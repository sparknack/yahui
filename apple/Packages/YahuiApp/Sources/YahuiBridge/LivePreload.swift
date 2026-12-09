import AppState
import Foundation
import Network
import YahuiKit

extension LiveClient {
    /// A preload watch (03.03 §8.2): the surface view, `preload: true`, as deep as the ordinary watch
    /// (`ConversationPaging.first`, five screens), at least `limit`. The library ends it for good on
    /// `evicted` or `resource_limit` (`ConversationEvent.closed`).
    public func preloadConversation(machineId: String, conversationId: String, limit: UInt32) throws -> any ConversationHandle {
        let depth = max(limit, ConversationPaging.first(visibleHeight: Self.visibleHeight()))
        return LiveConversation(try client.watchConversation(machineId: machineId, conversationId: conversationId, limit: depth,
                                                             view: .surface, preload: true, trace: nil))
    }
}

/// The system's network as preloading sees it (`PreloadNetwork`): unmetered,
/// metered (an expensive interface or Low Data Mode) or offline. Reports on
/// the main actor, the first time when the monitor starts.
public final class PreloadNetworkMonitor: @unchecked Sendable {
    private let monitor = NWPathMonitor()

    public init(_ report: @escaping @MainActor @Sendable (PreloadNetwork) -> Void) {
        monitor.pathUpdateHandler = { path in
            let n = PreloadNetwork.of(satisfied: path.status == .satisfied, expensive: path.isExpensive, constrained: path.isConstrained)
            Task { @MainActor in report(n) }
        }
        monitor.start(queue: DispatchQueue(label: "yahui.preload.path"))
    }

    deinit { monitor.cancel() }
}
