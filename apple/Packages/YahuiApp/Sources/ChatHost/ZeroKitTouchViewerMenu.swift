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
    case copyPatch
    case copyPath

    /// The actions offered for `tab`, in the menu's order.
    @MainActor public static func offered(for tab: ZeroKitViewerTab) -> [Self] {
        let markdown: Bool = { if case .markdown = tab.content { return true } else { return false } }()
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
    let label: Label

    public init(viewer: ZeroKitViewerController, @ViewBuilder label: () -> Label) {
        self.viewer = viewer
        self.label = label()
    }

    public var body: some View {
        if let tab = viewer.activeTab {
            let v = viewer
            let offered = ZeroKitViewerTouchAction.offered(for: tab)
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
                if offered.contains(.copyPatch) { Button(L10n.t("viewer.copyPatch")) { v.command("copyPatch", tabId: tab.id) } }
                Button(L10n.t("command.copyPath")) { v.command("copyPath", tabId: tab.id) }
            } label: {
                label
            }
            .accessibilityLabel(L10n.t("viewer.actions"))
        }
    }
}
#endif
