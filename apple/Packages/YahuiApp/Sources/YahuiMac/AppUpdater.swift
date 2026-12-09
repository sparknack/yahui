import AppKit
import AppState
import Foundation
import Sparkle

/// The app's own update, Sparkle 2 with a user driver of ours (docs/06-release/06.01 "Updates"):
/// Sparkle reads the feed, verifies the download's EdDSA signature against `SUPublicEDKey`,
/// downloads with URLSession (the system proxy applies; there is no direct fallback) and
/// replaces the app; this driver only moves `UpdateStore.phase`, which the shell draws (the
/// Update button beside Settings, Settings › Updates). Started only for a build that carries
/// the key (`UpdateStore.make`).
///
/// A found update waits for the user: Sparkle's question stays open until the Update button's
/// Install and Relaunch answers it (no window of Sparkle's opens). With "Download updates
/// automatically", Sparkle downloads in the background and installs when the app quits; the
/// Update button then installs it at once.
///
/// The hub is not touched here: quitting leaves it running, and the new app's first
/// `hub-ctl start` replaces a hub of another version (BuiltInHub).
@MainActor final class AppUpdater: NSObject, SPUUserDriver, SPUUpdaterDelegate {
    let store: UpdateStore
    /// The installed update is opened again. Not in a test run (`--prefs-file`): Sparkle opens
    /// it with the login's environment, not the test's HOME and arguments.
    private let relaunches: Bool
    private var updater: SPUUpdater?
    /// The update found and how it reads.
    private var offer: UpdateOffer?
    /// Sparkle's question about the found update (or about relaunching), answered by Install.
    private var choice: ((SPUUserUpdateChoice) -> Void)?
    /// An update downloaded in the background that installs when the app quits: installs it now.
    private var installNow: (() -> Void)?
    /// The user asked to install: the download's end installs at once.
    private var installRequested = false
    /// The user asked for this check (Check Now): its outcome is shown in Settings.
    private var userCheck = false
    private var expected: UInt64 = 0
    private var received: UInt64 = 0

    init(store: UpdateStore, relaunches: Bool) {
        self.store = store
        self.relaunches = relaunches
        super.init()
    }

    func start() {
        let u = SPUUpdater(hostBundle: .main, applicationBundle: .main, userDriver: self, delegate: self)
        updater = u
        u.automaticallyChecksForUpdates = store.checkAutomatically
        u.automaticallyDownloadsUpdates = store.downloadAutomatically
        store.actions = UpdateActions(
            check: { [weak self] in self?.check() },
            install: { [weak self] in self?.install() },
            settingsChanged: { [weak self] check, download in
                guard let u = self?.updater else { return }
                u.automaticallyChecksForUpdates = check
                u.automaticallyDownloadsUpdates = download
            })
        do {
            try u.start()
        } catch {
            store.phase = .failed(error.localizedDescription)
        }
    }

    private func check() {
        guard let u = updater, u.canCheckForUpdates else { return }
        userCheck = true
        u.checkForUpdates()
    }

    private func install() {
        if let now = installNow {
            installNow = nil
            if let offer { store.phase = .installing(offer) }
            now()
        } else if let reply = choice {
            choice = nil
            installRequested = true
            reply(.install)
        }
    }

    private func present(_ phase: (UpdateOffer) -> UpdatePhase) {
        if let offer { store.phase = phase(offer) }
    }

    /// The offer of an appcast item: its version, build number and release notes as text.
    private static func offer(_ item: SUAppcastItem) -> UpdateOffer {
        var notes = ""
        if let d = item.itemDescription {
            notes = item.itemDescriptionFormat == "plain-text" ? d : text(html: Data(d.utf8))
        }
        return UpdateOffer(version: item.displayVersionString, build: item.versionString,
                           notes: notes.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    /// HTML release notes as plain text (lists keep their bullets); drawn in the theme's colours.
    private static func text(html: Data) -> String {
        let options: [NSAttributedString.DocumentReadingOptionKey: Any] = [
            .documentType: NSAttributedString.DocumentType.html,
            .characterEncoding: String.Encoding.utf8.rawValue
        ]
        return (try? NSAttributedString(data: html, options: options, documentAttributes: nil))?.string
            ?? String(decoding: html, as: UTF8.self)
    }

    // MARK: SPUUserDriver

    func show(_ request: SPUUpdatePermissionRequest, reply: @escaping (SUUpdatePermissionResponse) -> Void) {
        reply(SUUpdatePermissionResponse(automaticUpdateChecks: store.checkAutomatically, sendSystemProfile: false))
    }

    func showUserInitiatedUpdateCheck(cancellation: @escaping () -> Void) {
        if store.phase.offer == nil { store.phase = .checking }
    }

    func showUpdateFound(with appcastItem: SUAppcastItem, state: SPUUserUpdateState,
                         reply: @escaping (SPUUserUpdateChoice) -> Void) {
        userCheck = false
        installRequested = false
        let o = Self.offer(appcastItem)
        offer = o
        choice = reply
        store.phase = state.stage == .notDownloaded ? .available(o) : .ready(o)
    }

    func showUpdateReleaseNotes(with downloadData: SPUDownloadData) {
        guard var o = offer, o.notes.isEmpty else { return }
        let plain = downloadData.mimeType == "text/plain"
        o.notes = (plain ? String(decoding: downloadData.data, as: UTF8.self) : Self.text(html: downloadData.data))
            .trimmingCharacters(in: .whitespacesAndNewlines)
        offer = o
        switch store.phase {
        case .available: store.phase = .available(o)
        case .ready: store.phase = .ready(o)
        default: break
        }
    }

    func showUpdateReleaseNotesFailedToDownloadWithError(_ error: any Error) {}

    func showUpdateNotFoundWithError(_ error: any Error, acknowledgement: @escaping () -> Void) {
        store.phase = userCheck ? .upToDate : .idle
        userCheck = false
        acknowledgement()
    }

    func showUpdaterError(_ error: any Error, acknowledgement: @escaping () -> Void) {
        // A background check that failed (offline, say) is not shown; one the user asked for, or
        // an installation, is.
        store.phase = userCheck || installRequested || offer != nil ? .failed(error.localizedDescription) : .idle
        userCheck = false
        installRequested = false
        offer = nil
        choice = nil
        acknowledgement()
    }

    func showDownloadInitiated(cancellation: @escaping () -> Void) {
        expected = 0
        received = 0
        present { .downloading($0, nil) }
    }

    func showDownloadDidReceiveExpectedContentLength(_ expectedContentLength: UInt64) {
        expected = expectedContentLength
    }

    func showDownloadDidReceiveData(ofLength length: UInt64) {
        received += length
        let progress = expected > 0 ? min(1, Double(received) / Double(expected)) : nil
        present { .downloading($0, progress) }
    }

    func showDownloadDidStartExtractingUpdate() {
        present { .downloading($0, nil) }
    }

    func showExtractionReceivedProgress(_ progress: Double) {
        present { .downloading($0, progress) }
    }

    func showReady(toInstallAndRelaunch reply: @escaping (SPUUserUpdateChoice) -> Void) {
        if installRequested {
            present { .installing($0) }
            reply(.install)
        } else {
            choice = reply
            present { .ready($0) }
        }
    }

    func showInstallingUpdate(withApplicationTerminated applicationTerminated: Bool,
                              retryTerminatingApplication: @escaping () -> Void) {
        present { .installing($0) }
    }

    func showUpdateInstalledAndRelaunched(_ relaunched: Bool, acknowledgement: @escaping () -> Void) {
        acknowledgement()
    }

    func showUpdateInFocus() {
        store.openNotes()
    }

    func dismissUpdateInstallation() {
        // An update that installs when the app quits stays offered.
        guard installNow == nil else { return }
        switch store.phase {
        case .failed, .upToDate: break
        default: store.phase = .idle
        }
        offer = nil
        choice = nil
        installRequested = false
    }

    // MARK: SPUUpdaterDelegate

    func updaterShouldPromptForPermissionToCheck(forUpdates updater: SPUUpdater) -> Bool { false }

    func updater(_ updater: SPUUpdater, willInstallUpdateOnQuit item: SUAppcastItem,
                 immediateInstallationBlock immediateInstallHandler: @escaping () -> Void) -> Bool {
        let o = offer ?? Self.offer(item)
        offer = o
        installNow = immediateInstallHandler
        store.phase = .ready(o)
        return true
    }

    func updaterShouldRelaunchApplication(_ updater: SPUUpdater) -> Bool { relaunches }
}
