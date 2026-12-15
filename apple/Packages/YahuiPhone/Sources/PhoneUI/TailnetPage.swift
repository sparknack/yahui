#if os(iOS)
import AppState
import AuthenticationServices
import PhoneState
import SwiftUI
import UIKit

/// Settings › Tailscale (docs/02-gateway/02.09): Use Tailscale, the node's state while it is on (Sign In…,
/// waiting for approval, or the tailnet with this device's name and address and Sign Out), and the node's
/// name and control server, which change only while it is off. Offered only when the build has the node.
struct TailnetSettingsView: View {
    let tailnet: TailnetSettings
    /// The node's name as being typed: kept on Return, when the field loses focus, before the node starts
    /// and when the page closes.
    @State private var name = ""
    @FocusState private var naming: Bool

    var body: some View {
        List {
            Section {
                Toggle(PL10n.t("tailnet.use"), isOn: Binding(get: { tailnet.enabled }, set: { on in
                    if on { keepName() }
                    Task { await tailnet.setEnabled(on) }
                }))
                .accessibilityIdentifier("tailnet.toggle")
            }
            if tailnet.enabled {
                Section {
                    state(tailnet.status)
                } footer: {
                    if let p = tailnet.problem { Text(p).accessibilityIdentifier("tailnet.problem") }
                }
            }
            Section(PL10n.t("tailnet.deviceName")) {
                TextField(PL10n.t("tailnet.deviceName"), text: $name, prompt: Text(tailnet.namePlaceholder))
                    .keyboardType(.asciiCapable)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .focused($naming)
                    .onSubmit(keepName)
                    .onChange(of: naming) { _, focused in if !focused { keepName() } }
                    .disabled(!tailnet.editable)
                    .accessibilityIdentifier("tailnet.deviceName")
            }
            Section(PL10n.t("tailnet.controlServer")) {
                TextField(PL10n.t("tailnet.controlServer"),
                          text: Binding(get: { tailnet.controlURL }, set: { tailnet.setControlURL($0) }),
                          prompt: Text(PL10n.t("tailnet.controlServer.placeholder")))
                    .keyboardType(.URL)
                    .textContentType(.URL)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .disabled(!tailnet.editable)
                    .accessibilityIdentifier("tailnet.controlServer")
            }
        }
        .onAppear { name = tailnet.customName }
        .onDisappear(perform: keepName)
        .listStyle(.insetGrouped)
        .navigationTitle(PL10n.t("settings.tailnet"))
        .navigationBarTitleDisplayMode(.inline)
    }

    /// The state in the words the pairing screen's Tailscale row shows too (`TailnetSettings.stateWords`).
    @ViewBuilder private func state(_ s: TailnetInfo) -> some View {
        switch s.state {
        case .off:
            Text(tailnet.stateWords).accessibilityIdentifier("tailnet.state")
        case .starting:
            HStack {
                Text(tailnet.stateWords)
                Spacer()
                ProgressView()
            }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("tailnet.state")
        case .needsLogin:
            Button(PL10n.t("tailnet.signIn")) { Task { await tailnet.signIn() } }
                .accessibilityIdentifier("tailnet.signIn")
        case .needsApproval:
            Text(tailnet.stateWords).accessibilityIdentifier("tailnet.state")
            signOut
        case .running:
            LabeledContent(PL10n.t("tailnet.tailnet"), value: tailnet.stateWords).accessibilityIdentifier("tailnet.state")
            LabeledContent(PL10n.t("tailnet.name"), value: s.shortName).accessibilityIdentifier("tailnet.name")
            LabeledContent(PL10n.t("tailnet.address"), value: s.address ?? "")
                .textSelection(.enabled)
                .accessibilityIdentifier("tailnet.address")
            signOut
        }
    }

    private var signOut: some View {
        Button(PL10n.t("tailnet.signOut"), role: .destructive) { Task { await tailnet.signOut() } }
            .accessibilityIdentifier("tailnet.signOut")
    }

    /// The typed name to the setting (refused while on), then the field shows what was kept.
    private func keepName() {
        tailnet.setCustomName(name)
        name = tailnet.customName
    }
}

/// The node's sign-in page in the system's web authentication session. Not an ephemeral one: it shares
/// Safari's website data, so a sign-in kept in Safari is used. It shows the session the model has open
/// (`TailnetSettings.signInSession`), one at a time: a new one replaces the one before, none ends it. The app
/// stays in the foreground under it, so the node keeps running. The control server's page never calls back:
/// the session ends when the model ends it, or by itself (Cancel, in the page or in the system's prompt
/// before it), and then the model is told (`sessionEnded`).
@MainActor final class TailnetSignIn {
    static let shared = TailnetSignIn()
    /// A scheme no page uses: nothing the page does ends the session.
    static let callbackScheme = "yahui-tailnet-signin"

    /// The last session started, kept until the next one starts (an ended one is not released while it is
    /// still being dismissed), and the window it is shown over.
    private var session: ASWebAuthenticationSession?
    private var anchor: Anchor?
    /// The model's session this one shows; nil once it ended.
    private var shown: Int?
    private weak var tailnet: TailnetSettings?

    /// Follows the model's session: a new one starts, nil ends the one open.
    func show(_ s: TailnetSettings.SignInSession?, for tailnet: TailnetSettings) {
        guard s?.id != shown else { return }
        session?.cancel()
        shown = s?.id
        self.tailnet = tailnet
        guard let s else { return }
        let id = s.id
        guard let window = Self.appWindow() else {
            tailnet.sessionEnded(id)
            return
        }
        let session = ASWebAuthenticationSession(url: s.page, callback: .customScheme(Self.callbackScheme)) { @Sendable _, _ in
            Task { @MainActor in TailnetSignIn.shared.tailnet?.sessionEnded(id) }
        }
        session.prefersEphemeralWebBrowserSession = false
        let anchor = Anchor(window: window)
        session.presentationContextProvider = anchor
        self.session = session
        self.anchor = anchor
        if !session.start() { tailnet.sessionEnded(id) }
    }

    /// The app's window, not the lock's cover above it (`LockCover`).
    private static func appWindow() -> UIWindow? {
        UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows)
            .first { $0.windowLevel == .normal && !$0.isHidden }
    }

    /// The window a session is shown over (kept here: the session holds its provider weakly).
    @MainActor private final class Anchor: NSObject, ASWebAuthenticationPresentationContextProviding {
        let window: UIWindow
        init(window: UIWindow) { self.window = window }
        func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor { window }
    }
}
#endif
