#if os(iOS)
import AppState
import PhoneState
import SafariServices
import SwiftUI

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
        // Sign-in in the app (it stays in the foreground, so the node keeps running); closed when the state
        // leaves `needs_login`.
        .sheet(isPresented: Binding(get: { tailnet.signInPage != nil }, set: { if !$0 { tailnet.closePage() } })) {
            if let page = tailnet.signInPage {
                SignInBrowser(url: page) { tailnet.closePage() }.ignoresSafeArea()
            }
        }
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

/// A page in the in-app browser; `done` when its own Done closes it.
struct SignInBrowser: UIViewControllerRepresentable {
    let url: URL
    let done: () -> Void

    func makeUIViewController(context: Context) -> SFSafariViewController {
        let c = SFSafariViewController(url: url)
        c.delegate = context.coordinator
        return c
    }

    func updateUIViewController(_ c: SFSafariViewController, context: Context) { context.coordinator.done = done }

    func makeCoordinator() -> Coordinator { Coordinator(done: done) }

    @MainActor final class Coordinator: NSObject, SFSafariViewControllerDelegate {
        var done: () -> Void
        init(done: @escaping () -> Void) { self.done = done }

        nonisolated func safariViewControllerDidFinish(_ controller: SFSafariViewController) {
            MainActor.assumeIsolated { done() }
        }
    }
}
#endif
