import Foundation
import Testing
@testable import AppState

@Suite("Image pager")
struct ImagePagerTests {
    let three = [PaneImage(id: "att:/work/a.png", version: "a", name: "a.png", path: "/work/a.png"),
                 PaneImage(id: "c1", version: "g", size: 70, mime: "image/png", name: "logo.png"),
                 PaneImage(id: "att:/work/out/chart.png", version: "a", name: "chart", path: "/work/out/chart.png")]

    @Test func opensAtTheTappedImageInThePagesOrder() throws {
        let p = try #require(ImagePager(images: three, index: 1))
        #expect(p.current.name == "logo.png")
        #expect(p.images.map(\.name) == ["a.png", "logo.png", "chart"])
        #expect(p.position == "2 of 3")
    }

    @Test func previousAndNextAreOfferedOnlyWhereThereIsAnImage() throws {
        var p = try #require(ImagePager(images: three, index: 0))
        #expect(p.showsControls)
        #expect(!p.canGoBack && p.canGoForward)
        let back = p.step(-1)
        #expect(!back, "nothing before the first")
        #expect(p.index == 0)
        let f1 = p.step(1)
        #expect(f1 && p.index == 1)
        #expect(p.canGoBack && p.canGoForward)
        let f2 = p.step(1)
        #expect(f2 && p.index == 2)
        #expect(p.canGoBack && !p.canGoForward)
        let f3 = p.step(1)
        #expect(!f3, "nothing after the last")
        #expect(p.index == 2)
        p.show(0)
        #expect(p.index == 0)
        p.show(7)
        #expect(p.index == 0, "a page that does not exist is not shown")
    }

    @Test func aSingleImageHasNoPagingControls() throws {
        let p = try #require(ImagePager(images: [three[1]], index: 0))
        #expect(!p.showsControls)
        #expect(!p.canGoBack && !p.canGoForward)
        #expect(p.position == nil)
    }

    @Test func noImagesNoViewer() {
        #expect(ImagePager(images: [], index: 0) == nil)
        #expect(ImagePager(message: ["images": [[String: Any]](), "index": 0]) == nil)
    }

    @Test func anIndexOutsideTheListIsKeptInside() throws {
        #expect(try #require(ImagePager(images: three, index: 9)).index == 2)
        #expect(try #require(ImagePager(images: three, index: -3)).index == 0)
    }

    @Test func thePagesMessage() throws {
        let m: [String: Any] = [
            "type": "openImages", "index": NSNumber(value: 2), "child": true,
            "images": [
                ["id": "att:/work/a.png", "version": "a", "size": NSNumber(value: 0), "name": "a.png", "path": "/work/a.png"],
                ["version": "x", "name": "no id"],
                ["id": "c1", "version": "g", "size": NSNumber(value: 70), "mime": "image/png", "name": "logo.png", "path": NSNull()],
            ],
        ]
        let p = try #require(ImagePager(message: m))
        #expect(p.images.count == 2, "an entry without an id is dropped")
        #expect(p.index == 1, "the tapped one is still the one at its index")
        #expect(p.current == PaneImage(id: "c1", version: "g", size: 70, mime: "image/png", name: "logo.png"))
        #expect(p.child)
        #expect(p.images[0].filePath == "/work/a.png")
        #expect(p.current.filePath == nil)
    }

    @Test func aDragDownClosesOnlyAnImageAtItsFittedSize() {
        #expect(ImagePager.closeBegins(zoomed: false, dx: 4, dy: 30))
        #expect(!ImagePager.closeBegins(zoomed: true, dx: 4, dy: 30), "zoomed in: the drag pans")
        #expect(!ImagePager.closeBegins(zoomed: false, dx: 40, dy: 10), "sideways: the drag pages")
        #expect(!ImagePager.closeBegins(zoomed: false, dx: 0, dy: -30), "up: nothing")
        #expect(ImagePager.closeEnds(translation: 160, velocity: 0))
        #expect(ImagePager.closeEnds(translation: 50, velocity: 1200), "a flick")
        #expect(!ImagePager.closeEnds(translation: 60, velocity: 100), "the image returns")
    }
}
