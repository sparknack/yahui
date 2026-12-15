import CoreGraphics
import Testing
@testable import ChatHost

/// Where the player goes over the page (ViewerView.swift): the page's media area, in points from the web view's top
/// left, put in the container's coordinates (the Mac's from the bottom left, UIKit's from the top left).
@Suite struct MediaOverlayFrameTests {
    let area = CGRect(x: 10, y: 20, width: 300, height: 200)

    @Test func macCountsFromTheBottom() {
        let web = CGRect(x: 0, y: 0, width: 800, height: 600)
        #expect(MediaOverlayFrame.rect(area, web: web, flipped: false) == CGRect(x: 10, y: 380, width: 300, height: 200))
    }

    @Test func macFollowsTheWebViewAndItsHeight() {
        let web = CGRect(x: 5, y: 7, width: 800, height: 600)
        #expect(MediaOverlayFrame.rect(area, web: web, flipped: false) == CGRect(x: 15, y: 387, width: 300, height: 200))
        // Maximised: the same area of the page sits as far from the top of a taller web view.
        let tall = CGRect(x: 0, y: 0, width: 1200, height: 900)
        #expect(MediaOverlayFrame.rect(area, web: tall, flipped: false) == CGRect(x: 10, y: 680, width: 300, height: 200))
    }

    @Test func touchCountsFromTheTop() {
        let web = CGRect(x: 0, y: 0, width: 390, height: 700)
        #expect(MediaOverlayFrame.rect(area, web: web, flipped: true) == area)
        let lower = CGRect(x: 4, y: 10, width: 390, height: 700)
        #expect(MediaOverlayFrame.rect(area, web: lower, flipped: true) == CGRect(x: 14, y: 30, width: 300, height: 200))
    }

    @Test func partlyOutsideKeepsItsSize() {
        let web = CGRect(x: 0, y: 0, width: 200, height: 100)
        #expect(MediaOverlayFrame.rect(area, web: web, flipped: true) == area)
    }

    @Test func nothingShowsForNoArea() {
        let web = CGRect(x: 0, y: 0, width: 800, height: 600)
        for flipped in [false, true] {
            #expect(MediaOverlayFrame.rect(.zero, web: web, flipped: flipped) == nil)
            #expect(MediaOverlayFrame.rect(CGRect(x: 10, y: 20, width: 300, height: 0), web: web, flipped: flipped) == nil)
            #expect(MediaOverlayFrame.rect(CGRect(x: CGFloat.nan, y: 20, width: 300, height: 200), web: web, flipped: flipped) == nil)
            #expect(MediaOverlayFrame.rect(CGRect(x: 10, y: 900, width: 300, height: 200), web: web, flipped: flipped) == nil)
            #expect(MediaOverlayFrame.rect(area, web: .zero, flipped: flipped) == nil)
        }
    }
}
