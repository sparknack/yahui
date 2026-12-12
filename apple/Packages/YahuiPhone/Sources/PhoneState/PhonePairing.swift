import AppState
import Foundation
import Observation

// Pairing this iPhone or iPad with a Mac (docs/02-gateway/02.07): the
// pairing text comes from the camera, from a still image (Photos, Files, a
// screenshot: how the Simulator is tested) or from a paste. It is read
// here, then handed to the client library, which makes the key pair and
// proves the code to the Mac; the credential it returns goes to the
// Keychain. Foundation only: tested on Linux.

/// What a pairing text says (the hub's `PairingPayload`; no secret except
/// the one-time code, which is never shown).
public struct PairingPreview: Equatable, Sendable {
    public var gatewayId: String
    public var hubName: String
    public var certSha256: String
    public var addresses: [String]
    public var expiresAt: Date
    /// The relay the Mac also waits at for this code (`r`; docs 02.08 "Pairing through the relay"):
    /// a pairing through it waits for the owner's approval on the Mac. Nil: direct addresses only.
    public var relayURL: String?

    public init(gatewayId: String, hubName: String, certSha256: String, addresses: [String], expiresAt: Date, relayURL: String? = nil) {
        self.gatewayId = gatewayId; self.hubName = hubName; self.certSha256 = certSha256
        self.addresses = addresses; self.expiresAt = expiresAt; self.relayURL = relayURL
    }

    /// Where the Mac is reached, for the confirmation line ("192.0.2.10, test-mac.local", and "your
    /// relay" when the code names one).
    public var places: [String] { addresses.map(DeviceRoute.host) + (relayURL == nil ? [] : [PL10n.t("pairing.viaRelay")]) }

    /// The code names a tailnet address (100.64.0.0/10, fd7a:115c:a1e0::/48, `*.ts.net`): one the
    /// device's own Tailscale node dials once it runs.
    public var hasTailnetAddress: Bool { addresses.contains { NetRouteClass.kind(address: $0) == .tailscale } }

    /// Reads `yahui-pair:1:<base64url JSON>` (whitespace ignored, so a
    /// wrapped paste works). Nil for anything else.
    public static func parse(_ text: String) -> PairingPreview? {
        let t = text.filter { !$0.isWhitespace }
        guard t.hasPrefix(prefix) else { return nil }
        var b64 = String(t.dropFirst(prefix.count)).replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        while b64.count % 4 != 0 { b64 += "=" }
        guard let data = Data(base64Encoded: b64),
              let o = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let g = o["g"] as? String, !g.isEmpty,
              let f = o["f"] as? String, f.count == 64,
              let c = o["c"] as? String, !c.isEmpty,
              let e = (o["e"] as? NSNumber)?.doubleValue
        else { return nil }
        let a = o["a"] as? [String] ?? []
        let r = (o["r"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        // A code may name no direct address when it names a relay.
        guard !a.isEmpty || r != nil else { return nil }
        return PairingPreview(gatewayId: g, hubName: o["n"] as? String ?? "", certSha256: f, addresses: a,
                              expiresAt: Date(timeIntervalSince1970: e), relayURL: r)
    }

    public static let prefix = "yahui-pair:1:"

    /// Whether a text looks like a pairing text at all (to offer the
    /// pasteboard's content without reading it in full).
    public static func looksLike(_ text: String) -> Bool {
        text.trimmingCharacters(in: .whitespacesAndNewlines).hasPrefix(prefix)
    }
}

/// Why pairing failed, in the phone's words.
public enum PhonePairingFailure: Error, Equatable, Sendable {
    /// Not a Yahui pairing code.
    case notPairing
    case expired
    /// Already used.
    case used
    /// Closed on the Mac before it was used.
    case withdrawn
    /// The Mac does not know the code (another Mac, or long gone).
    case unknownCode
    case tooManyAttempts
    /// No address answered.
    case unreachable(String)
    /// Something answered that is not the Mac of the code.
    case wrongMac
    /// The owner declined this device on the Mac (a pairing through the relay).
    case declined
    /// The Mac's owner did not answer in time.
    case notApproved
    case other(String)

    public var title: String {
        switch self {
        case .notPairing: PL10n.t("pairing.error.notPairing")
        case .expired: PL10n.t("pairing.error.expired")
        case .used: PL10n.t("pairing.error.used")
        case .withdrawn: PL10n.t("pairing.error.withdrawn")
        case .unknownCode: PL10n.t("pairing.error.unknown")
        case .tooManyAttempts: PL10n.t("pairing.error.tooMany")
        case .unreachable: PL10n.t("pairing.error.unreachable")
        case .wrongMac: PL10n.t("pairing.error.wrongMac")
        case .declined: PL10n.t("pairing.error.declined")
        case .notApproved: PL10n.t("pairing.error.notApproved")
        case .other: PL10n.t("pairing.error.other")
        }
    }

    public var remedy: String {
        switch self {
        case .notPairing: PL10n.t("pairing.remedy.notPairing")
        case .expired, .used, .withdrawn, .unknownCode: PL10n.t("pairing.remedy.newCode")
        case .tooManyAttempts: PL10n.t("pairing.remedy.wait")
        // The library says what applies: through the relay too when the code names one.
        case .unreachable(let d): d.contains("relay") ? d : PL10n.t("pairing.remedy.unreachable")
        case .wrongMac: PL10n.t("pairing.remedy.wrongMac")
        case .declined: PL10n.t("pairing.remedy.declined")
        case .notApproved: PL10n.t("pairing.remedy.newCode")
        case .other(let m): m
        }
    }

    /// From the library's error (`PairingError` of YahuiKit, as a code and text).
    public static func from(code: String, detail: String) -> PhonePairingFailure {
        switch code {
        case "not_pairing": .notPairing
        case "expired": .expired
        case "used": .used
        case "cancelled": .withdrawn
        case "unknown": .unknownCode
        case "too_many_attempts": .tooManyAttempts
        case "unreachable": .unreachable(detail)
        case "wrong_hub": .wrongMac
        case "declined": .declined
        case "timeout": .notApproved
        default: .other(detail)
        }
    }
}

/// Pairs with a text: the client library in the app, a fake in tests.
/// Returns the credential (JSON with the device key) to keep.
public protocol DevicePairing: Sendable {
    func pair(text: String, deviceName: String, kind: String) async -> Result<String, PhonePairingFailure>
    /// The same, telling `waiting` (with the Mac's timeout in seconds) once the claim waits for the
    /// owner's approval on the Mac (a pairing through the relay).
    func pair(text: String, deviceName: String, kind: String,
              waiting: @escaping @Sendable (Int) -> Void) async -> Result<String, PhonePairingFailure>
}

extension DevicePairing {
    public func pair(text: String, deviceName: String, kind: String,
                     waiting: @escaping @Sendable (Int) -> Void) async -> Result<String, PhonePairingFailure> {
        await pair(text: text, deviceName: deviceName, kind: kind)
    }
}

/// The pairing screen: enter a code (scan, image, paste), confirm what it
/// names, pair, then done or what went wrong.
@MainActor @Observable public final class PhonePairingFlow {
    public enum Phase: Equatable {
        /// Scan, Choose Image, Paste.
        case entry
        case pairing(PairingPreview)
        /// The Mac's owner is asked to allow this device (through the relay), at most `seconds`.
        case waiting(PairingPreview, seconds: Int)
        case paired(hubName: String)
        case failed(PhonePairingFailure)
    }

    public private(set) var phase: Phase = .entry
    /// Something read from an image or the camera was not a pairing code.
    public private(set) var notice: String?
    @ObservationIgnored let pairer: any DevicePairing
    @ObservationIgnored let save: (String) throws -> Void
    /// The name the Mac will show for this device (editable before pairing).
    public var deviceName: String
    @ObservationIgnored let proposedName: String
    @ObservationIgnored let kind: String
    @ObservationIgnored let now: () -> Date
    /// The state of this build's Tailscale node; nil without one (`TailnetSettings.nodeState`).
    @ObservationIgnored let tailnetState: () -> TailnetInfo.State?
    /// The longest a pairing waits for a node that is still starting (`submit`).
    @ObservationIgnored let nodeStartLimit: Duration
    /// The code of the last pairing: Try Again dials it again, also after a visit to Settings › Tailscale.
    @ObservationIgnored private var lastText: String?
    @ObservationIgnored private var lastPreview: PairingPreview?
    /// Counts pairings and `cancel`s: a wait for the node goes on only while its own is the last.
    @ObservationIgnored private var attempt = 0

    public init(pairer: any DevicePairing, deviceName: String, kind: String, now: @escaping () -> Date = Date.init,
                tailnetState: @escaping () -> TailnetInfo.State? = { nil }, nodeStartLimit: Duration = .seconds(5),
                save: @escaping (String) throws -> Void) {
        self.pairer = pairer; self.deviceName = deviceName; self.proposedName = deviceName
        self.kind = kind; self.now = now; self.tailnetState = tailnetState; self.nodeStartLimit = nodeStartLimit
        self.save = save
    }

    /// A code that reached no address and has a tailnet address, while this build's Tailscale node is off
    /// or waits for a sign-in: the failure says to turn it on and sign in, and offers its page.
    public func offersTailnet(_ f: PhonePairingFailure) -> Bool {
        guard case .unreachable = f, let p = lastPreview, let s = tailnetState(), s == .off || s == .needsLogin else {
            return false
        }
        return p.hasTailnetAddress
    }

    /// What to do about a failure: turn on Tailscale and sign in (`offersTailnet`), else (also while the
    /// node starts, waits for approval or runs) the failure's own remedy.
    public func remedy(_ f: PhonePairingFailure) -> String {
        offersTailnet(f) ? PL10n.t("pairing.remedy.tailnet") : f.remedy
    }

    /// A code from any source (camera, image, paste). Several codes found
    /// in one image: the first that is a pairing code.
    public func submit(_ texts: [String]) async {
        notice = nil
        guard let text = texts.first(where: { PairingPreview.parse($0) != nil }), let preview = PairingPreview.parse(text) else {
            if texts.isEmpty {
                notice = PL10n.t("pairing.noCode")
            } else {
                phase = .failed(.notPairing)
            }
            return
        }
        // The Mac's clock decides; a code clearly past its time is not dialled.
        if preview.expiresAt.addingTimeInterval(120) < now() {
            phase = .failed(.expired)
            return
        }
        attempt += 1
        let mine = attempt
        lastText = text
        lastPreview = preview
        phase = .pairing(preview)
        // A tailnet address goes through this build's node only once it runs: a node still starting (just
        // turned on, the app just launched) gets up to `nodeStartLimit`, then the code is dialled in
        // whatever state it reached. Closing the screen meanwhile (`cancel`) ends the pairing here.
        if preview.hasTailnetAddress, tailnetState() == .starting {
            let clock = ContinuousClock()
            let end = clock.now.advanced(by: nodeStartLimit)
            while attempt == mine, !Task.isCancelled, tailnetState() == .starting, clock.now < end {
                try? await Task.sleep(for: .milliseconds(50))
            }
            guard attempt == mine, !Task.isCancelled else {
                if attempt == mine { phase = .entry }
                return
            }
        }
        let name = String(deviceName.trimmingCharacters(in: .whitespacesAndNewlines).prefix(64))
        let result = await pairer.pair(text: text, deviceName: name.isEmpty ? proposedName : name, kind: kind) { secs in
            Task { @MainActor [weak self] in
                guard let self, case .pairing(let p) = self.phase else { return }
                self.phase = .waiting(p, seconds: secs)
            }
        }
        switch result {
        case .success(let credential):
            do {
                try save(credential)
                phase = .paired(hubName: preview.hubName.isEmpty ? PL10n.t("pairing.theMac") : preview.hubName)
            } catch {
                phase = .failed(.other(PL10n.t("pairing.keychain")))
            }
        case .failure(let f):
            // A code whose time is up is answered as closed (the Mac's `pair`
            // ends at expiry) or unknown; the phone says it has expired.
            switch f {
            case .withdrawn where preview.expiresAt <= now(), .unknownCode where preview.expiresAt <= now():
                phase = .failed(.expired)
            default:
                phase = .failed(f)
            }
        }
    }

    public func submit(_ text: String) async { await submit([text]) }

    /// Try Again (for a failure that a retry can fix: unreachable).
    public func retry() async {
        guard let t = lastText else { phase = .entry; return }
        await submit(t)
    }

    /// Back to the entry (Scan Another Code).
    public func reset() {
        phase = .entry
        notice = nil
    }

    /// The pairing screen closed (Cancel, a swipe, Esc): a pairing that still waits for the node goes no
    /// further, its code dialled to no Mac. One already handed to the pairer runs on (its credential is kept).
    public func cancel() {
        attempt += 1
        if case .pairing = phase { phase = .entry }
    }

    public var canRetry: Bool {
        if case .failed(let f) = phase, case .unreachable = f { return lastText != nil }
        return false
    }
}

// MARK: - Require Face ID

/// How the device unlocks (the lock screen's label follows it).
public enum DeviceAuth: String, Equatable, Sendable {
    case faceID, touchID, opticID, passcode

    public var name: String {
        switch self {
        case .faceID: "Face ID"
        case .touchID: "Touch ID"
        case .opticID: "Optic ID"
        case .passcode: PL10n.t("lock.passcode")
        }
    }
}

/// "Require Face ID" (default off): when on, opening the app or coming
/// back after more than a minute in the background needs Face ID, Touch ID
/// or the device passcode. While locked nothing of the machines or
/// conversations is shown, and the app-switcher snapshot is blank.
@MainActor @Observable public final class AppLock {
    public static let key = "phone.requireAuth"
    public static let delayKey = "phone.requireAuthDelay"
    /// When the requirement asks again after the app was away: at once, or
    /// after a minute in the background (the default).
    public enum Delay: String, CaseIterable, Codable, Sendable {
        case immediately, after60s
        public var seconds: TimeInterval { self == .immediately ? 0 : 60 }
        public var title: String { PL10n.t(self == .immediately ? "settings.lockImmediately" : "settings.lockAfter60") }
    }
    /// Time in the background that is forgiven (the default delay).
    public static let grace: TimeInterval = 60
    public var delay: Delay { didSet { storage.save(delay, forKey: Self.delayKey) } }

    @ObservationIgnored let storage: PreferenceStorage
    public var required: Bool {
        didSet { storage.save(required, forKey: Self.key); if !required { locked = false } }
    }
    public private(set) var locked: Bool
    /// The app is not active (inactive or background): the window shows the
    /// privacy cover so the switcher's snapshot holds nothing.
    public private(set) var covered = false
    /// An authentication is in progress (do not ask twice).
    public private(set) var authenticating = false
    public private(set) var failure: String?
    @ObservationIgnored private var backgroundedAt: Date?
    @ObservationIgnored private var wentToBackground = false

    public init(storage: PreferenceStorage) {
        self.storage = storage
        let r = storage.load(Bool.self, forKey: Self.key) ?? false
        required = r
        locked = r
        delay = storage.load(Delay.self, forKey: Self.delayKey) ?? .after60s
    }

    /// The scene became inactive or went to the background.
    public func resignActive(now: Date = Date(), background: Bool = true) {
        covered = required
        // The system's own Face ID sheet makes the app inactive: not "away".
        guard !authenticating else { return }
        if backgroundedAt == nil { backgroundedAt = now }
        if background { wentToBackground = true }
    }

    /// The scene is active again.
    public func becameActive(now: Date = Date()) {
        if required, let t = backgroundedAt {
            switch delay {
            // Immediately: any time in the background (not a pulled-down Control Center).
            case .immediately: if wentToBackground { locked = true }
            case .after60s: if now.timeIntervalSince(t) > delay.seconds { locked = true }
            }
        }
        backgroundedAt = nil
        wentToBackground = false
        covered = false
    }

    /// Asks the device to authenticate (nil: success, else why not);
    /// `authenticate` is LocalAuthentication
    /// in the app (device owner authentication: biometrics or passcode).
    public func unlock(reason: String, authenticate: (String) async -> String?) async {
        guard locked, !authenticating else { return }
        authenticating = true
        failure = nil
        if let m = await authenticate(reason) { failure = m } else { locked = false }
        authenticating = false
    }

    /// Turning the requirement on asks once, so a device that cannot
    /// authenticate does not lock itself out.
    public func setRequired(_ on: Bool, reason: String, authenticate: (String) async -> String?) async {
        guard on else { required = false; return }
        if let m = await authenticate(reason) { failure = m } else { required = true; locked = false }
    }

    /// Whether the content may be shown now.
    public var showsContent: Bool { !locked && !covered }
}
