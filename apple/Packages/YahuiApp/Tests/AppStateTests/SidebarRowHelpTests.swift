import Foundation
import Testing
@testable import AppState

/// A sidebar row's help tag: the reason it offers no actions first, then, when its title or line 2
/// is cut off where it is drawn, the full title and the full line 2. Whether a line is cut is
/// measured on screen (the laid-out width against the ideal width); here it is given.
@Suite("Sidebar: a row's help tag")
struct SidebarRowHelpTests {
    static let longName = "a-workspace-name-far-longer-than-the-sidebar-is-wide"
    static let longLine = "a-workspace-of-the-agent-far-longer-than-the-sidebar-is-wide"
    static let offline = "machine-a is offline"

    /// Line 2 of an agent row as the sidebar draws it (its workspace, Show agent status off), in a group's list after
    /// the member's machine.
    static func caption(title: String, line: String, machine: String? = nil) -> String? {
        SidebarCaption.of(SidebarRow(id: "agent:t1", kind: .agent, title: title, subtitle: line, machineId: "A", terminalId: "t1"),
                          showAgentStatus: false, machine: machine)
    }

    @Test func nothingCutNoStateNoTag() {
        let caption = Self.caption(title: "feature-x", line: "feature-x")
        #expect(SidebarRowHelp.text(state: nil, title: "feature-x", caption: caption, titleCut: false, captionCut: false) == nil)
        #expect(SidebarRowHelp.text(state: nil, title: "notes", caption: nil, titleCut: false, captionCut: false) == nil)
    }

    @Test func nothingCutTheStateAlone() {
        let caption = Self.caption(title: "feature-x", line: "feature-x")
        #expect(SidebarRowHelp.text(state: Self.offline, title: "feature-x", caption: caption, titleCut: false, captionCut: false) == Self.offline)
    }

    @Test func aLongNameShowsTheFullNameAndLine2() {
        let caption = Self.caption(title: Self.longName, line: "main-line")
        #expect(SidebarRowHelp.text(state: nil, title: Self.longName, caption: caption, titleCut: true, captionCut: false)
                == "\(Self.longName)\nmain-line")
        #expect(SidebarRowHelp.text(state: nil, title: Self.longName, caption: nil, titleCut: true, captionCut: false) == Self.longName,
                "no line 2: the name alone")
    }

    @Test func aLongLine2ShowsTheNameAndTheFullLine2() {
        let caption = Self.caption(title: "fix-login", line: Self.longLine)
        #expect(SidebarRowHelp.text(state: nil, title: "fix-login", caption: caption, titleCut: false, captionCut: true)
                == "fix-login\n\(Self.longLine)")
    }

    @Test func aGroupsLineKeepsTheMachineBeforeTheRest() {
        let caption = Self.caption(title: "fix-login", line: Self.longLine, machine: "machine-a")
        #expect(SidebarRowHelp.text(state: nil, title: "fix-login", caption: caption, titleCut: false, captionCut: true)
                == "fix-login\nmachine-a · \(Self.longLine)")
    }

    @Test func bothCut() {
        let caption = Self.caption(title: Self.longName, line: Self.longLine)
        #expect(SidebarRowHelp.text(state: nil, title: Self.longName, caption: caption, titleCut: true, captionCut: true)
                == "\(Self.longName)\n\(Self.longLine)")
    }

    @Test func theStateReasonStaysFirst() {
        let caption = Self.caption(title: Self.longName, line: Self.longLine)
        #expect(SidebarRowHelp.text(state: Self.offline, title: Self.longName, caption: caption, titleCut: true, captionCut: false)
                == "\(Self.offline)\n\(Self.longName)\n\(Self.longLine)")
        #expect(SidebarRowHelp.text(state: Self.offline, title: "fix-login", caption: caption, titleCut: false, captionCut: true)
                == "\(Self.offline)\nfix-login\n\(Self.longLine)")
    }

    /// The pointer over the row's agent marks: no tag, whatever is cut (the marks' own tip names the pane at once; the
    /// tag would cover it a moment later). Off the marks the tag is back.
    @Test func noTagWhileThePointerIsOverTheAgentMarks() {
        let caption = Self.caption(title: Self.longName, line: Self.longLine)
        #expect(SidebarRowHelp.text(state: Self.offline, title: Self.longName, caption: caption, titleCut: true, captionCut: true,
                                    overMarks: true) == nil)
        #expect(SidebarRowHelp.text(state: nil, title: Self.longName, caption: nil, titleCut: true, captionCut: false,
                                    overMarks: false) == Self.longName)
    }

    /// A line 2 that went away while it was measured as cut: nothing is cut any more.
    @Test func aCutLine2ThatIsGoneAddsNothing() {
        #expect(SidebarRowHelp.text(state: nil, title: "notes", caption: nil, titleCut: false, captionCut: true) == nil)
        #expect(SidebarRowHelp.text(state: Self.offline, title: "notes", caption: "", titleCut: false, captionCut: true) == Self.offline)
    }

    @Test func aLineIsCutWhenItsIdealWidthIsWiderThanWhereItIsLaidOut() {
        #expect(SidebarRowHelp.isCut(laidOut: 180, ideal: 312))
        #expect(!SidebarRowHelp.isCut(laidOut: 96, ideal: 96), "fits exactly")
        #expect(!SidebarRowHelp.isCut(laidOut: 140, ideal: 96), "narrower than its room")
        #expect(!SidebarRowHelp.isCut(laidOut: 96, ideal: 96.4), "rounding")
    }
}
