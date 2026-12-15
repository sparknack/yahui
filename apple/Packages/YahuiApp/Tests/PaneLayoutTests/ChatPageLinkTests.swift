import Foundation
import Testing
@testable import ChatHost

/// The chat's touch link menu: the link as the message wrote it, from the URL WebKit gives for it
/// (a relative link resolved against the page's own file).
@Suite struct ChatPageLinkTests {
    let page = URL(string: "file:///Applications/Yahui%20Dev.app/Contents/Resources/YahuiApp_ChatHost.bundle/Chat/index.html")!
    let dir = "file:///Applications/Yahui%20Dev.app/Contents/Resources/YahuiApp_ChatHost.bundle/Chat/"

    func written(_ resolved: String) -> String { ChatPageLink.written(URL(string: resolved)!, page: page) }

    @Test func aRelativeLinkComesBackAsWritten() {
        #expect(written(dir + "src/a.rs:12") == "src/a.rs:12")
        #expect(written(dir + "src/a%20b.rs#L3") == "src/a b.rs#L3")
        #expect(written(dir + "~/notes.md") == "~/notes.md")
    }

    @Test func anAbsoluteFileLinkIsItsPath() {
        #expect(written("file:///Users/example/x.rs") == "/Users/example/x.rs")
        #expect(written("file:///Users/example/a%20b.rs#L12") == "/Users/example/a b.rs#L12")
    }

    @Test func aWebLinkIsAsItIs() {
        #expect(written("https://example.com/a?b=1#c") == "https://example.com/a?b=1#c")
        #expect(written("mailto:someone@example.com") == "mailto:someone@example.com")
    }
}
