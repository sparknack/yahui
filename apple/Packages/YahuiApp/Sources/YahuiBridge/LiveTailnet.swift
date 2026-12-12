import AppState
import Foundation
import YahuiKit

/// The device's own Tailscale node in the client library (docs/02-gateway/02.09). One per process: the
/// library dials through it by itself once it is running, for every hub connection and every pairing.
public struct LiveTailnet: TailnetNode {
    public init() {}

    public var available: Bool { tailnetAvailable() }

    public func start(directory: String, hostname: String, controlURL: String) async throws {
        do { try await tailnetStart(dir: directory, hostname: hostname, controlUrl: controlURL) } catch let e as FfiError { throw Self.failure(e) }
    }

    public func stop() { tailnetStop() }

    public func status() -> TailnetInfo { Self.info(tailnetStatus()) }

    public func nextStatus(seen: Int64) async -> TailnetInfo { Self.info(await tailnetNextStatus(seen: seen)) }

    public func login() async throws {
        do { try await tailnetLogin() } catch let e as FfiError { throw Self.failure(e) }
    }

    public func logout() async throws {
        do { try await tailnetLogout() } catch let e as FfiError { throw Self.failure(e) }
    }

    public func wake() { tailnetWake() }

    static func info(_ s: TailnetStatus) -> TailnetInfo {
        TailnetInfo(seq: s.seq, state: TailnetInfo.State(word: s.state), authURL: s.authUrl, tailnet: s.tailnet, name: s.name,
                    addresses: s.addresses, keyExpiry: s.keyExpiry, error: s.error)
    }

    /// The node's own message: the library reports the node's failures as `Internal`.
    static func failure(_ e: FfiError) -> TailnetFailure {
        if case .Internal(let message) = e { return TailnetFailure(message: message) }
        return TailnetFailure(message: "\(e)")
    }
}
