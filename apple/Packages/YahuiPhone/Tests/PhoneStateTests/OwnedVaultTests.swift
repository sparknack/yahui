import AppState
import Foundation
import Testing
@testable import PhoneState

/// Deleting the app forgets its pairings; an update keeps them, from a build before the marks too.
/// The Keychain items are fakes (`MemoryVault`) that outlive every installation, as the Keychain does;
/// each installation's data container is a new directory.
@Suite struct OwnedVaultTests {
    /// Credentials as the app keeps them (made up; no hub knows them).
    static let pairing = #"[{"addresses":["192.0.2.10:7443"],"cert_sha256":"ab","device_id":"dev_1","device_key":"KEY1","gateway_id":"gw_1"}]"#
    static let other = #"[{"addresses":["192.0.2.11:7443"],"cert_sha256":"cd","device_id":"dev_2","device_key":"KEY2","gateway_id":"gw_2"}]"#

    /// One device's Keychain: the pairings and their owner.
    final class Keychain {
        let pairings = MemoryVault()
        let owner = MemoryVault()
        func vault(_ mark: InstallMark) -> OwnedVault { OwnedVault(pairings, owner: owner, mark: mark) }
    }

    /// A new data container with nothing in it: its Application Support's mark.
    static func container() -> InstallMark {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("yahui-installation-\(UUID().uuidString)", isDirectory: true)
            .appendingPathComponent("Application Support", isDirectory: true)
        return InstallMark(directory: dir)
    }

    /// The Keychain before the first unlock: the item is there but reads as nothing.
    final class Locked: InviteVault {
        var cleared = false
        func load() -> String? { nil }
        func save(_ text: String) throws { throw CocoaError(.fileWriteNoPermission) }
        func clear() { cleared = true }
    }

    @Test func aReinstalledAppStartsUnpaired() throws {
        let k = Keychain()
        let first = k.vault(Self.container())
        #expect(first.launched() == .nothing)
        try first.save(Self.pairing)
        // Deleted and installed again: a new container over the same Keychain.
        let mark = Self.container()
        #expect(k.vault(mark).launched() == .forgotten)
        #expect(k.pairings.load() == nil)
        #expect(k.owner.load() == nil)
        // Paired again: kept by its next launches.
        try k.vault(mark).save(Self.other)
        #expect(k.vault(mark).launched() == .kept)
        #expect(k.pairings.load() == Self.other)
    }

    /// A build before the marks leaves the pairings in the Keychain and no owner; its container holds
    /// no mark and need hold nothing else (nothing of it is read). The update keeps the pairings and
    /// takes them over, so deleting the app afterwards forgets them.
    @Test func anUpdateFromABuildBeforeTheMarksKeepsThePairings() throws {
        let k = Keychain()
        try k.pairings.save(Self.pairing)
        let mark = Self.container()
        #expect(k.vault(mark).launched() == .kept)
        #expect(k.pairings.load() == Self.pairing)
        #expect(mark.exists() == true)
        #expect(k.owner.load() == OwnedVault.digest(Self.pairing))
        #expect(k.vault(mark).launched() == .kept)
        #expect(k.pairings.load() == Self.pairing)
        #expect(k.vault(Self.container()).launched() == .forgotten)
        #expect(k.pairings.load() == nil)
    }

    /// The same container: its mark is there, whatever the client and Unpair saved meanwhile.
    @Test func anUpdateFromABuildWithTheMarksKeepsThePairings() throws {
        let k = Keychain()
        let mark = Self.container()
        try k.vault(mark).save(Self.pairing)
        try k.vault(mark).save(Self.other)
        #expect(k.vault(mark).launched() == .kept)
        #expect(k.pairings.load() == Self.other)
        #expect(k.owner.load() == OwnedVault.digest(Self.other))
    }

    /// A backup restores the app's data (the mark) with the Keychain (the owner): kept.
    @Test func aRestoredBackupKeepsThePairings() throws {
        let k = Keychain()
        try k.vault(Self.container()).save(Self.pairing)
        let restored = Self.container()
        #expect(restored.make())
        #expect(k.vault(restored).launched() == .kept)
        #expect(k.pairings.load() == Self.pairing)
    }

    /// Deleted, then a build before the marks installed and paired again (its text, the old owner),
    /// then updated: the pairings it saved are kept.
    @Test func pairingsChangedByABuildBeforeTheMarksAreKept() throws {
        let k = Keychain()
        try k.vault(Self.container()).save(Self.pairing)
        try k.pairings.save(Self.other)
        #expect(k.vault(Self.container()).launched() == .kept)
        #expect(k.pairings.load() == Self.other)
    }

    /// Before the first unlock nothing is read, so nothing is forgotten or written.
    @Test func nothingIsDecidedWhileTheKeychainCannotBeRead() throws {
        let locked = Locked()
        let owner = MemoryVault(OwnedVault.digest(Self.pairing))
        let mark = Self.container()
        #expect(OwnedVault(locked, owner: owner, mark: mark).launched() == .nothing)
        #expect(!locked.cleared)
        #expect(owner.load() == OwnedVault.digest(Self.pairing))
        #expect(mark.exists() == false)
    }

    /// The mark's place not known: kept, nothing written.
    @Test func noPlaceForTheMarkKeepsThePairings() throws {
        let k = Keychain()
        try k.vault(Self.container()).save(Self.pairing)
        #expect(k.vault(InstallMark(directory: nil)).launched() == .kept)
        #expect(k.pairings.load() == Self.pairing)
        #expect(k.owner.load() == OwnedVault.digest(Self.pairing))
    }

    /// A mark that cannot be made (a file where its directory goes) writes no owner, so another
    /// installation keeps what this one saved.
    @Test func noMarkNoOwner() throws {
        let k = Keychain()
        let base = FileManager.default.temporaryDirectory.appendingPathComponent("yahui-installation-\(UUID().uuidString)")
        #expect(FileManager.default.createFile(atPath: base.path, contents: Data()))
        let blocked = InstallMark(directory: base.appendingPathComponent("Application Support", isDirectory: true))
        #expect(!blocked.make())
        try k.vault(blocked).save(Self.pairing)
        #expect(k.pairings.load() == Self.pairing)
        #expect(k.owner.load() == nil)
        #expect(k.vault(Self.container()).launched() == .kept)
    }

    @Test func theOwnerIsADigestNotTheText() throws {
        let k = Keychain()
        try k.vault(Self.container()).save(Self.pairing)
        let owner = try #require(k.owner.load())
        #expect(owner.count == 64)
        #expect(!owner.contains("KEY1"))
        #expect(OwnedVault.digest(Self.other) != owner)
    }
}
