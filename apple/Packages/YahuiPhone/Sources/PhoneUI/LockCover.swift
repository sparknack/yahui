#if os(iOS)
import AppState
import PhoneState
import SwiftUI
import UIKit

/// Require Face ID: a window above everything (sheets included) while the
/// app is locked or not active. Locked, it shows only the lock and Unlock;
/// inactive, it is a plain cover, so the app switcher's snapshot holds no
/// machine or conversation. Nothing behind it is drawn into it.
@MainActor final class LockCover {
    static let shared = LockCover()
    private var window: UIWindow?

    func update(lock: AppLock) {
        if lock.showsContent {
            window?.isHidden = true
            window = nil
            return
        }
        guard let scene = UIApplication.shared.connectedScenes
            .compactMap({ $0 as? UIWindowScene })
            .first(where: { $0.activationState != .unattached }) else { return }
        let host: UIHostingController<LockView>
        if let w = window, let h = w.rootViewController as? UIHostingController<LockView> {
            host = h
            host.rootView = LockView(lock: lock)
        } else {
            host = UIHostingController(rootView: LockView(lock: lock))
            let w = UIWindow(windowScene: scene)
            w.windowLevel = .alert + 1
            w.rootViewController = host
            window = w
        }
        window?.isHidden = false
        window?.makeKeyAndVisible()
    }
}

/// The lock screen: the app's name, Unlock with Face ID (or Touch ID,
/// Optic ID, Passcode), and why the last attempt failed. No content.
struct LockView: View {
    let lock: AppLock

    var body: some View {
        ZStack {
            Color(uiColor: .systemBackground).ignoresSafeArea()
            if lock.locked {
                VStack(spacing: 16) {
                    Image(systemName: "lock.fill").font(.system(size: 40)).foregroundStyle(.secondary)
                    Text(PL10n.t("lock.title")).font(.headline)
                    Button(PL10n.t("lock.unlock", DeviceOwnerAuth.kind.name)) {
                        Task { await lock.unlock(reason: PL10n.t("lock.reason"), authenticate: DeviceOwnerAuth.authenticate) }
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(lock.authenticating)
                    .accessibilityIdentifier("lock.unlock")
                    if let f = lock.failure { Text(f).font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center) }
                }
                .padding(32)
                .task {
                    // Ask at once when the cover appears locked (the system sheet).
                    await lock.unlock(reason: PL10n.t("lock.reason"), authenticate: DeviceOwnerAuth.authenticate)
                }
            }
        }
    }
}
#endif
