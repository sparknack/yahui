import Foundation
import Testing
@testable import AppState

/// The bundle id moved from local.yahui.mac to dev.yahui.mac: the old preferences are
/// copied into the new domain once, never over what the new domain holds, and the old domain is kept.
@Suite struct PreferencesMoveTests {
    let old: [String: Any] = [
        "yahui.sidebar": Data("sidebar".utf8),
        "yahui.chatDrafts": Data("drafts".utf8),
        "yahui.setupDone": Data("true".utf8),
        "NSWindow Frame main": "0 0 800 600 0 0 1512 945 ",
    ]

    @Test func copiesEverythingIntoAnEmptyNewDomainOnce() throws {
        let new = try #require(PreferencesMove.moved(old: old, new: [:]))
        #expect(Set(new.keys) == Set(old.keys).union([PreferencesMove.marker]))
        #expect(new["yahui.chatDrafts"] as? Data == Data("drafts".utf8))
        #expect(new["NSWindow Frame main"] as? String == "0 0 800 600 0 0 1512 945 ")
        #expect(new[PreferencesMove.marker] as? String == "local.yahui.mac")
        #expect(PreferencesMove.moved(old: old, new: new) == nil, "the marker: done once")
    }

    @Test func keysTheNewDomainHasKeepTheirValues() throws {
        // AppKit may write a key of its own before the move runs; that value wins.
        let new = try #require(PreferencesMove.moved(old: old, new: ["NSWindow Frame main": "1 1 10 10 0 0 1512 945 "]))
        #expect(new["NSWindow Frame main"] as? String == "1 1 10 10 0 0 1512 945 ")
        #expect(new["yahui.sidebar"] as? Data == Data("sidebar".utf8))
    }

    @Test func nothingWhenTheNewIdWasUsedOrTheOldDomainIsEmpty() {
        #expect(PreferencesMove.moved(old: old, new: ["yahui.appearance": Data("{}".utf8)]) == nil,
                "the new domain already has the app's own preferences")
        #expect(PreferencesMove.moved(old: [:], new: [:]) == nil)
    }

    @Test func notForTheOldIdOrWithoutOne() {
        let defaults = UserDefaults(suiteName: "yahui-tests-unused-\(UUID().uuidString)")!
        #expect(PreferencesMove.run(domain: nil, defaults: defaults) == 0)
        #expect(PreferencesMove.run(domain: PreferencesMove.oldDomain, defaults: defaults) == 0)
    }
}
