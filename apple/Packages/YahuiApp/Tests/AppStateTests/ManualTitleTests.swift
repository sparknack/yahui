import Testing
@testable import AppState

/// "Needs you" and "Agents" titles prefer what the user named by hand:
/// a tab's default label is a plain number, a pane has no title.
@Suite struct ManualTitleTests {
    @Test func handGivenTitlesFirst() {
        #expect(ManualTitle.of(paneTitle: "review", tabLabel: "docs") == "review · docs")
        #expect(ManualTitle.of(paneTitle: "review", tabLabel: "2") == "review")
        #expect(ManualTitle.of(paneTitle: nil, tabLabel: "docs") == "docs")
        #expect(ManualTitle.of(paneTitle: "  ", tabLabel: "docs") == "docs")
        #expect(ManualTitle.of(paneTitle: nil, tabLabel: "3") == nil)
        #expect(ManualTitle.of(paneTitle: "", tabLabel: nil) == nil)
    }
}
