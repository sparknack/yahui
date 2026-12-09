import Foundation
import YahuiKit

/// Pairing through the client library (docs/02-gateway/02.07): the library
/// makes this device's key pair, proves the one-time code to the Mac over
/// TLS pinned to the code's fingerprint and returns the credential. The
/// credential holds the private key: callers put it in the Keychain only.
public enum LivePairing {
    /// The outcome: the credential JSON, or a failure code (`not_pairing`,
    /// `expired`, `used`, `cancelled`, `unknown`, `too_many_attempts`,
    /// `unreachable`, `wrong_hub`, `other`) with the library's detail.
    public enum Outcome: Sendable {
        case paired(credential: String)
        case failed(code: String, detail: String)
    }

    /// `waiting` is told (once, with the Mac's timeout in seconds) when the claim waits for the owner's
    /// approval on the Mac (a pairing through the relay; `PairingAttempt` is polled meanwhile).
    public static func pair(text: String, deviceName: String, kind: String, platform: String = "apple-ios",
                            waiting: (@Sendable (Int) -> Void)? = nil) async -> Outcome {
        var config = defaultClientConfig()
        config.platform = platform
        let attempt = PairingAttempt()
        let watch = Task {
            while !Task.isCancelled {
                if attempt.waitingForApproval() {
                    waiting?(Int(attempt.approvalTimeoutSecs()))
                    return
                }
                try? await Task.sleep(nanoseconds: 250_000_000)
            }
        }
        defer { watch.cancel() }
        do {
            let invite = try await attempt.pair(text: text, name: deviceName, kind: kind, config: config)
            return .paired(credential: LiveClient.credentialJSON(invite))
        } catch let e as PairingError {
            switch e {
            case .NotPairing(let m): return .failed(code: "not_pairing", detail: m)
            case .Expired: return .failed(code: "expired", detail: "")
            case .Invalid(let reason): return .failed(code: reason, detail: "")
            case .Unreachable(let m): return .failed(code: "unreachable", detail: m)
            case .WrongHub: return .failed(code: "wrong_hub", detail: "")
            case .Other(let m): return .failed(code: "other", detail: m)
            }
        } catch {
            return .failed(code: "other", detail: "\(error)")
        }
    }
}
