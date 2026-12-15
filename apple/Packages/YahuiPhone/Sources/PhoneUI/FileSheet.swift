#if os(iOS)
import AppState
import ChatHost
import DesignSystem
import PhoneState
import SwiftUI

// The iPhone's file viewer: no panel and no file tabs; a
// file link tapped in a chat opens a bottom sheet with the viewer (one file,
// its title and a close button; swipe down dismisses), the same reads as the
// Mac's, the page's phone layout with the chat's text-size zoom.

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
}

struct PhoneFileSheet: View {
    let env: PhoneEnvironment
    let open: FilePanelStore.PendingOpen
    let close: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        NavigationStack {
            ViewerView(controller: env.viewer)
                .ignoresSafeArea(.container, edges: .bottom)
                .navigationTitle(open.file.displayName)
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button(PL10n.t("pane.done"), action: close).accessibilityIdentifier("fileSheet.close")
                    }
                }
        }
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
        .accessibilityIdentifier("fileSheet")
        .onAppear {
            let v = env.viewer
            v.setTheme(theme.id)
            v.open(open)
        }
        // The system's full-screen player covers the sheet for a while: the sheet stays open under it.
        .onDisappear { if !MediaFullScreen.isUp { env.viewer.closeAll() } }
        // The viewer's reads follow the client (a reconnect makes a new one).
        .onChange(of: env.model.client.map { ObjectIdentifier($0) }) { _, _ in env.viewer.followClient() }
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
