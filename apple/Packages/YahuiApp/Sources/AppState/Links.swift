import Foundation

// Links in terminals, messages and files: what a link is (`LinkRules.classify`), how its target is
// shown and copied, its menu, and the one opener (`AppModel.openLink`). A link's text comes from a
// program or an agent and is not trusted (docs/00-design-decisions.md): only http, https and mailto
// leave Yahui; a loopback address of another machine goes through a forward; a path opens in the
// read-only file viewer on the link's machine, never with the system's opener.

/// What a link opens as, after the checks.
public enum LinkTarget: Equatable, Sendable {
    /// http, https, mailto: this device's browser or mail app.
    case web(URL)
    /// A loopback http, https, ws or wss address of another machine: through a forward.
    case forwarded(String)
    /// A path, or a `file:` URL's decoded path (its host dropped), its line suffix kept.
    case file(String)
    case refused(LinkRefusal)
}

/// Why a link is not opened.
public enum LinkRefusal: Equatable, Sendable {
    /// A scheme other than http, https and mailto (ws and wss without a forward); its name, lowercased.
    case scheme(String)
    /// Invisible characters (`LinkRules.hidden`).
    case hiddenCharacters
    /// An http or https link with a user name or password before its host (`user@host`): what it shows
    /// first is not where it goes.
    case userinfo
}

/// A link's menu items, in the order `LinkRules.menu` lists them.
public enum LinkMenuItem: Equatable, Sendable, CaseIterable {
    case copyAddress, openLink, openFile, openThroughForward, copyForwarded, stopForwarding

    public var title: String {
        switch self {
        case .copyAddress: L10n.t("link.copyAddress")
        case .openLink: L10n.t("link.openLink")
        case .openFile: L10n.t("link.openFile")
        case .openThroughForward: L10n.t("link.openThroughForward")
        case .copyForwarded: L10n.t("link.copyForwarded")
        case .stopForwarding: L10n.t("link.stopForwarding")
        }
    }
}

/// Where a link was: the machine its paths and loopback addresses belong to, and the workspace,
/// terminal or conversation a relative path is resolved for.
public struct LinkSource: Equatable, Sendable {
    public var machineId: String
    public var workspaceId: String?
    public var terminalId: String?
    public var conversationId: String?
    public init(machineId: String, workspaceId: String? = nil, terminalId: String? = nil, conversationId: String? = nil) {
        self.machineId = machineId; self.workspaceId = workspaceId; self.terminalId = terminalId; self.conversationId = conversationId
    }
}

public enum LinkRules {
    /// What `raw` opens as. `forwards`: whether the link would go through a forward
    /// (`ForwardStore.plan` is non-nil for the link's machine).
    public static func classify(_ raw: String, forwards: (String) -> Bool) -> LinkTarget {
        if hasHidden(raw) { return .refused(.hiddenCharacters) }
        guard let scheme = scheme(of: raw) else { return .file(raw) }
        switch scheme {
        case "http", "https":
            if authority(of: raw)?.contains("@") == true { return .refused(.userinfo) }
            if forwards(raw) { return .forwarded(raw) }
            return URL(string: raw).map(LinkTarget.web) ?? .refused(.scheme(scheme))
        case "ws", "wss":
            return forwards(raw) ? .forwarded(raw) : .refused(.scheme(scheme))
        case "mailto":
            return URL(string: raw).map(LinkTarget.web) ?? .refused(.scheme(scheme))
        case "file":
            let path = filePath(raw)
            return hasHidden(path) ? .refused(.hiddenCharacters) : .file(path)
        default:
            return .refused(.scheme(scheme))
        }
    }

    /// The longest text offered as a link, in Unicode scalars: a longer one is no link anywhere (`offered`).
    public static let maxLength = 2_048

    /// Whether `raw` is short enough to be offered as a link (`maxLength`).
    public static func offered(_ raw: String) -> Bool { raw.unicodeScalars.dropFirst(maxLength).isEmpty }

    /// `raw` as the part its shown form never cuts and the rest: a `scheme://` link's scheme and authority
    /// (its host, with a port or a user name), a `mailto:` link's address; a path is all rest.
    public static func split(_ raw: String) -> (head: Substring, rest: Substring) {
        let end: String.Index
        if let a = authority(of: raw) {
            end = a.endIndex
        } else if scheme(of: raw) == "mailto" {
            end = raw.firstIndex(where: { $0 == "?" || $0 == "#" }) ?? raw.endIndex
        } else {
            end = raw.startIndex
        }
        return (raw[..<end], raw[end...])
    }

    /// The most characters a menu's title shows of a link (`title`).
    public static let titleLength = 100

    /// A menu's title for `raw`: its shown form (`display`), at most `titleLength` characters; a longer one
    /// loses the middle of what follows its scheme and host (`split`), which stay whole.
    public static func title(_ raw: String) -> String {
        let parts = split(raw)
        let head = display(String(parts.head)), rest = display(String(parts.rest))
        guard head.count + rest.count > titleLength, !rest.isEmpty else { return head + rest }
        let keep = max(0, titleLength - head.count - 1)
        return head + String(rest.prefix(keep - keep / 2)) + "…" + String(rest.suffix(keep / 2))
    }

    /// The target as shown (the pill, a menu's title): hidden characters as `⟨U+202E⟩`.
    public static func display(_ raw: String) -> String {
        var out = String.UnicodeScalarView()
        for u in raw.unicodeScalars {
            if hidden(u) {
                let hex = String(u.value, radix: 16, uppercase: true)
                out.append(contentsOf: "⟨U+\(String(repeating: "0", count: max(0, 4 - hex.count)))\(hex)⟩".unicodeScalars)
            } else {
                out.append(u)
            }
        }
        return String(out)
    }

    /// What Copy Link Address copies: a relative path joined with `cwd` (the terminal's or the
    /// conversation's folder) when it is known; anything else as written.
    public static func address(_ raw: String, target: LinkTarget, cwd: String?) -> String {
        guard case .file = target, let cwd, !cwd.isEmpty, !raw.hasPrefix("/"), !raw.hasPrefix("~"),
              scheme(of: raw) == nil else { return raw }
        return (cwd.hasSuffix("/") ? String(cwd.dropLast()) : cwd) + "/" + (raw.hasPrefix("./") ? String(raw.dropFirst(2)) : raw)
    }

    /// The menu, top to bottom: Copy Link Address, then the open item; for a forwarded link Copy
    /// Forwarded Address, and Stop Forwarding while that forward exists. A refused link: Copy only.
    public static func menu(_ target: LinkTarget, forwardExists: Bool) -> [LinkMenuItem] {
        switch target {
        case .web: [.copyAddress, .openLink]
        case .file: [.copyAddress, .openFile]
        case .forwarded: [.copyAddress, .openThroughForward, .copyForwarded] + (forwardExists ? [.stopForwarding] : [])
        case .refused: [.copyAddress]
        }
    }

    /// Schemes written without `//` after the colon; any other name needs it, so `foo.rs:12` is a path.
    static let bareSchemes: Set<String> = ["mailto", "file", "tel", "news", "magnet", "ssh", "javascript", "data"]

    /// The scheme `raw` starts with, lowercased: `[A-Za-z][A-Za-z0-9+.-]*:` followed by `//`, or a
    /// bare scheme's name.
    static func scheme(of raw: String) -> String? {
        guard let colon = raw.firstIndex(of: ":") else { return nil }
        let name = raw[..<colon]
        guard let first = name.first, first.isASCII, first.isLetter,
              name.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || "+.-".contains($0)) }) else { return nil }
        let s = name.lowercased()
        return raw[raw.index(after: colon)...].hasPrefix("//") || bareSchemes.contains(s) ? s : nil
    }

    /// The authority of a `scheme://` link: after the `//`, up to the first `/`, `?` or `#` (a user name and
    /// password with their `@`, the host, a port); nil for anything else.
    static func authority(of raw: String) -> Substring? {
        guard scheme(of: raw) != nil, let colon = raw.firstIndex(of: ":") else { return nil }
        let after = raw[raw.index(after: colon)...]
        guard after.hasPrefix("//") else { return nil }
        let start = after.index(after.startIndex, offsetBy: 2)
        let rest = raw[start...]
        return rest[..<(rest.firstIndex(where: { $0 == "/" || $0 == "?" || $0 == "#" }) ?? rest.endIndex)]
    }

    /// A `file:` URL's path: its host dropped, percent-decoded; a `#L12` line kept, any other
    /// fragment and a query dropped.
    static func filePath(_ raw: String) -> String {
        var rest = raw.dropFirst("file:".count)
        var line = ""
        if let h = rest.firstIndex(of: "#") {
            let fragment = rest[rest.index(after: h)...]
            if fragment.first == "L", fragment.dropFirst().first?.isNumber == true { line = "#" + fragment }
            rest = rest[..<h]
        }
        if let q = rest.firstIndex(of: "?") { rest = rest[..<q] }
        if rest.hasPrefix("//") {
            rest = rest.dropFirst(2)
            rest = rest.firstIndex(of: "/").map { rest[$0...] } ?? "/"
        }
        let path = String(rest)
        return (path.removingPercentEncoding ?? path) + line
    }

    static func hasHidden(_ s: String) -> Bool { s.unicodeScalars.contains(where: hidden) }

    /// Characters a link may not hide: controls (C0, C1, DEL), format characters (bidirectional controls,
    /// zero-width characters, the soft hyphen, tags), line and paragraph separators, and the other
    /// default-ignorable code points (Hangul fillers, variation selectors).
    static func hidden(_ u: Unicode.Scalar) -> Bool {
        switch u.properties.generalCategory {
        case .control, .format, .lineSeparator, .paragraphSeparator: true
        default: u.properties.isDefaultIgnorableCodePoint
        }
    }
}

extension AppModel {
    /// Opens a link of a terminal, a message or a file by the rules above: a web link with
    /// `openExternal`; a forwarded one through its forward (made or reused, said in a toast), then
    /// the Mac's browser or the iPhone's and iPad's web sheet, where the forward lives; a path in the
    /// file viewer, resolved on `from`'s machine for its terminal or conversation (`openFileLink`;
    /// `line`: where it shows when the link names none); a refused link only in a toast; a text too long
    /// to be a link (`LinkRules.offered`) not at all.
    public func openLink(_ raw: String, from: LinkSource, line: Int? = nil) async {
        guard LinkRules.offered(raw) else { return }
        let machineId = from.machineId
        switch LinkRules.classify(raw, forwards: { forwards.plan($0, machineId: machineId) != nil }) {
        case .web(let url):
            openExternal(url)
        case .forwarded(let url):
            guard let r = await forwards.open(url, machineId: machineId), let u = URL(string: r) else { return }
            #if os(macOS)
            openExternal(u)
            #else
            let f = forwards.forwards.first { $0.machineId == machineId && Int($0.localPort) == u.port }
            forwards.webSheet = ForwardStore.WebSheet(url: r, forwardId: f?.id)
            #endif
        case .file(let path):
            await openFileLink(machineId: machineId, link: path, workspaceId: from.workspaceId, terminalId: from.terminalId,
                               conversationId: from.conversationId, line: line)
        case .refused(.scheme(let s)):
            commands.toasts.show(.error, L10n.t("link.refusedScheme", s), key: "link:refused")
        case .refused(.hiddenCharacters):
            commands.toasts.show(.error, L10n.t("link.refusedHidden"), key: "link:refused")
        case .refused(.userinfo):
            commands.toasts.show(.error, L10n.t("link.refusedUserinfo"), key: "link:refused")
        }
    }
}
