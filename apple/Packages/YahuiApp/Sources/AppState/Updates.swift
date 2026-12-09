import Foundation
import Observation

/// In-app update of the Mac app (docs/06-release/06.01 "Updates"). Sparkle does the work in the
/// app target (YahuiMac/AppUpdater.swift); this is what the shell draws and what it decides:
/// whether this build updates at all, the two settings, and when the Update button shows.

/// Whether a build may update itself: only when its Info.plist names the feed and the EdDSA
/// public key the releases are signed with (`SUFeedURL`, `SUPublicEDKey`, written by
/// scripts/apple-mac-package.py). A build without the key (from source, a test build) never
/// updates: an updater that cannot verify what it downloads is not started.
public enum UpdateFeed {
    /// The appcast of the latest GitHub release.
    public static let defaultURL = "https://github.com/zhengbuqian/yahui/releases/latest/download/appcast.xml"

    /// The feed URL, when `info` carries a usable feed and a 32-byte Ed25519 public key (base64).
    public static func configured(_ info: [String: Any]) -> URL? {
        guard let key = (info["SUPublicEDKey"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
              Data(base64Encoded: key)?.count == 32,
              let feed = info["SUFeedURL"] as? String, let url = URL(string: feed),
              let scheme = url.scheme?.lowercased(), ["https", "http", "file"].contains(scheme) else { return nil }
        return url
    }
}

/// An update the feed offers.
public struct UpdateOffer: Equatable, Sendable {
    /// What the user reads (`CFBundleShortVersionString` of the update, e.g. 0.0.8).
    public var version: String
    /// Its build number (`CFBundleVersion`, UTC YYYYMMDD.HHMM).
    public var build: String
    /// The release notes, as text.
    public var notes: String

    public init(version: String, build: String, notes: String = "") {
        self.version = version
        self.build = build
        self.notes = notes
    }
}

/// Where the updater is.
public enum UpdatePhase: Equatable, Sendable {
    /// Nothing to show.
    case idle
    /// A Check Now is under way.
    case checking
    /// The last Check Now found nothing newer.
    case upToDate
    /// The last check or installation failed (the updater's message).
    case failed(String)
    /// Found, not downloaded yet.
    case available(UpdateOffer)
    /// Being downloaded or unpacked (0…1 when the size is known).
    case downloading(UpdateOffer, Double?)
    /// Downloaded: installs when the user says so (or when the app quits).
    case ready(UpdateOffer)
    /// Being installed; the app quits and the new one opens.
    case installing(UpdateOffer)

    public var offer: UpdateOffer? {
        switch self {
        case .available(let o), .downloading(let o, _), .ready(let o), .installing(let o): o
        case .idle, .checking, .upToDate, .failed: nil
        }
    }

    /// Whether Install can be asked for now (not while downloading or installing).
    public var installable: Bool {
        switch self {
        case .available, .ready: true
        default: false
        }
    }
}

/// What the updater does when asked (set by the app's updater).
public struct UpdateActions {
    public var check: @MainActor () -> Void
    public var install: @MainActor () -> Void
    /// The two settings changed: (check automatically, download automatically).
    public var settingsChanged: @MainActor (Bool, Bool) -> Void

    public init(check: @escaping @MainActor () -> Void, install: @escaping @MainActor () -> Void,
                settingsChanged: @escaping @MainActor (Bool, Bool) -> Void) {
        self.check = check
        self.install = install
        self.settingsChanged = settingsChanged
    }
}

/// The updater as the shell sees it: Settings › Updates (the two settings, Check Now, the
/// version and build) and the Update button beside the Settings button, shown only while an
/// update is offered.
@MainActor @Observable public final class UpdateStore {
    struct Saved: Codable, Equatable {
        var checkAutomatically = true
        var downloadAutomatically = false
    }

    /// The running build's version and build number.
    public let version: String
    public let build: String
    /// The feed this build reads.
    public let feed: URL
    /// "Check for updates automatically" (on by default: about once a day).
    public var checkAutomatically: Bool { didSet { changed() } }
    /// "Download updates automatically" (off by default): a found update is downloaded in the
    /// background and installed when the app quits; the Update button installs it at once.
    public var downloadAutomatically: Bool { didSet { changed() } }
    /// Set by the updater.
    public var phase: UpdatePhase = .idle {
        didSet { if phase.offer == nil { showsNotes = false } }
    }
    /// The release notes are open (the Update button's popover).
    public var showsNotes = false
    @ObservationIgnored public var actions: UpdateActions?
    @ObservationIgnored private let storage: PreferenceStorage

    /// The store of a build that updates itself; nil when `info` has no feed or key.
    public static func make(info: [String: Any], storage: PreferenceStorage) -> UpdateStore? {
        guard let feed = UpdateFeed.configured(info) else { return nil }
        return UpdateStore(feed: feed, version: info["CFBundleShortVersionString"] as? String ?? "?",
                           build: info["CFBundleVersion"] as? String ?? "?", storage: storage)
    }

    init(feed: URL, version: String, build: String, storage: PreferenceStorage) {
        self.feed = feed
        self.version = version
        self.build = build
        self.storage = storage
        let s = storage.load(Saved.self, forKey: PreferenceKey.updates) ?? Saved()
        checkAutomatically = s.checkAutomatically
        downloadAutomatically = s.downloadAutomatically
    }

    /// The Update button beside the Settings button: only while an update is offered.
    public var showsButton: Bool { phase.offer != nil }

    public func checkNow() { actions?.check() }

    /// The Update button: the release notes, with Install and Relaunch.
    public func openNotes() { if showsButton { showsNotes = true } }

    public func install() {
        guard phase.installable else { return }
        showsNotes = false
        actions?.install()
    }

    private func changed() {
        storage.save(Saved(checkAutomatically: checkAutomatically, downloadAutomatically: downloadAutomatically),
                     forKey: PreferenceKey.updates)
        actions?.settingsChanged(checkAutomatically, downloadAutomatically)
    }
}
