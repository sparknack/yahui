#if os(iOS)
import AppState
import ChatHost
import DesignSystem
import PhoneState
import SwiftUI

// The iPhone's file viewer: no panel and no file tabs; a
// file link tapped in a chat opens a bottom sheet with the viewer (one file,
// its title and a close button; swipe down dismisses), the same reads as the
// Mac's. Drawn by the renderer the settings choose: ZeroKit's touch viewer, or
// the page's phone layout with the chat's text-size zoom.

extension FilePanelStore.PendingOpen: @retroactive Identifiable {
    public var id: Int { serial }
}

extension PhoneEnvironment {
    var viewer: ViewerController {
        if let v = viewerStorage as? ViewerController { return v }
        let v = ViewerController(model: model, platform: "phone")
        viewerStorage = v
        return v
    }

    var zeroKitViewer: ZeroKitViewerController {
        if let v = zeroKitViewerStorage as? ZeroKitViewerController { return v }
        let v = ZeroKitViewerController(model: model)
        zeroKitViewerStorage = v
        return v
    }

    /// The file viewer is drawn by ZeroKit (Settings › Renderer).
    var viewerIsZeroKit: Bool { model.filePanel.viewerRenderer == .zerokit }
}

/// The viewer of the file sheet and the Changes sheet's diff, drawn by the renderer the settings choose.
struct PhoneViewerBody: View {
    let env: PhoneEnvironment
    @Environment(\.theme) private var theme

    var body: some View {
        if env.viewerIsZeroKit {
            PhoneZeroKitViewerBody(viewer: env.zeroKitViewer)
        } else {
            ViewerView(controller: env.viewer)
        }
    }
}

/// The viewer drawn by ZeroKit, and while find is open the chat's find bar over its bottom (above the keyboard while
/// it is up): what lies from the bar's top down to the viewer's bottom is room past the end of the content.
private struct PhoneZeroKitViewerBody: View {
    let viewer: ZeroKitViewerController
    @State private var viewerBottom: CGFloat = 0
    @State private var findBarTop: CGFloat = 0
    @Environment(\.theme) private var theme

    var body: some View {
        let finding = viewer.touchFind.isOpen
        ZStack(alignment: .bottom) {
            ZeroKitTouchViewerView(controller: viewer, theme: theme, inSheet: true, bottomOverlay: finding ? max(0, viewerBottom - findBarTop) : 0,
                                   textZoom: viewer.model?.preferences.chatZoomPercent ?? 100)
                .ignoresSafeArea(.keyboard, edges: .bottom)
                .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).maxY } action: { viewerBottom = $0 }
            if finding {
                ZeroKitTouchFindBar(viewer: viewer)
                    .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).minY } action: { findBarTop = $0 }
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
    }
}

/// The viewer's actions for the file it shows, in the sheet bar's trailing slot: Markdown's Preview and Source, Find
/// where the view's text is searched (a file's text, Markdown's source, a diff), Wrap Lines for a file's text, Copy
/// Patch for a diff, Copy Path. ZeroKit only: the page draws its own.
struct PhoneViewerMenu: View {
    let env: PhoneEnvironment

    var body: some View {
        if env.viewerIsZeroKit, let tab = env.zeroKitViewer.activeTab {
            let v = env.zeroKitViewer
            let isMarkdown: Bool = { if case .markdown = tab.content { return true } else { return false } }()
            let wraps: Bool = {
                switch tab.content {
                case .text: return true
                case .markdown: return tab.showMarkdownSource
                default: return false
                }
            }()
            Menu {
                if isMarkdown {
                    Picker(selection: Binding(get: { tab.showMarkdownSource },
                                              set: { if $0 != tab.showMarkdownSource { v.command("togglePreview", tabId: tab.id) } })) {
                        Text(PL10n.t("viewer.preview")).tag(false)
                        Text(PL10n.t("viewer.source")).tag(true)
                    } label: { EmptyView() }
                    .pickerStyle(.inline)
                }
                if wraps || tab.isDiff {
                    Button(PL10n.t("viewer.find"), systemImage: "magnifyingglass") {
                        v.touchFind.open()
                    }
                }
                if wraps {
                    Toggle(PL10n.t("viewer.wrap"), isOn: Binding(get: { v.wrapLines },
                                                                 set: { if $0 != v.wrapLines { v.command("toggleWrap", tabId: tab.id) } }))
                }
                if tab.isDiff { Button(PL10n.t("viewer.copyPatch")) { v.command("copyPatch", tabId: tab.id) } }
                Button(PL10n.t("viewer.copyPath")) { v.command("copyPath", tabId: tab.id) }
            } label: {
                Image(systemName: "ellipsis.circle")
            }
            .accessibilityLabel(PL10n.t("viewer.actions"))
            .accessibilityIdentifier("fileSheet.menu")
        }
    }
}

struct PhoneFileSheet: View {
    let env: PhoneEnvironment
    let open: FilePanelStore.PendingOpen
    let close: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        NavigationStack {
            PhoneViewerBody(env: env)
                .ignoresSafeArea(.container, edges: .bottom)
                .navigationTitle(open.file.displayName)
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button(PL10n.t("pane.done"), action: close).accessibilityIdentifier("fileSheet.close")
                    }
                    ToolbarItem(placement: .primaryAction) { PhoneViewerMenu(env: env) }
                }
        }
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
        .accessibilityIdentifier("fileSheet")
        .onAppear {
            if env.viewerIsZeroKit {
                let v = env.zeroKitViewer
                v.setTheme(theme.id)
                v.open(open)
            } else {
                let v = env.viewer
                v.setTheme(theme.id)
                v.open(open)
            }
        }
        // The system's full-screen player covers the sheet for a while: the sheet stays open under it.
        .onDisappear {
            if env.viewerIsZeroKit { env.zeroKitViewer.closeAll() } else if !MediaFullScreen.isUp { env.viewer.closeAll() }
        }
        // The viewer's reads follow the client (a reconnect makes a new one).
        .onChange(of: env.model.client.map { ObjectIdentifier($0) }) { _, _ in
            if env.viewerIsZeroKit { env.zeroKitViewer.followClient() } else { env.viewer.followClient() }
        }
    }
}

/// The sheet on the pane screen: shown when a link asked to open a file.
struct PhoneFileSheetHost: ViewModifier {
    let env: PhoneEnvironment
    /// Whether this host shows it: the pane screen's stands aside while the sub-agent sheet is up
    /// (that sheet has its own host, so the file sheet opens over it).
    var active: () -> Bool = { !SubagentSheets.shared.isShown && !SubagentSheets.shared.inTasks }
    @State private var shown: FilePanelStore.PendingOpen?

    func body(content: Content) -> some View {
        content
            .onChange(of: env.model.filePanel.pendingOpen) { _, p in if let p, active() { shown = p } }
            .sheet(item: $shown) { p in PhoneFileSheet(env: env, open: p) { shown = nil } }
    }
}
#endif
