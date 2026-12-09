import CoreGraphics
import Foundation
import Testing
@testable import AppState

@Suite("SVG in the image viewer")
struct SvgImageTests {
    @Test func theSvgPathIsChosenByMime() {
        #expect(SvgImage.isSvg(mime: "image/svg+xml"))
        #expect(SvgImage.isSvg(mime: "Image/SVG+XML; charset=utf-8"))
        #expect(!SvgImage.isSvg(mime: "image/png"))
        #expect(!SvgImage.isSvg(mime: "text/plain"))
        #expect(!SvgImage.isSvg(mime: nil))
    }

    @Test func aDataUrlSaysItsMime() {
        #expect(SvgImage.mime(dataUrl: "data:image/svg+xml;base64,PHN2Zz4=") == "image/svg+xml")
        #expect(SvgImage.mime(dataUrl: "data:image/png;base64,AAAA") == "image/png")
        #expect(SvgImage.mime(dataUrl: "data:,abc") == nil)
        #expect(SvgImage.mime(dataUrl: "https://example.com/a.svg") == nil)
    }

    private func size(_ s: String) -> CGSize { SvgImage.size(Data(s.utf8)) }

    @Test func theSizeComesFromWidthAndHeight() {
        #expect(size("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\"></svg>") == CGSize(width: 120, height: 80))
        #expect(size("<svg width='120px' height='60pt' xmlns='http://www.w3.org/2000/svg'/>") == CGSize(width: 120, height: 80))
    }

    @Test func oneSideTakesTheViewBoxProportions() {
        #expect(size("<svg width=\"200\" viewBox=\"0 0 100 50\"></svg>") == CGSize(width: 200, height: 100))
        #expect(size("<svg height=\"100\" viewBox=\"0,0,100,50\"></svg>") == CGSize(width: 200, height: 100))
    }

    @Test func theViewBoxAloneGivesItsSize() {
        #expect(size("<svg viewBox=\"-10 -10 64 48\"></svg>") == CGSize(width: 64, height: 48))
        // A percentage counts as not given.
        #expect(size("<svg width=\"100%\" height=\"100%\" viewBox=\"0 0 64 48\"></svg>") == CGSize(width: 64, height: 48))
    }

    @Test func nothingUsableGivesTheDefaultSize() {
        #expect(size("<svg xmlns=\"http://www.w3.org/2000/svg\"><rect/></svg>") == SvgImage.defaultSize)
        #expect(size("not an svg") == SvgImage.defaultSize)
        #expect(size("<svg viewBox=\"0 0 0 10\"></svg>") == SvgImage.defaultSize)
    }

    @Test func theRootIsFoundAfterTheProlog() {
        let s = """
        <?xml version="1.0" encoding="UTF-8"?>
        <!-- <svg width="1" height="1"> in a comment -->
        <!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">
        <svg
          xmlns="http://www.w3.org/2000/svg" width="48" height="24"><g width="999"/></svg>
        """
        #expect(size(s) == CGSize(width: 48, height: 24))
        // An attribute whose name only ends like one is not it.
        #expect(size("<svg data-width=\"9\" stroke-width=\"9\" width=\"30\" height=\"20\"/>") == CGSize(width: 30, height: 20))
    }

    @Test func anOversizedSvgIsKeptInBounds() {
        #expect(size("<svg width=\"100000\" height=\"0.1\"></svg>") == CGSize(width: 16384, height: 1))
    }

    @Test func theRasterIsSharpAtTheViewersZoomWithinThePixelCap() {
        // A small SVG: 3× the screen's own scale, so the viewer's 3× zoom stays sharp.
        #expect(SvgImage.rasterScale(size: CGSize(width: 24, height: 24), screenScale: 3) == 9)
        // A large one: at most 4096 pixels on its long side.
        #expect(SvgImage.rasterScale(size: CGSize(width: 2048, height: 1024), screenScale: 3) == 2)
        #expect(SvgImage.rasterScale(size: CGSize(width: 8192, height: 100), screenScale: 2) == 0.5)
    }

    @Test func thePageCarriesTheSvgOnlyAsAnImageFromAData() throws {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><script>alert(1)</script>"
            + "<image href=\"https://example.com/x.png\"/></svg>"
        let page = SvgImage.page(Data(svg.utf8), size: CGSize(width: 10, height: 10))
        #expect(page.contains("<img alt=\"\" src=\"data:image/svg+xml;base64,\(Data(svg.utf8).base64EncodedString())\">"))
        #expect(page.contains("default-src 'none'; img-src data:"))
        #expect(!page.contains("<script"), "the SVG's markup never reaches the page as markup")
        #expect(!page.contains("example.com"))
        #expect(!page.contains("<svg"))
        #expect(page.contains("width:10px;height:10px"))
    }
}
