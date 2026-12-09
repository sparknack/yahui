import Testing
@testable import TerminalKit

/// Settings › Terminal › Ghostty config: Ghostty's own verdict on the
/// entries, by the line they are on (the box's lines).
@MainActor @Suite("Ghostty config check")
struct GhosttyConfigCheckTests {
    @Test func rejectedLinesAreTheTextsLines() {
        let r = GhosttyRuntime.rejectedLines(in: "font-size = 14\nnot-a-setting = 1\n\n# note\ncursor-style = sideways\nkeybind = ctrl+a=text:hi\n")
        #expect(Set(r.keys) == [2, 5], "\(r)")
        #expect(r[2] == "unknown field")
        #expect(r[5]?.hasPrefix("invalid value \"sideways\"") == true, "\(r[5] ?? "")")
        #expect(GhosttyRuntime.rejectedLines(in: "font-size = 14\ncursor-style = bar").isEmpty)
    }
}
