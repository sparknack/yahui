import Foundation

// The device's own Tailscale node (docs/02-gateway/02.09): one per process, in the client library,
// which dials hubs' tailnet addresses through it by itself once it is `running`. The app only starts,
// stops and follows it; it never dials and never reads the node's files. Foundation only.

/// The node's status as the library reports it.
public struct TailnetInfo: Equatable, Sendable {
    public enum State: String, Equatable, Sendable {
        /// Not turned on, or stopped.
        case off
        /// Started; no answer from the control server yet.
        case starting
        /// Waits for the user to sign in (`authURL`).
        case needsLogin = "needs_login"
        /// Signed in; the tailnet's admin must approve the device.
        case needsApproval = "needs_approval"
        /// In the tailnet (`tailnet`, `name`, `addresses`).
        case running

        /// The library's word; one this build does not know reads as starting.
        public init(word: String) { self = State(rawValue: word) ?? .starting }
    }

    /// Changes with every change of the status (`TailnetNode.nextStatus` waits for that).
    public var seq: Int64
    public var state: State
    /// The sign-in page (`needs_login`).
    public var authURL: String
    /// The tailnet's name (`example.ts.net`).
    public var tailnet: String
    /// This device's name in the tailnet (`yahui-phone.example.ts.net`).
    public var name: String
    public var addresses: [String]
    /// When the node key expires (RFC 3339), when it does.
    public var keyExpiry: String?
    /// The node's own last failure (not a dial's), in its words; empty when none.
    public var error: String

    public init(seq: Int64 = 0, state: State = .off, authURL: String = "", tailnet: String = "", name: String = "",
                addresses: [String] = [], keyExpiry: String? = nil, error: String = "") {
        self.seq = seq; self.state = state; self.authURL = authURL; self.tailnet = tailnet; self.name = name
        self.addresses = addresses; self.keyExpiry = keyExpiry; self.error = error
    }

    /// The device's name without the tailnet's domain (`yahui-phone`).
    public var shortName: String { name.split(separator: ".").first.map(String.init) ?? name }

    /// The address shown: the IPv4 one when there is one.
    public var address: String? { addresses.first { !$0.contains(":") } ?? addresses.first }
}

/// A node call that failed, in the node's words.
public struct TailnetFailure: Error, Equatable, Sendable {
    public var message: String
    public init(message: String) { self.message = message }
}

/// The node: the client library in the app (YahuiBridge's `LiveTailnet`), a fake in tests. The calls that
/// may wait on the node are async; the others return at once.
public protocol TailnetNode: Sendable {
    /// This build has the node (not a Mac or test build).
    var available: Bool { get }
    /// Starts it with its state in `directory`, named `hostname` in the tailnet; `controlURL` empty:
    /// Tailscale's control server. Nothing when it runs already. Throws `TailnetFailure`.
    func start(directory: String, hostname: String, controlURL: String) async throws
    /// Stops it at once (closed in the background); its identity stays in its directory.
    func stop()
    /// The status now, at once.
    func status() -> TailnetInfo
    /// The status once its `seq` differs from `seen`, else the current one after about 30 s.
    func nextStatus(seen: Int64) async -> TailnetInfo
    /// Asks for a new sign-in page (it comes in the status). Throws `TailnetFailure`.
    func login() async throws
    /// Leaves the tailnet; the node then waits for a sign-in. Throws `TailnetFailure`.
    func logout() async throws
    /// Rebinds its sockets and looks at its links again (back from the background, a network change); at once.
    func wake()
}
