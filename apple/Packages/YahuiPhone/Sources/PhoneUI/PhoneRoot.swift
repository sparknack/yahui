#if os(iOS)
import AppState
import DesignSystem
import PhoneState
import SwiftUI

/// The app's root: Home's tabs, each with its navigation stack (design:
/// Workspace window › iPhone; iPhone has no sidebar, Home is the root screen).
public struct PhoneRoot: View {
    let env: PhoneEnvironment
    @Environment(\.scenePhase) private var phase
    @Environment(\.horizontalSizeClass) private var width

    public init(env: PhoneEnvironment) { self.env = env }

    public var body: some View {
        Group {
            if width == .regular {
                PadRoot(env: env)
            } else {
                HomeTabs(env: env)
            }
        }
        // A failed or refused action says why, on iPhone and iPad alike (the Mac's toasts, its words).
        .overlay(alignment: .top) { NoticeBanner(center: env.model.commands.toasts) }
        .yahuiThemeRoot()
        .onChange(of: phase) { _, p in
            // The network debug capsule's probes pause in the background.
            env.netCapsule.paused = p == .background
            if p == .active {
                env.lock.becameActive()
                env.becameActive()
            } else {
                env.lock.resignActive(background: p == .background)
                if p == .background { env.enteredBackground() }
            }
            LockCover.shared.update(lock: env.lock)
        }
        .onChange(of: env.lock.showsContent) { _, _ in LockCover.shared.update(lock: env.lock) }
        .onAppear { LockCover.shared.update(lock: env.lock) }
        .onChange(of: env.model.refreshCount) { _, _ in env.prune() }
        // The pane modes chosen (or dropped) anywhere come back with the stack.
        .onChange(of: env.model.chats.modes) { _, m in env.nav.followModes(m) }
    }
}

/// Shared look of the phone's glass controls (design: iPhone shell: 44pt
/// glass circles and capsules, separated from content by the material alone).
struct GlassCircle<Label: View>: View {
    let label: Label
    init(@ViewBuilder label: () -> Label) { self.label = label() }
    var body: some View {
        label
            .frame(width: 44, height: 44)
            .glassEffect(.regular.interactive(), in: Circle())
    }
}
#endif
