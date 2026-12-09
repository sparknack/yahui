import AppState
import Foundation
import YahuiFFI

// The forwarding API over YahuiKit (docs/01-overview/01.06-forwarding.md).

extension LiveClient: ForwardAPI {
    static func forward(_ f: ForwardRecord) -> ForwardInfo {
        let state: ForwardState
        switch f.state {
        case .starting: state = .starting
        case .active: state = .active
        case .reconnecting: state = .reconnecting
        case .stopped: state = .stopped
        case .failed(let r): state = .failed(r)
        }
        return ForwardInfo(id: f.id, machineId: f.machineId, remotePort: f.remotePort, localPort: f.localPort, localUrl: f.localUrl,
                           state: state, openConnections: f.openConnections, totalConnections: f.totalConnections,
                           bytesIn: f.bytesIn, bytesOut: f.bytesOut, lastErrorCode: f.lastErrorCode, lastError: f.lastError)
    }

    public func linkPlan(url: String, machineIsLocal: Bool) -> LinkPlan {
        let p = YahuiFFI.linkPlan(url: url, machineIsLocal: machineIsLocal)
        return LinkPlan(forward: p.forward, remotePort: p.remotePort, url: p.url)
    }

    public func linkRewrite(url: String, localPort: UInt16) -> String? { YahuiFFI.linkRewrite(url: url, localPort: localPort) }

    public func openLink(machineId: String, url: String, machineIsLocal: Bool) async throws -> LinkOpen {
        do {
            switch try await client.openLink(machineId: machineId, url: url, machineIsLocal: machineIsLocal) {
            case .asIs(let u): return .asIs(u)
            case .forwarded(let u, let f): return .forwarded(u, Self.forward(f))
            }
        } catch { throw Self.error(error) }
    }

    public func forwardOpen(machineId: String, remotePort: UInt16) async throws -> ForwardInfo {
        do { return Self.forward(try await client.forwardOpen(machineId: machineId, remotePort: remotePort, localPort: nil)) } catch { throw Self.error(error) }
    }

    public func forwardList() -> [ForwardInfo] { client.forwardList().map(Self.forward) }
    public func forwardStop(id: String) -> Bool { client.forwardStop(id: id) }
    public func forwardEvents() -> (any ForwardFeedHandle)? { LiveForwardFeed(client.forwardEvents()) }
}

final class LiveForwardFeed: ForwardFeedHandle, @unchecked Sendable {
    let feed: ForwardFeed
    init(_ f: ForwardFeed) { feed = f }
    func next() async -> ForwardInfo?? {
        guard let e = await feed.next() else { return nil }
        switch e {
        case .changed(let f): return .some(LiveClient.forward(f))
        case .lagged: return .some(nil)
        }
    }
    func close() { feed.close() }
}
