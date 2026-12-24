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

    /// Both reach down to the sheet's bottom edge; the ZeroKit viewer's find bar stays above the safe area's bottom.
    var body: some View {
        if env.viewerIsZeroKit {
            ZeroKitTouchViewerBody(controller: env.zeroKitViewer, inSheet: true)
        } else {
            ViewerView(controller: env.viewer).ignoresSafeArea(.container, edges: .bottom)
        }
    }
}

/// The viewer's actions for the file it shows, in the sheet bar's trailing slot. ZeroKit only: the page draws its own.
struct PhoneViewerMenu: View {
    let env: PhoneEnvironment

    /// A diff's previous and next change beside the menu, in one item of the bar that holds each as its own element:
    /// the menu's element is the menu alone.
    var body: some View {
        if env.viewerIsZeroKit {
            HStack(spacing: 0) {
                ZeroKitTouchViewerChangeSteps(viewer: env.zeroKitViewer) { Image(systemName: $0) }
                ZeroKitTouchViewerMenu(viewer: env.zeroKitViewer) { Image(systemName: "ellipsis.circle") }
                    .accessibilityIdentifier("fileSheet.menu")
            }
            .accessibilityElement(children: .contain)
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
            guard !MediaFullScreen.isUp else { return }
            if env.viewerIsZeroKit { env.zeroKitViewer.closeAll() } else { env.viewer.closeAll() }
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
