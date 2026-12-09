import AppState
import Foundation
import Testing
@testable import PhoneState

/// The text the hub writes for a synthetic payload: the same bytes as
/// core/yahui-protocol `pairing::tests::SWIFT_FIXTURE` (the Rust test fails
/// if the hub's encoding changes). Its code is made up; no hub knows it.
let fixture = "yahui-pair:1:eyJnIjoiZ3dfMDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWYiLCJuIjoiVGVzdCBNYWMiLCJmIjoiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYiIsImEiOlsiMTkyLjAuMi4xMDo3NDQzIiwiMTAwLjY0LjAuNzo3NDQzIiwidGVzdC1tYWMubG9jYWw6NzQ0MyJdLCJjIjoiVEVTVENPREUwMDAwMDAwMDAwMDAwMDAwQUIiLCJlIjoxOTAwMDAwMDAwfQ"

final class FakePairer: DevicePairing, @unchecked Sendable {
    var result: Result<String, PhonePairingFailure> = .success(#"{"gateway_id":"gw"}"#)
    private(set) var texts: [String] = []
    private(set) var names: [String] = []
    func pair(text: String, deviceName: String, kind: String) async -> Result<String, PhonePairingFailure> {
        texts.append(text)
        names.append(deviceName)
        return result
    }
}

@Suite struct PairingPreviewTests {
    @Test func readsTheHubsPayload() throws {
        let p = try #require(PairingPreview.parse(fixture))
        #expect(p.gatewayId == "gw_0123456789abcdef0123456789abcdef")
        #expect(p.hubName == "Test Mac")
        #expect(p.certSha256 == String(repeating: "ab", count: 32))
        #expect(p.addresses == ["192.0.2.10:7443", "100.64.0.7:7443", "test-mac.local:7443"])
        #expect(p.expiresAt == Date(timeIntervalSince1970: 1_900_000_000))
        // A wrapped paste.
        let mid = fixture.index(fixture.startIndex, offsetBy: 40)
        #expect(PairingPreview.parse("  \(fixture[..<mid])\n\(fixture[mid...])\n") == p)
        #expect(PairingPreview.looksLike(" \(fixture)"))
    }

    /// A code with direct addresses only shows them (a code may also name the relay: RelayPairingTests);
    /// a code with neither is not one.
    @Test func noRelayBeforePairing() throws {
        let p = try #require(PairingPreview.parse(fixture))
        #expect(p.places == ["192.0.2.10", "100.64.0.7", "test-mac.local"])
        let none = Data(#"{"g":"gw_1","f":"\#(String(repeating: "ab", count: 32))","a":[],"c":"C","e":1}"#.utf8)
            .base64EncodedString().replacingOccurrences(of: "=", with: "")
        #expect(PairingPreview.parse("yahui-pair:1:" + none) == nil)
        // No address answered: the phone says where to be.
        #expect(PL10n.t("pairing.remedy.unreachable").hasPrefix("Pair while on the same network or Tailscale as your Mac, or set up a relay"))
    }

    @Test func refusesOtherText() {
        #expect(PairingPreview.parse("https://example.invalid") == nil)
        #expect(PairingPreview.parse("yahui-pair:1:!!!") == nil)
        #expect(PairingPreview.parse(#"{"gateway_id":"g"}"#) == nil)
        // Valid base64 of JSON missing fields.
        let partial = "yahui-pair:1:" + Data(#"{"g":"x"}"#.utf8).base64EncodedString()
        #expect(PairingPreview.parse(partial) == nil)
    }
}

/// A pairer that waits for the Mac's approval before answering (docs 02.08 "Pairing through the relay").
final class ApprovingPairer: DevicePairing, @unchecked Sendable {
    var result: Result<String, PhonePairingFailure> = .success(#"{"gateway_id":"gw"}"#)
    var release: CheckedContinuation<Void, Never>?
    func pair(text: String, deviceName: String, kind: String) async -> Result<String, PhonePairingFailure> { result }
    func pair(text: String, deviceName: String, kind: String, waiting: @escaping @Sendable (Int) -> Void) async -> Result<String, PhonePairingFailure> {
        waiting(60)
        await withCheckedContinuation { release = $0 }
        return result
    }
}

@Suite struct RelayPairingTests {
    func code(_ json: String) -> String {
        "yahui-pair:1:" + Data(json.utf8).base64EncodedString().replacingOccurrences(of: "=", with: "")
            .replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
    }

    /// A code with the relay's URL (and no direct address at all) is a pairing code; the preview says
    /// it also goes through the relay.
    @Test func aCodeMayNameOnlyTheRelay() throws {
        let f = String(repeating: "ab", count: 32)
        let p = try #require(PairingPreview.parse(code(#"{"g":"gw_1","f":"\#(f)","a":[],"r":"https://relay.example.workers.dev","k":"TICKET","c":"C","e":1900000000}"#)))
        #expect(p.relayURL == "https://relay.example.workers.dev" && p.addresses.isEmpty)
        #expect(p.places == [PL10n.t("pairing.viaRelay")])
        // Neither an address nor a relay: not a code.
        #expect(PairingPreview.parse(code(#"{"g":"gw_1","f":"\#(f)","a":[],"c":"C","e":1}"#)) == nil)
    }

    @Test func declinedAndTimeoutSayWhatHappened() {
        #expect(PhonePairingFailure.from(code: "declined", detail: "") == .declined)
        #expect(PhonePairingFailure.from(code: "timeout", detail: "") == .notApproved)
        #expect(PhonePairingFailure.declined.title == "Pairing was declined on the Mac")
        // Unreachable: the library's words when it tried the relay too; never "never goes through the relay".
        let viaRelay = PhonePairingFailure.unreachable("The Mac could not be reached, directly or through the relay. Check that the code is still shown on the Mac.")
        #expect(viaRelay.remedy.hasPrefix("The Mac could not be reached, directly or through the relay"))
        #expect(!PL10n.t("pairing.remedy.unreachable").contains("never goes through the relay"))
    }

    @MainActor @Test func waitsForTheMacsApprovalThenPairs() async {
        let pairer = ApprovingPairer()
        let flow = PhonePairingFlow(pairer: pairer, deviceName: "Test Phone", kind: "iPhone",
                                    now: { Date(timeIntervalSince1970: 1_899_999_900) }, save: { _ in })
        let run = Task { await flow.submit(fixture) }
        for _ in 0..<100 {
            if case .waiting = flow.phase { break }
            try? await Task.sleep(nanoseconds: 10_000_000)
        }
        guard case .waiting(_, let secs) = flow.phase else { Issue.record("not waiting: \(flow.phase)"); return }
        #expect(secs == 60)
        pairer.release?.resume()
        await run.value
        #expect(flow.phase == .paired(hubName: "Test Mac"))
    }
}

@MainActor @Suite struct PhonePairingFlowTests {
    func flow(_ pairer: FakePairer, now: Date = Date(timeIntervalSince1970: 1_899_999_900),
              saved: @escaping (String) throws -> Void = { _ in }) -> PhonePairingFlow {
        PhonePairingFlow(pairer: pairer, deviceName: "Test Phone", kind: "iPhone", now: { now }, save: saved)
    }

    @Test func aScannedCodePairsAndIsKept() async {
        let pairer = FakePairer()
        var kept: [String] = []
        let f = flow(pairer) { kept.append($0) }
        // An image with another code first: the pairing code is picked.
        await f.submit(["https://example.invalid", fixture])
        #expect(pairer.texts == [fixture])
        #expect(f.phase == .paired(hubName: "Test Mac"))
        #expect(kept == [#"{"gateway_id":"gw"}"#])
    }

    @Test func failuresSayWhatToDo() async {
        let pairer = FakePairer()
        pairer.result = .failure(.unreachable("timed out"))
        let f = flow(pairer)
        await f.submit(fixture)
        #expect(f.phase == .failed(.unreachable("timed out")))
        #expect(f.canRetry)
        #expect(PhonePairingFailure.unreachable("x").remedy.contains("same network"))
        pairer.result = .success("{}")
        await f.retry()
        #expect(f.phase == .paired(hubName: "Test Mac"))
        #expect(pairer.texts.count == 2)
    }

    @Test func expiredAndForeignCodesAreNotDialled() async {
        let pairer = FakePairer()
        let late = flow(pairer, now: Date(timeIntervalSince1970: 1_900_001_000))
        await late.submit(fixture)
        #expect(late.phase == .failed(.expired))
        let f = flow(pairer)
        await f.submit("hello")
        #expect(f.phase == .failed(.notPairing))
        f.reset()
        await f.submit([String]())
        #expect(f.phase == .entry)
        #expect(f.notice != nil)
        #expect(pairer.texts.isEmpty)
    }

    /// A code dialled within the grace but past its time: the Mac's `pair`
    /// has ended and answers closed (or unknown); the phone says expired.
    @Test func aClosedCodePastItsTimeReadsExpired() async {
        let pairer = FakePairer()
        pairer.result = .failure(.withdrawn)
        let late = flow(pairer, now: Date(timeIntervalSince1970: 1_900_000_030))
        await late.submit(fixture)
        #expect(pairer.texts == [fixture])
        #expect(late.phase == .failed(.expired))
        #expect(PhonePairingFailure.expired.title == "This code has expired")
        pairer.result = .failure(.unknownCode)
        await late.submit(fixture)
        #expect(late.phase == .failed(.expired))
        // Before its time, closed still means closed on the Mac.
        pairer.result = .failure(.withdrawn)
        let early = flow(pairer)
        await early.submit(fixture)
        #expect(early.phase == .failed(.withdrawn))
    }

    @Test func keychainFailureIsShown() async {
        struct Nope: Error {}
        let f = flow(FakePairer()) { _ in throw Nope() }
        await f.submit(fixture)
        guard case .failed(.other) = f.phase else { Issue.record("\(f.phase)"); return }
    }

    @Test func libraryCodesMapToFailures() {
        #expect(PhonePairingFailure.from(code: "cancelled", detail: "") == .withdrawn)
        #expect(PhonePairingFailure.from(code: "used", detail: "") == .used)
        #expect(PhonePairingFailure.from(code: "wrong_hub", detail: "") == .wrongMac)
        #expect(PhonePairingFailure.from(code: "expired", detail: "") == .expired)
        #expect(PhonePairingFailure.from(code: "zzz", detail: "d") == .other("d"))
    }
}

@MainActor @Suite struct AppLockTests {
    @Test func offByDefaultAndNeverLocks() {
        let lock = AppLock(storage: MemoryStorage())
        #expect(!lock.required && !lock.locked)
        lock.resignActive(now: Date(timeIntervalSince1970: 0))
        #expect(!lock.covered)
        lock.becameActive(now: Date(timeIntervalSince1970: 1000))
        #expect(lock.showsContent)
    }

    @Test func requiredLocksAtLaunchAndAfterAMinuteAway() async {
        let storage = MemoryStorage()
        let lock = AppLock(storage: storage)
        await lock.setRequired(true, reason: "r") { _ in nil }
        #expect(lock.required && !lock.locked)
        // The next launch starts locked.
        let next = AppLock(storage: storage)
        #expect(next.locked && !next.showsContent)
        await next.unlock(reason: "r") { _ in nil }
        #expect(!next.locked)
        // Away and covered (the switcher snapshot shows nothing).
        let t0 = Date(timeIntervalSince1970: 100)
        next.resignActive(now: t0)
        #expect(next.covered && !next.showsContent)
        next.becameActive(now: t0.addingTimeInterval(30))
        #expect(next.showsContent, "under a minute: no lock")
        next.resignActive(now: t0)
        next.becameActive(now: t0.addingTimeInterval(61))
        #expect(next.locked)
        await next.unlock(reason: "r") { _ in "Cancelled" }
        #expect(next.locked && next.failure == "Cancelled")
        // Turning it off unlocks.
        next.required = false
        #expect(!next.locked)
    }

    /// "Ask Again" Immediately or After 60 Seconds (the default).
    @Test func lockDelayImmediatelyOrAfterAMinute() async {
        let storage = MemoryStorage()
        let lock = AppLock(storage: storage)
        #expect(lock.delay == .after60s)
        await lock.setRequired(true, reason: "r") { _ in nil }
        lock.delay = .immediately
        #expect(AppLock(storage: storage).delay == .immediately, "kept")
        let t0 = Date(timeIntervalSince1970: 100)
        // Inactive only (Control Center): no lock.
        lock.resignActive(now: t0, background: false)
        lock.becameActive(now: t0.addingTimeInterval(5))
        #expect(!lock.locked)
        // Background for a second: locked.
        lock.resignActive(now: t0, background: true)
        lock.becameActive(now: t0.addingTimeInterval(1))
        #expect(lock.locked)
        await lock.unlock(reason: "r") { _ in nil }
        #expect(!lock.locked)
        lock.delay = .after60s
        lock.resignActive(now: t0, background: true)
        lock.becameActive(now: t0.addingTimeInterval(30))
        #expect(!lock.locked)
    }

    @Test func aDeviceThatCannotAuthenticateIsNotLockedOut() async {
        let lock = AppLock(storage: MemoryStorage())
        await lock.setRequired(true, reason: "r") { _ in "No passcode set" }
        #expect(!lock.required)
        #expect(lock.failure == "No passcode set")
        #expect(DeviceAuth.faceID.name == "Face ID")
    }
}
