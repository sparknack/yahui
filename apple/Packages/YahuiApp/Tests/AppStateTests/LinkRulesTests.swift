import Foundation
import Testing
@testable import AppState

/// Links of terminals, messages and files: what each opens as, how its target is shown and copied,
/// its menu, and the one opener (browser, forward, file viewer, or a toast).
@MainActor @Suite struct LinkRulesTests {
    /// A link of another machine: its loopback addresses go through a forward (as `ForwardStore.plan`).
    static let remote: (String) -> Bool = { s in
        ["localhost", "127.0.0.1", "[::1]"].contains { s.contains("://\($0)") }
    }
    /// A link of this Mac: nothing goes through a forward.
    static let here: (String) -> Bool = { _ in false }

    @Test func eachLinkOpensAsItsTarget() {
        let table: [(String, (String) -> Bool, LinkTarget)] = [
            ("http://example.com/a", Self.remote, .web(URL(string: "http://example.com/a")!)),
            ("https://example.com/a?b=1#c", Self.remote, .web(URL(string: "https://example.com/a?b=1#c")!)),
            ("HTTPS://example.com", Self.remote, .web(URL(string: "HTTPS://example.com")!)),
            ("mailto:someone@example.com", Self.remote, .web(URL(string: "mailto:someone@example.com")!)),
            // Loopback: through a forward on another machine, as it is on this Mac.
            ("http://localhost:3000/x", Self.remote, .forwarded("http://localhost:3000/x")),
            ("http://127.0.0.1:8000/", Self.remote, .forwarded("http://127.0.0.1:8000/")),
            ("http://localhost:3000/x", Self.here, .web(URL(string: "http://localhost:3000/x")!)),
            ("http://127.0.0.1:8000/", Self.here, .web(URL(string: "http://127.0.0.1:8000/")!)),
            // ws and wss only through a forward.
            ("ws://localhost:9000/s", Self.remote, .forwarded("ws://localhost:9000/s")),
            ("wss://localhost:9000/s", Self.here, .refused(.scheme("wss"))),
            ("ws://example.com/s", Self.remote, .refused(.scheme("ws"))),
            // file: URLs: the decoded path, the host dropped, a line fragment kept.
            ("file:///a%20b", Self.remote, .file("/a b")),
            ("file://host/x", Self.remote, .file("/x")),
            ("file:///x/y.rs#L12", Self.remote, .file("/x/y.rs#L12")),
            ("FILE:///x?q=1#top", Self.remote, .file("/x")),
            // Paths, as written.
            ("/abs", Self.remote, .file("/abs")),
            ("./rel", Self.remote, .file("./rel")),
            ("../rel", Self.remote, .file("../rel")),
            ("~/x", Self.remote, .file("~/x")),
            ("src/a.rs:12:3", Self.remote, .file("src/a.rs:12:3")),
            ("foo.rs:12", Self.remote, .file("foo.rs:12")),
            // Any other scheme: refused, named.
            ("ssh://h", Self.remote, .refused(.scheme("ssh"))),
            ("tel:1", Self.remote, .refused(.scheme("tel"))),
            ("javascript:x", Self.remote, .refused(.scheme("javascript"))),
            ("data:x", Self.remote, .refused(.scheme("data"))),
            ("vscode://file/x", Self.remote, .refused(.scheme("vscode"))),
            // Hidden characters: refused, whatever the scheme.
            ("https://example.com/\u{202E}gpj.exe", Self.remote, .refused(.hiddenCharacters)),
            ("https://exa\u{200B}mple.com", Self.remote, .refused(.hiddenCharacters)),
            ("./a\u{7}b", Self.remote, .refused(.hiddenCharacters)),
            ("file:///a%E2%80%AEb", Self.remote, .refused(.hiddenCharacters)),
            // A user name or password before an http or https link's host: what it shows first is not where it goes.
            ("https://example.com@example.net/login", Self.remote, .refused(.userinfo)),
            ("http://user:pass@example.com/", Self.remote, .refused(.userinfo)),
            ("HTTPS://u@example.com", Self.remote, .refused(.userinfo)),
            ("http://user@localhost:3000/x", Self.remote, .refused(.userinfo)),
            // An @ after the host is no user name.
            ("https://example.com/a@b", Self.remote, .web(URL(string: "https://example.com/a@b")!)),
            ("https://example.com?u=a@b", Self.remote, .web(URL(string: "https://example.com?u=a@b")!)),
            ("https://example.com#a@b", Self.remote, .web(URL(string: "https://example.com#a@b")!)),
        ]
        for (raw, forwards, expected) in table {
            #expect(LinkRules.classify(raw, forwards: forwards) == expected, "\(LinkRules.display(raw))")
        }
    }

    @Test func theTargetShowsItsHiddenCharacters() {
        #expect(LinkRules.display("https://example.com/a") == "https://example.com/a")
        #expect(LinkRules.display("https://example.com/\u{202E}gpj.exe") == "https://example.com/⟨U+202E⟩gpj.exe")
        #expect(LinkRules.display("a\u{200B}b\u{FEFF}") == "a⟨U+200B⟩b⟨U+FEFF⟩")
        #expect(LinkRules.display("\u{7}x\u{1B}") == "⟨U+0007⟩x⟨U+001B⟩")
        #expect(LinkRules.display("über/日本.rs") == "über/日本.rs")
    }

    /// Every invisible class is hidden: line and paragraph separators, format characters (the soft hyphen, tags, the
    /// Mongolian vowel separator, invisible operators, musical formatting), and the other default-ignorable code points
    /// (Hangul fillers, variation selectors, the combining grapheme joiner, Khmer inherent vowels). Each refuses the
    /// link and is spelled out.
    @Test func eachInvisibleClassIsHidden() {
        let invisible: [Unicode.Scalar] = ["\u{2028}", "\u{2029}", "\u{00AD}", "\u{E0041}", "\u{E007F}", "\u{180E}", "\u{2061}",
                                           "\u{1D173}", "\u{3164}", "\u{FFA0}", "\u{115F}", "\u{1160}", "\u{FE0F}", "\u{E0100}",
                                           "\u{034F}", "\u{17B4}"]
        for u in invisible {
            let hex = String(u.value, radix: 16, uppercase: true)
            let raw = "https://example.com/a" + String(Character(u)) + "b"
            #expect(LinkRules.classify(raw, forwards: Self.here) == .refused(.hiddenCharacters), "U+\(hex)")
            #expect(LinkRules.display(raw).contains("⟨U+\(String(repeating: "0", count: max(0, 4 - hex.count)))\(hex)⟩"), "U+\(hex)")
        }
        // Visible: spaces, letters of any script, emoji.
        for raw in ["./a b.rs", "./a\u{00A0}b", "https://example.com/über/日本", "./🙂.md"] {
            #expect(LinkRules.classify(raw, forwards: Self.here) != .refused(.hiddenCharacters), "\(raw)")
        }
    }

    /// A menu's title keeps the scheme and the whole host; a long link loses the middle of what follows them.
    @Test func aTitleKeepsTheHost() {
        let host = "docs.example.com.example.net"
        let long = "https://" + host + "/" + String(repeating: "a", count: 300) + "/end.html"
        let t = LinkRules.title(long)
        #expect(t.count == LinkRules.titleLength, "\(t)")
        #expect(t.hasPrefix("https://" + host + "/a") && t.hasSuffix("/end.html") && t.contains("…"), "\(t)")
        #expect(LinkRules.title("https://example.com/a") == "https://example.com/a", "short: whole")
        // The host alone is longer than a title: all of it, then the cut.
        let wide = "https://" + String(repeating: "h", count: 120) + ".example/x/y"
        #expect(LinkRules.title(wide) == "https://" + String(repeating: "h", count: 120) + ".example…")
        // A user name stays with the host; hidden characters spelled out in it.
        let user = "https://example.com@" + host + "/" + String(repeating: "a", count: 300)
        #expect(LinkRules.title(user).hasPrefix("https://example.com@" + host + "/a"))
        #expect(LinkRules.title("https://exa\u{202E}mple.com/" + String(repeating: "a", count: 300)).hasPrefix("https://exa⟨U+202E⟩mple.com/a"))
        // A mail address whole; a path is all path.
        #expect(LinkRules.split("mailto:someone@example.com?subject=x").head == "mailto:someone@example.com")
        #expect(LinkRules.split("./x/y.rs:3").head == "")
        #expect(LinkRules.split("https://example.com:8080/a?b").head == "https://example.com:8080")
    }

    /// A text longer than `LinkRules.maxLength` scalars is not offered as a link.
    @Test func aLinkHasAMostLength() {
        #expect(LinkRules.offered("https://example.com/" + String(repeating: "a", count: LinkRules.maxLength - 20)))
        #expect(!LinkRules.offered("https://example.com/" + String(repeating: "a", count: LinkRules.maxLength - 19)))
        #expect(LinkRules.maxLength == 2_048)
    }

    @Test func copyLinkAddressJoinsARelativePathWithTheFolder() {
        func address(_ raw: String, _ cwd: String?) -> String {
            LinkRules.address(raw, target: LinkRules.classify(raw, forwards: Self.remote), cwd: cwd)
        }
        #expect(address("src/a.rs:12", "/Users/example/proj") == "/Users/example/proj/src/a.rs:12")
        #expect(address("./x", "/Users/example/proj/") == "/Users/example/proj/x")
        #expect(address("../rel", "/Users/example/proj") == "/Users/example/proj/../rel")
        #expect(address("a.md", "/") == "/a.md")
        // Folder unknown: as written.
        #expect(address("src/a.rs:12", nil) == "src/a.rs:12")
        #expect(address("src/a.rs:12", "") == "src/a.rs:12")
        // Not relative: as written.
        #expect(address("/abs", "/Users/example") == "/abs")
        #expect(address("~/x", "/Users/example") == "~/x")
        #expect(address("file:///a%20b", "/Users/example") == "file:///a%20b")
        #expect(address("https://example.com/a", "/Users/example") == "https://example.com/a")
        #expect(address("ssh://h", "/Users/example") == "ssh://h")
    }

    @Test func eachTargetHasItsMenu() {
        let web = LinkTarget.web(URL(string: "https://example.com")!)
        #expect(LinkRules.menu(web, forwardExists: false) == [.copyAddress, .openLink])
        #expect(LinkRules.menu(.file("a.rs"), forwardExists: false) == [.copyAddress, .openFile])
        #expect(LinkRules.menu(.forwarded("http://localhost:3000/"), forwardExists: false) == [.copyAddress, .openThroughForward, .copyForwarded])
        #expect(LinkRules.menu(.forwarded("http://localhost:3000/"), forwardExists: true)
            == [.copyAddress, .openThroughForward, .copyForwarded, .stopForwarding])
        #expect(LinkRules.menu(.refused(.scheme("ssh")), forwardExists: false) == [.copyAddress])
        #expect(LinkRules.menu(.refused(.hiddenCharacters), forwardExists: true) == [.copyAddress])
        #expect(LinkMenuItem.allCases.map(\.title) == ["Copy Link Address", "Open Link", "Open File", "Open Through Forward",
                                                       "Copy Forwarded Address", "Stop Forwarding"])
    }

    // MARK: - The opener

    /// What `openExternal` was given.
    @MainActor final class Opened { var urls: [URL] = [] }

    /// A model with the forwards and files fakes, its `openExternal` recorded.
    func model() -> (AppModel, ForwardsTests.FakeForwards, FakeImageFiles, Opened) {
        let m = AppModel(storage: MemoryStorage())
        let api = ForwardsTests.FakeForwards()
        let files = FakeImageFiles()
        let opened = Opened()
        m.forwards.apiOverride = api
        m.filesOverride = files
        m.openExternal = { opened.urls.append($0) }
        return (m, api, files, opened)
    }

    @Test func aWebLinkOpensOutsideYahui() async {
        let (m, _, files, opened) = model()
        await m.openLink("https://example.com/a?b=1", from: LinkSource(machineId: "box", terminalId: "t1"))
        await m.openLink("mailto:someone@example.com", from: LinkSource(machineId: "box"))
        #expect(opened.urls.map(\.absoluteString) == ["https://example.com/a?b=1", "mailto:someone@example.com"])
        #expect(files.resolves.isEmpty && m.filePanel.pendingOpen == nil && m.commands.toasts.toasts.isEmpty)
    }

    /// A loopback address of another machine: the forward is made, said in its toast, and its
    /// address opened (the Mac: the browser).
    @Test func aForwardedLinkOpensThroughItsForward() async {
        let (m, api, _, opened) = model()
        let f = ForwardInfo(id: "f1", machineId: "box", remotePort: 3000, localPort: 3001, localUrl: "http://localhost:3001", state: .active)
        api.result = .success(.forwarded("http://localhost:3001/a", f))
        await m.openLink("http://localhost:3000/a", from: LinkSource(machineId: "box", terminalId: "t1"))
        #expect(opened.urls.map(\.absoluteString) == ["http://localhost:3001/a"])
        #expect(m.forwards.forwards.map(\.id) == ["f1"])
        let toast = m.commands.toasts.toasts.last?.message ?? ""
        #expect(toast.contains("→ localhost:3001"), "\(toast)")
        // The forward refused: nothing opened, the forward's own words.
        api.result = .failure(FilesError(code: "connection_refused"))
        await m.openLink("http://localhost:3000/b", from: LinkSource(machineId: "box"))
        #expect(opened.urls.count == 1)
        #expect(m.commands.toasts.toasts.last?.message.hasPrefix("Nothing is listening on") == true)
        // ws without a forward (an address that is not loopback): refused.
        await m.openLink("ws://example.com/s", from: LinkSource(machineId: "box"))
        #expect(opened.urls.count == 1)
        #expect(m.commands.toasts.toasts.last?.message == "Can't open ws links")
    }

    /// A path opens in the viewer, resolved on the link's machine for its terminal; a file URL by its
    /// path; a link that does not resolve opens too (its read says why).
    @Test func aPathOpensInTheViewer() async {
        let (m, _, files, opened) = model()
        files.files["/Users/example/proj/src/a b.rs"] = Data("x".utf8)
        let source = LinkSource(machineId: "box", workspaceId: "w1", terminalId: "t1")
        await m.openLink("file:///Users/example/proj/src/a%20b.rs", from: source, line: 12)
        #expect(files.resolves == ["/Users/example/proj/src/a b.rs"])
        #expect(m.filePanel.pendingOpen?.file == FileRef(machineId: "box", scope: .workspace("w1"), path: "src/a b.rs",
                                                          absolute: "/Users/example/proj/src/a b.rs"))
        #expect(m.filePanel.pendingOpen?.line == 12)
        await m.openLink("./missing.rs:3", from: source)
        #expect(files.resolves.last == "./missing.rs:3")
        #expect(m.filePanel.pendingOpen?.file == FileRef(machineId: "box", scope: .link(terminalId: "t1", conversationId: nil),
                                                          path: "./missing.rs:3", absolute: "./missing.rs:3"))
        #expect(opened.urls.isEmpty && m.commands.toasts.toasts.isEmpty)
    }

    @Test func aRefusedLinkOnlySaysSo() async {
        let (m, _, files, opened) = model()
        await m.openLink("ssh://example", from: LinkSource(machineId: "box"))
        #expect(m.commands.toasts.toasts.last?.message == "Can't open ssh links")
        await m.openLink("https://example.com/\u{202E}gpj.exe", from: LinkSource(machineId: "box"))
        #expect(m.commands.toasts.toasts.last?.message == "Can't open a link with hidden characters")
        await m.openLink("https://example.com@example.net/login", from: LinkSource(machineId: "box"))
        #expect(m.commands.toasts.toasts.last?.message == "Can't open a link with a user name before its host")
        #expect(m.commands.toasts.toasts.allSatisfy { $0.isError })
        #expect(opened.urls.isEmpty && files.resolves.isEmpty && m.filePanel.pendingOpen == nil)
    }

    /// A text too long to be a link opens nothing and says nothing.
    @Test func anOverLongLinkOpensNothing() async {
        let (m, _, files, opened) = model()
        await m.openLink("https://example.com/" + String(repeating: "a", count: LinkRules.maxLength), from: LinkSource(machineId: "box"))
        await m.openLink("./" + String(repeating: "a", count: LinkRules.maxLength), from: LinkSource(machineId: "box", terminalId: "t1"))
        #expect(opened.urls.isEmpty && files.resolves.isEmpty && m.filePanel.pendingOpen == nil && m.commands.toasts.toasts.isEmpty)
    }
}
