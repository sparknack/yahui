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
/// Where the container keeps the keyboard from pushing its content (the iPad's grid), `keyboardLift` is the part of a
/// docked keyboard over the pane's bottom: the box and the find bar ride on the keyboard's edge with its motion, and
/// the conversation, which follows the keyboard itself, keeps its size.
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
    /// The points of a docked keyboard over the pane's bottom that its container does not avoid (0: none, or the
    /// container lets the keyboard push the box up, as the iPhone's pane does).
    let keyboardLift: CGFloat
    /// The box is hidden by an appearance rule (`Preferences.automaticallyHidesInput`: a muted pane, a pane not
    /// focused among several), apart from Show or Hide Composer; its draft stays.
    let automaticallyHideComposer: Bool
    @State private var composerHeight: CGFloat = 0
    @State private var findBarHeight: CGFloat = 0
    /// A text entry of the request dock holds the keyboard: the message box steps aside.
    @State private var requestEditing = false
    @Environment(\.theme) private var theme

    /// The keyboard's own motion: the spring UIKit moves a docked keyboard with.
    private static let keyboardMotion = Animation.interpolatingSpring(mass: 3, stiffness: 1000, damping: 500)

    public init(model: AppModel, machineId: String, paneId: String, interactive: Bool = true, focused: Bool = true,
                keyboardLift: CGFloat = 0, automaticallyHideComposer: Bool = false) {
        self.model = model; self.machineId = machineId; self.paneId = paneId
        self.controller = ZeroKitChatRegistry.shared.controller(machineId: machineId, paneId: paneId, model: model)
        self.interactive = interactive; self.focused = focused; self.keyboardLift = keyboardLift
        self.automaticallyHideComposer = automaticallyHideComposer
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
                                 scrollsToTop: interactive && focused, automaticallyHideComposer: automaticallyHideComposer)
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
            // Outside the measured height: the conversation counts the keyboard itself.
            .animation(Self.keyboardMotion) { $0.padding(.bottom, keyboardLift) }
            .opacity(finding ? 0 : 1)
            .allowsHitTesting(!finding)
            .accessibilityHidden(finding)
            if finding {
                ZeroKitTouchFindBar(controller: controller)
                    .frame(maxWidth: column)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { findBarHeight = $0 }
                    .animation(Self.keyboardMotion) { $0.padding(.bottom, keyboardLift) }
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
            // ⌘F on a keyboard: find in the focused chat, as its menu's Find in Chat.
            if interactive && focused && !finding {
                Button("Find in Chat") { controller.touchFind.open() }
                    .keyboardShortcut("f", modifiers: .command)
                    .frame(width: 0, height: 0)
                    .opacity(0)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            }
        }
    }
}
#endif
