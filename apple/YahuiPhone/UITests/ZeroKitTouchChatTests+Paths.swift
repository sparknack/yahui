import UIKit
import XCTest

/// Paths written in a message, on the paths turn (`YAHUI_UITEST_DEMO_PATHS` with `YAHUI_UITEST_DEMO_FILES`): the answer
/// writes a picture's path as inline code, a clip's in prose and a file that does not exist. The two that exist are
/// links where they stand and tiles under the answer; the missing one stays text; a tap on the picture's path opens it
/// in the viewer.
extension ZeroKitTouchChatTests {
    func regionNames(_ reading: [String: String]) -> [String] {
        reading["regions", default: ""].split(separator: ";").compactMap { part in part.lastIndex(of: "@").map { String(part[..<$0]) } }
    }

    func testAWrittenPathIsALinkWithATileAndOpensTheViewer() {
        let chat = openChat(["YAHUI_UITEST_DEMO_FILES": "1", "YAHUI_UITEST_DEMO_PATHS": "1"])
        XCTAssertTrue(waitFor(15) { self.region("img:pa1:1:0") != nil }, "the picture's tile under the answer")
        atRest(chat)
        let names = regionNames(state())
        XCTAssertTrue(names.contains("link:docs/layout.png"), "the path in inline code is a link: \(names)")
        XCTAssertEqual(names.filter { $0 == "link:docs/clip.mp4" }.count, 2, "the path in prose is a link, and the clip's tile opens it")
        XCTAssertFalse(names.contains { $0.hasPrefix("link:docs/gone.md") }, "a file that does not exist stays text")
        shot("paths-phone")

        openLink("docs/layout.png")
        XCTAssertTrue(waitFor(5) { self.viewerState()["kind"] == "image" }, "the picture in the viewer: \(viewerState())")
        shot("paths-phone-viewer")
    }
}
