import AppState
import Foundation
#if canImport(CryptoKit)
import CryptoKit
#endif

// Deleting the app forgets its pairings. iOS deletes the app's data container with the app but keeps
// its Keychain items, where the pairings are (`KeychainVault`), so an app installed again would find
// them and connect at once. Two marks tell a pairing this installation kept from one left behind:
//
// - the install mark (`InstallMark`): an empty file in this installation's Application Support, which
//   iOS keeps across updates, never purges, backs up and restores with the app's data, and deletes with
//   the app;
// - the owner: beside the pairings in the Keychain, the digest of the text the installation that last
//   saved them saved, written only once that installation's install mark is in place.
//
// At launch (`OwnedVault.launched`) a pairing whose owner is its digest while this installation has no
// install mark was kept by an installation that is gone: it is forgotten (`clear`, as the last Unpair
// does). Anything else keeps it. Builds before the marks never wrote an owner, so what they kept is
// kept whatever their container holds, and taken over (mark, then owner); a text changed since its
// owner was written is kept and taken over the same way; nothing is decided while the pairings cannot
// be read (before the first unlock) or the mark's place is not known.

/// This installation's mark: an empty file in its data container (Application Support in the app).
public final class InstallMark: Sendable {
    /// Nil: the mark's place is not known.
    public let file: URL?

    public init(directory: URL?) { file = directory?.appendingPathComponent("installation", isDirectory: false) }

    /// Whether the mark is there; nil when its place is not known.
    public func exists() -> Bool? { file.map { FileManager.default.fileExists(atPath: $0.path) } }

    /// The mark is there, made now (with its directory) if it was not; false when it could not be made.
    public func make() -> Bool {
        guard let file else { return false }
        let fm = FileManager.default
        if fm.fileExists(atPath: file.path) { return true }
        do { try fm.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true) } catch { return false }
        return fm.createFile(atPath: file.path, contents: Data())
    }
}

/// The pairings (`pairings`: the Keychain item of `KeychainVault` in the app) and their owner (`owner`:
/// another Keychain item there): every save records this installation as the owner of what it saved.
public final class OwnedVault: InviteVault {
    let pairings: InviteVault
    let owner: InviteVault
    let mark: InstallMark

    public init(_ pairings: InviteVault, owner: InviteVault, mark: InstallMark) {
        self.pairings = pairings
        self.owner = owner
        self.mark = mark
    }

    public func load() -> String? { pairings.load() }

    public func save(_ text: String) throws {
        try pairings.save(text)
        own(text)
    }

    /// Forgets every pairing, and its owner.
    public func clear() {
        pairings.clear()
        owner.clear()
    }

    public enum Launch: Equatable, Sendable {
        /// Nothing to read: not paired, or the Keychain is not readable yet (before the first unlock).
        case nothing
        case kept
        /// Left behind by an installation that is gone (the app was deleted): forgotten.
        case forgotten
    }

    /// At launch, before the pairings are used.
    @discardableResult public func launched() -> Launch {
        guard let text = pairings.load() else { return .nothing }
        switch mark.exists() {
        case nil:
            return .kept
        case false? where owner.load() == Self.digest(text):
            clear()
            return .forgotten
        default:
            own(text)
            return .kept
        }
    }

    /// This installation keeps `text`: its mark first, then the owner. A mark that cannot be made leaves
    /// the owner as it was.
    private func own(_ text: String) {
        guard mark.make() else { return }
        let d = Self.digest(text)
        if owner.load() != d { try? owner.save(d) }
    }

    /// The owner of `text` (SHA-256, hex): never the text, which holds the device's private keys.
    static func digest(_ text: String) -> String {
        #if canImport(CryptoKit)
        return SHA256.hash(data: Data(text.utf8)).map { String(format: "%02x", $0) }.joined()
        #else
        // Builds without CryptoKit (Linux, tests only): FNV-1a.
        var h: UInt64 = 0xcbf2_9ce4_8422_2325
        for b in text.utf8 { h = (h ^ UInt64(b)) &* 0x0000_0100_0000_01b3 }
        return String(format: "%016llx", h)
        #endif
    }
}
