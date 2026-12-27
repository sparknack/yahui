import UIKit
import XCTest

/// Markdown images that name files, on the image files turn (`YAHUI_UITEST_DEMO_IMAGE_FILES` with
/// `YAHUI_UITEST_DEMO_FILES`): the answer writes a video, a text file and a file that does not exist as images. The
/// video is its tile in the image's place and a tap opens it in the viewer's player; the text file is a link; the
/// missing file opens nothing.
extension ZeroKitTouchChatTests {
    func testAnImageOfAVideoIsItsTileAndOpensThePlayer() {
        let chat = openChat(["YAHUI_UITEST_DEMO_FILES": "1", "YAHUI_UITEST_DEMO_IMAGE_FILES": "1"])
        let drawn = waitFor(15) { self.region("link:docs/clip.mp4") != nil }
        atRest(chat)
        shot("image-files-phone")
        let names = regionNames(state())
        XCTAssertTrue(drawn, "the video's tile in the image's place: \(names)")
        let tile = region("link:docs/clip.mp4") ?? .null
        XCTAssertGreaterThan(tile.width, 70, "a tile, not a line: \(tile)")
        XCTAssertGreaterThan(tile.height, tile.width + 8, "its name on two lines: taller than a square by a line: \(tile)")
        XCTAssertLessThan(tile.height, tile.width + 20, "by one line: \(tile)")
        XCTAssertTrue(names.contains("link:docs/design.md"), "the text file an image names is a link: \(names)")
        XCTAssertFalse(names.contains("link:docs/first-cut.mp4"), "a file that does not exist opens nothing: \(names)")

        openLink("docs/clip.mp4")
        XCTAssertTrue(waitFor(8) {
            let s = self.viewerState()
            return s["title"] == "clip.mp4" && (s["kind"] == "media" || s["kind"]?.hasPrefix("message:media") == true)
        }, "the video in the viewer's player: \(viewerState())")
        shot("image-files-phone-player")
    }
}
