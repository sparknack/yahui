import Foundation

/// Where the paired invites live (the Keychain in the app, memory in tests).
/// The text holds device private keys: it is never logged or shown.
public protocol InviteVault: AnyObject {
    func load() -> String?
    func save(_ text: String) throws
    func clear()
}

public final class MemoryVault: InviteVault {
    public var text: String?
    public init(_ text: String? = nil) { self.text = text }
    public func load() -> String? { text }
    public func save(_ text: String) throws { self.text = text }
    public func clear() { text = nil }
}

/// What the app may show of one credential (no key).
public struct InviteSummary: Equatable, Sendable, Identifiable {
    public var gatewayId: String
    public var deviceId: String
    public var addresses: [String]
    public var readOnly: Bool
    public var id: String { "\(gatewayId)/\(deviceId)" }
}

public enum PairingError: Error, Equatable, Sendable {
    case empty
    case notJSON
    case missing(String)

    public var message: String {
        switch self {
        case .empty: "Paste a hub credential (`yahui-gateway hub device add --generate-key`)."
        case .notJSON: "This is not a hub credential. Phones pair with the Mac's pairing code instead."
        case .missing(let f): "This credential has no \(f)."
        }
    }
}

/// Pairing with an invite (paste for now, QR later): the text is checked,
/// merged with the invites already paired (one per hub and device; a new
/// invite for the same device replaces the old one) and kept in the vault.
public enum Pairing {
    static let required = ["gateway_id", "addresses", "cert_sha256", "device_id", "device_key"]

    /// The invite objects of a text: a JSON array, one object, or one object per line.
    static func objects(_ text: String) throws(PairingError) -> [[String: Any]] {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { throw .empty }
        let any: [Any]
        if let a = try? JSONSerialization.jsonObject(with: Data(t.utf8)) as? [Any] {
            any = a
        } else if let o = try? JSONSerialization.jsonObject(with: Data(t.utf8)) as? [String: Any] {
            any = [o]
        } else {
            var lines: [Any] = []
            for l in t.split(whereSeparator: \.isNewline) where !l.trimmingCharacters(in: .whitespaces).isEmpty {
                guard let o = try? JSONSerialization.jsonObject(with: Data(l.utf8)) else { throw .notJSON }
                lines.append(o)
            }
            any = lines
        }
        let objects = any.compactMap { $0 as? [String: Any] }
        guard !objects.isEmpty, objects.count == any.count else { throw .notJSON }
        for o in objects {
            for f in required where o[f] == nil { throw .missing(f.replacingOccurrences(of: "_", with: " ")) }
            // A machine hub reached only through the relay has no direct address.
            guard let a = o["addresses"] as? [String], !a.isEmpty || hasRelay(o) else { throw .missing("address") }
        }
        return objects
    }

    /// The record names a relay (`relay {u, t, i}`, the library's shape).
    static func hasRelay(_ o: [String: Any]) -> Bool {
        guard let r = o["relay"] as? [String: Any], let u = r["u"] as? String, let i = r["i"] as? String else { return false }
        return !u.isEmpty && !i.isEmpty
    }

    /// The relay of a kept record (for tests and Settings: never the credential itself).
    public static func relayURL(_ text: String, gatewayId: String) -> String? {
        guard let all = try? objects(text), let o = all.first(where: { ($0["gateway_id"] as? String) == gatewayId }),
              let r = o["relay"] as? [String: Any] else { return nil }
        return r["u"] as? String
    }

    /// Checks an invite text and returns what may be shown of it.
    public static func summaries(_ text: String) throws(PairingError) -> [InviteSummary] {
        try objects(text).map(summary)
    }

    static func summary(_ o: [String: Any]) -> InviteSummary {
        InviteSummary(gatewayId: o["gateway_id"] as? String ?? "", deviceId: o["device_id"] as? String ?? "",
                      addresses: o["addresses"] as? [String] ?? [], readOnly: (o["permission"] as? String) == "read")
    }

    /// The invites already kept plus the new ones, as the JSON array the
    /// client library reads (sorted keys; the new invite wins for its hub and device).
    public static func merged(existing: String?, adding text: String) throws(PairingError) -> String {
        let new = try objects(text)
        var out: [[String: Any]] = []
        if let existing, let old = try? objects(existing) { out = old }
        for o in new {
            let key = summary(o).id
            out.removeAll { summary($0).id == key }
            out.append(o)
        }
        guard let d = try? JSONSerialization.data(withJSONObject: out, options: [.sortedKeys, .withoutEscapingSlashes]) else { throw .notJSON }
        return String(decoding: d, as: UTF8.self)
    }

    /// The kept invites without one hub (Settings › Machines › Forget), and
    /// without the machine hubs whose credential came through that hub's
    /// directory (`manager`): a machine another Mac also manages comes back
    /// with that Mac's credential on its next connection.
    public static func removing(gatewayId: String, from text: String) -> String? {
        guard let all = try? objects(text) else { return nil }
        let kept = all.filter {
            ($0["gateway_id"] as? String) != gatewayId && ($0["manager"] as? String) != gatewayId
        }
        guard !kept.isEmpty, let d = try? JSONSerialization.data(withJSONObject: kept, options: [.sortedKeys, .withoutEscapingSlashes]) else { return nil }
        return String(decoding: d, as: UTF8.self)
    }
}
