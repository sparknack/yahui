import Foundation
import Testing
@testable import AppState

/// The Mac app's update as the shell sees it (Updates.swift): a build without the key never
/// updates, the two settings and their defaults survive a relaunch, and the Update button shows
/// only while an update is offered.
@MainActor @Suite struct UpdatesTests {
    static let key = "zEhWCOkPxjehFCrNQRu93y5fkTYZqpPFdiZyYcS8c9Q="
    static let info: [String: Any] = ["SUPublicEDKey": key, "SUFeedURL": UpdateFeed.defaultURL,
                                      "CFBundleShortVersionString": "0.0.8", "CFBundleVersion": "20261210.0130"]

    @Test func noKeyNoUpdater() {
        let storage = MemoryStorage()
        var info = Self.info
        info["SUPublicEDKey"] = nil
        #expect(UpdateStore.make(info: info, storage: storage) == nil, "no key: the build never updates")
        for bad in ["", "  ", "not a key", "AAAA"] {
            info["SUPublicEDKey"] = bad
            #expect(UpdateStore.make(info: info, storage: storage) == nil, "\(bad): not a 32-byte Ed25519 key")
        }
        info = Self.info
        info["SUFeedURL"] = nil
        #expect(UpdateStore.make(info: info, storage: storage) == nil, "no feed: nothing to read")
        info["SUFeedURL"] = "ftp://example.com/appcast.xml"
        #expect(UpdateStore.make(info: info, storage: storage) == nil)
        #expect(AppModel(storage: storage).updates == nil, "the model has no updater until the app makes one")
    }

    @Test func keyAndFeedMakeTheStore() throws {
        let store = try #require(UpdateStore.make(info: Self.info, storage: MemoryStorage()))
        #expect(store.feed.absoluteString == "https://github.com/zhengbuqian/yahui/releases/latest/download/appcast.xml")
        #expect(store.version == "0.0.8")
        #expect(store.build == "20261210.0130")
    }

    @Test func settingsDefaultAndSurviveARelaunch() throws {
        let storage = MemoryStorage()
        let store = try #require(UpdateStore.make(info: Self.info, storage: storage))
        #expect(store.checkAutomatically, "checks automatically by default")
        #expect(!store.downloadAutomatically, "does not download by default")
        var told: [(Bool, Bool)] = []
        store.actions = UpdateActions(check: {}, install: {}, settingsChanged: { told.append(($0, $1)) })
        store.downloadAutomatically = true
        store.checkAutomatically = false
        #expect(told.map(\.0) == [true, false] && told.map(\.1) == [true, true], "the updater follows each change")
        let again = try #require(UpdateStore.make(info: Self.info, storage: storage))
        #expect(!again.checkAutomatically)
        #expect(again.downloadAutomatically)
    }

    @Test func theButtonShowsOnlyWhileAnUpdateIsOffered() throws {
        let store = try #require(UpdateStore.make(info: Self.info, storage: MemoryStorage()))
        let offer = UpdateOffer(version: "0.0.9", build: "20261220.0800", notes: "Fixes.")
        for phase: UpdatePhase in [.idle, .checking, .upToDate, .failed("offline")] {
            store.phase = phase
            #expect(!store.showsButton, "\(phase): nothing to update")
            store.openNotes()
            #expect(!store.showsNotes)
        }
        for phase: UpdatePhase in [.available(offer), .downloading(offer, 0.5), .ready(offer), .installing(offer)] {
            store.phase = phase
            #expect(store.showsButton, "\(phase): the Update button shows")
        }
        store.phase = .available(offer)
        store.openNotes()
        #expect(store.showsNotes, "the button opens the release notes")
        store.phase = .upToDate
        #expect(!store.showsButton && !store.showsNotes, "the offer gone: the button and its notes go")
    }

    @Test func installOnlyWhenInstallable() throws {
        let store = try #require(UpdateStore.make(info: Self.info, storage: MemoryStorage()))
        var installs = 0, checks = 0
        store.actions = UpdateActions(check: { checks += 1 }, install: { installs += 1 }, settingsChanged: { _, _ in })
        let offer = UpdateOffer(version: "0.0.9", build: "20261220.0800")
        store.phase = .downloading(offer, nil)
        store.install()
        #expect(installs == 0, "not while it downloads")
        store.phase = .ready(offer)
        store.openNotes()
        store.install()
        #expect(installs == 1)
        #expect(!store.showsNotes, "installing closes the notes")
        store.checkNow()
        #expect(checks == 1)
    }
}
