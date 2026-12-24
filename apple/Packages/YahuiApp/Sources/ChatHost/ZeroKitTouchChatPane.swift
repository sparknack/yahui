#if os(iOS)
import AppState
import DesignSystem
import SwiftUI

/// A chat drawn by ZeroKit on touch with its message box: the iPhone's pane and the iPad's chat plate. The
/// conversation fills the view and the keyboard never resizes it: the message box, the pending request's dock right
/// over the box and a docked keyboard lie over its bottom, which the chat insets by their height as they move. The box
/// and the dock are at most as wide as the conversation's column, centred under it. Find (the pane menu's Find in
/// Chat) puts its bar where the box is; the box stays laid out under it, hidden, so its draft and its state are as they
/// were when find closes.
public struct ZeroKitTouchChatPane: View {
    let model: AppModel
    let controller: ZeroKitChatController
    let machineId: String
    let paneId: String
    /// False for a pane drawn beside the shown one (the iPhone's tab pager): drawn, never touchable or focused.
    let interactive: Bool
    /// Of several chats on screen (the iPad's plates), the focused one: only its box holds the keyboard, and only its
    /// conversation scrolls to the start on a status bar tap. Always true on the iPhone.
    let focused: Bool
    @State private var composerHeight: CGFloat = 0
    @State private var findBarHeight: CGFloat = 0
    /// A text entry of the request dock holds the keyboard: the message box steps aside.
    @State private var requestEditing = false
    @Environment(\.theme) private var theme

    public init(model: AppModel, machineId: String, paneId: String, interactive: Bool = true, focused: Bool = true) {
        self.model = model; self.machineId = machineId; self.paneId = paneId
        self.controller = ZeroKitChatRegistry.shared.controller(machineId: machineId, paneId: paneId, model: model)
        self.interactive = interactive; self.focused = focused
    }

    public var body: some View {
        let finding = interactive && controller.touchFind.isOpen
        // The box's glass and the dock are inset 10 pt at each side.
        let column = controller.columnTextMaxWidth.map { $0 + 20 } ?? .infinity
        ZStack(alignment: .bottom) {
            ZeroKitTouchChatView(controller: controller, session: model.chatSession(machineId, paneId),
                                 launchJSON: model.paneLaunch(machineId, paneId)?.json, theme: theme,
                                 settings: ZeroKitChatSettings(model.preferences), showFrameRate: model.preferences.showFrameRate,
                                 interactive: interactive, bottomOverlay: finding ? findBarHeight : composerHeight,
                                 scrollsToTop: interactive && focused)
                .ignoresSafeArea(.keyboard, edges: .bottom)
            VStack(spacing: 6) {
                ZeroKitTouchRequestDock(requests: controller.requests, theme: theme, editing: $requestEditing)
                    .frame(maxWidth: column)
                if !requestEditing || controller.requests.pending.isEmpty {
                    // While find is open the box is drawn as a neighbour page's (never focused, hidden from
                    // accessibility); its draft is its own state, kept.
                    ComposerBoxView(app: model, link: controller.composerLink, interactive: interactive && !finding,
                                    focusedPane: focused, maxWidth: controller.columnTextMaxWidth)
                }
            }
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { composerHeight = $0 }
            .opacity(finding ? 0 : 1)
            .allowsHitTesting(!finding)
            .accessibilityHidden(finding)
            if finding {
                ZeroKitTouchFindBar(controller: controller)
                    .frame(maxWidth: column)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { findBarHeight = $0 }
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
    }
}
#endif
