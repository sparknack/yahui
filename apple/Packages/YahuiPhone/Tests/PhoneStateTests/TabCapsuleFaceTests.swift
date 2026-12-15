import Testing
@testable import PhoneState

// The tab capsule on the pane screen: the shown pane's title is its main line, the tab's under it.

@Suite struct TabCapsuleFaceTests {
    /// The pane's title first, the tab's under it; VoiceOver reads them in that order.
    @Test func paneTitleFirst() {
        let f = TabCapsuleFace(paneTitle: "Compaction", tabTitle: "bench", connection: nil)
        #expect(f.main == "Compaction" && f.second == "bench" && !f.secondIsConnection)
        #expect(f.spoken == "Compaction, bench")
    }

    /// No pane to show: the tab's title alone, on one line.
    @Test func noPaneOneLine() {
        let f = TabCapsuleFace(paneTitle: nil, tabTitle: "bench", connection: nil)
        #expect(f.main == "bench" && f.second == nil)
        #expect(f.spoken == "bench")
        #expect(TabCapsuleFace(paneTitle: "", tabTitle: "bench", connection: nil) == f, "an empty title is none")
    }

    /// The connection state, while not healthy, takes the second line (the tab's title) and is read last.
    @Test func connectionTakesTheSecondLine() {
        let f = TabCapsuleFace(paneTitle: "Compaction", tabTitle: "bench", connection: "Reconnecting to studio…")
        #expect(f.main == "Compaction" && f.second == "Reconnecting to studio…" && f.secondIsConnection)
        #expect(f.spoken == "Compaction, bench, Reconnecting to studio…")
        let noPane = TabCapsuleFace(paneTitle: nil, tabTitle: "bench", connection: "Offline")
        #expect(noPane.main == "bench" && noPane.second == "Offline" && noPane.spoken == "bench, Offline")
    }

    /// The shown pane's status alerts muted: VoiceOver reads "Muted" after the pane's title (the glyph beside it);
    /// the lines are the same.
    @Test func mutedIsReadAfterThePanesTitle() {
        let f = TabCapsuleFace(paneTitle: "Compaction", tabTitle: "bench", connection: "Offline", muted: true)
        #expect(f.main == "Compaction" && f.second == "Offline" && f.secondIsConnection)
        #expect(f.spoken == "Compaction, Muted, bench, Offline")
        #expect(TabCapsuleFace(paneTitle: "Compaction", tabTitle: "bench", connection: nil, muted: false).spoken == "Compaction, bench")
    }
}
