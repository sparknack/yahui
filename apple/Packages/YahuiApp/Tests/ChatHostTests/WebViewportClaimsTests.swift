#if os(macOS)
import AppKit
import AppState
import Testing
import WebKit
@testable import ChatHost

/// A chat's or a file viewer's kept page while two layouts' views of it are alive for a moment (a foldable iPhone
/// unfolded or folded, an iPad window resized across the width that changes the layout): the newest view has the page,
/// and when that one goes the page is back in the newest remaining one at once.
@Suite("Kept page's hosts") @MainActor
struct WebViewportClaimsTests {
    private let frame = NSRect(x: 0, y: 0, width: 480, height: 360)

    private func chat() -> ChatWebController {
        ChatWebController(machineId: "m", paneId: "p", model: AppModel(storage: MemoryStorage()))
    }

    /// The order an unfolding gives: the window's view takes the page, a view of the leaving layout is made after it,
    /// takes the page and is taken down. The window's view is not updated again, and has the page.
    @Test func aChatIsBackInTheRemainingViewWhenANewerOneGoes() {
        let c = chat(), shown = ChatHostView(frame: frame), passing = ChatHostView(frame: .zero)
        shown.host(c.webView)
        passing.host(c.webView)
        #expect(c.webView.isDescendant(of: passing))
        passing.host(nil)
        #expect(c.webView.isDescendant(of: shown))
        #expect(c.webView.frame.size == frame.size)
        shown.host(nil)
        #expect(!c.webView.isDescendant(of: shown))
    }

    /// The other order: the older view updates again and is taken down after the new one took the page.
    @Test func anOlderChatViewUpdatingAgainTakesNothingBack() {
        let c = chat(), old = ChatHostView(frame: frame), new = ChatHostView(frame: frame)
        old.host(c.webView)
        new.host(c.webView)
        old.host(c.webView)
        #expect(c.webView.isDescendant(of: new))
        old.host(nil)
        #expect(c.webView.isDescendant(of: new))
    }

    @Test func theViewerFollowsTheSameRule() {
        let v = ViewerController(model: AppModel(storage: MemoryStorage()), platform: "mac")
        let shown = ViewerHostView(frame: frame), passing = ViewerHostView(frame: .zero)
        shown.host(v)
        passing.host(v)
        passing.host(nil)
        #expect(v.webView.isDescendant(of: shown))
        let new = ViewerHostView(frame: frame)
        new.host(v)
        shown.host(v)
        shown.host(nil)
        #expect(v.webView.isDescendant(of: new))
    }
}
#endif
