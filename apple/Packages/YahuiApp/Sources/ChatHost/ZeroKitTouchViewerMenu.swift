import AppState
#if os(iOS)
import SwiftUI
#endif

/// An action of the touch viewer's menu for the file it shows.
public enum ZeroKitViewerTouchAction: Equatable, Sendable {
    /// Markdown's Preview and Source.
    case previewSource
    /// Where the view's text is searched: a file's text, Markdown's source, a diff.
    case find
    /// A file's text and Markdown's source.
    case wrapLines
    /// A diff's previous and next change (in the bar, not the menu).
    case changeSteps
    /// A diff side by side or unified, where the viewer has room for side by side.
    case diffLayout
    /// The changed file itself, in a tab beside the diff: where the viewer has tabs, and the file was not deleted.
    case openFile
    /// The whole text of a file or of Markdown's source, once it has been read.
    case copyFile
    case copyPatch
    case copyPath

    /// The actions offered for `tab`, in the menu's order: `sideBySideRoom`, the viewer has room for a diff side by
    /// side; `hasTabs`, it shows tabs (another file opens beside the shown one).
    @MainActor public static func offered(for tab: ZeroKitViewerTab, sideBySideRoom: Bool = false, hasTabs: Bool = false) -> [Self] {
        let markdown: Bool = { if case .markdown = tab.content { return true } else { return false } }()
        let textDiff: Bool = { if case .diff = tab.content { return true } else { return false } }()
        let whole: Bool = {
            switch tab.content {
            case .text(_, _, _, _, let partial): return !partial
            case .markdown: return true
            default: return false
            }
        }()
        let wraps: Bool = {
            switch tab.content {
            case .text: return true
            case .markdown: return tab.showMarkdownSource
            default: return false
            }
        }()
        var out: [Self] = []
        if markdown { out.append(.previewSource) }
        if wraps || tab.isDiff { out.append(.find) }
        if wraps { out.append(.wrapLines) }
        if textDiff { out.append(.changeSteps) }
        if textDiff && sideBySideRoom { out.append(.diffLayout) }
        if tab.isDiff && hasTabs && tab.file.diff?.status != "deleted" { out.append(.openFile) }
        if whole { out.append(.copyFile) }
        if tab.isDiff { out.append(.copyPatch) }
        out.append(.copyPath)
        return out
    }
}

#if os(iOS)
/// The touch viewer's actions for the file it shows (`ZeroKitViewerTouchAction.offered`), behind `label`: the iPhone's
/// sheets put it in their bar's trailing slot, the iPad's file panel at the end of its bar.
public struct ZeroKitTouchViewerMenu<Label: View>: View {
    let viewer: ZeroKitViewerController
    let hasTabs: Bool
    let label: Label

    public init(viewer: ZeroKitViewerController, hasTabs: Bool = false, @ViewBuilder label: () -> Label) {
        self.viewer = viewer
        self.hasTabs = hasTabs
        self.label = label()
    }

    public var body: some View {
        if let tab = viewer.activeTab {
            let v = viewer
            // `diffWide` is read so a change of the room offers or withdraws the layout.
            let offered = ZeroKitViewerTouchAction.offered(for: tab, sideBySideRoom: viewer.diffWide || viewer.maximized, hasTabs: hasTabs)
            Menu {
                if offered.contains(.previewSource) {
                    Picker(selection: Binding(get: { tab.showMarkdownSource },
                                              set: { if $0 != tab.showMarkdownSource { v.command("togglePreview", tabId: tab.id) } })) {
                        Text(L10n.t("viewer.preview")).tag(false)
                        Text(L10n.t("viewer.source")).tag(true)
                    } label: { EmptyView() }
                    .pickerStyle(.inline)
                }
                if offered.contains(.find) {
                    Button(L10n.t("viewer.find"), systemImage: "magnifyingglass") { v.touchFind.open() }
                }
                if offered.contains(.wrapLines) {
                    Toggle(L10n.t("viewer.wrap"), isOn: Binding(get: { v.wrapLines },
                                                                set: { if $0 != v.wrapLines { v.command("toggleWrap", tabId: tab.id) } }))
                }
                if offered.contains(.diffLayout) {
                    Picker(selection: Binding(get: { v.diffLayout }, set: { v.setDiffLayout($0) })) {
                        Text(L10n.t("viewer.unified")).tag("unified")
                        Text(L10n.t("viewer.sideBySide")).tag("split")
                    } label: { EmptyView() }
                    .pickerStyle(.inline)
                }
                if offered.contains(.openFile) {
                    Button(L10n.t("viewer.openFile"), systemImage: "doc.text") { v.command("openFile", tabId: tab.id) }
                }
                if offered.contains(.copyFile) { Button(L10n.t("viewer.copyFile")) { v.command("copyFile", tabId: tab.id) } }
                if offered.contains(.copyPatch) { Button(L10n.t("viewer.copyPatch")) { v.command("copyPatch", tabId: tab.id) } }
                Button(L10n.t("command.copyPath")) { v.command("copyPath", tabId: tab.id) }
            } label: {
                label
            }
            .accessibilityLabel(L10n.t("viewer.actions"))
        }
    }
}

/// A diff's previous and next change, each scrolled to (they wrap), for the bar beside the menu: `glyph` draws a
/// symbol as the bar draws its controls. Nothing for anything else.
public struct ZeroKitTouchViewerChangeSteps<Glyph: View>: View {
    let viewer: ZeroKitViewerController
    let glyph: (String) -> Glyph

    public init(viewer: ZeroKitViewerController, @ViewBuilder glyph: @escaping (String) -> Glyph) {
        self.viewer = viewer
        self.glyph = glyph
    }

    public var body: some View {
        if let tab = viewer.activeTab, ZeroKitViewerTouchAction.offered(for: tab).contains(.changeSteps) {
            let v = viewer
            Button { v.command("prevHunk") } label: { glyph("chevron.up") }
                .accessibilityLabel(L10n.t("viewer.previousChange"))
                .accessibilityIdentifier("fileViewer.previousChange")
            Button { v.command("nextHunk") } label: { glyph("chevron.down") }
                .accessibilityLabel(L10n.t("viewer.nextChange"))
                .accessibilityIdentifier("fileViewer.nextChange")
        }
    }
}
#endif
