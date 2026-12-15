#if os(macOS)
import AppKit
import AppState
import DesignSystem
import SwiftUI

// Settings › Remote Access › Set up a relay (docs/02-gateway/02.08-relay.md, "contract for the Mac app").
// No design exists ("to design"): the Settings window's grouped form, plain English in L10n (`relay.*`).
// The owner's coding agent sets the relay up: the page shows the prompt to paste into it (read-only, Copy,
// Open guide), the state under it (refreshing by itself), the member's text for the operator, a manual URL
// with Check as the fallback, rotation, upgrade and removal as prompts (direct buttons where no server is
// touched), and each machine's "Reachable through relay". It never lists per-step commands.

struct RemoteAccessPage: View {
    let store: RemoteAccessStore
    let devices: DeviceStore?
    /// The name an added machine's row shows (`AppModel.machineName(_: MachineSync)`).
    var machineName: (MachineSync) -> String = { $0.label }
    @Environment(\.theme) private var theme

    var body: some View {
        let s = store.setting
        let configured = s.configured
        Form {
            Section {
                Text(L10n.t("relay.intro.agent")).foregroundStyle(theme.color(.nativeSecondary))
                Picker(L10n.t("relay.kind"), selection: Binding(get: { store.kind }, set: { k in Task { await store.choose(kind: k) } })) {
                    ForEach(RelayKind.allCases, id: \.self) { Text($0.title).tag($0) }
                }
                .pickerStyle(.segmented)
                .disabled(store.busy || configured)
                .debugFrame("relay-kind")
                if store.kind == .selfhost {
                    Picker(L10n.t("relay.role"), selection: Binding(get: { store.role }, set: { r in Task { await store.choose(role: r) } })) {
                        ForEach(RelayRole.allCases, id: \.self) { Text($0.title).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    .disabled(store.busy || configured)
                    .debugFrame("relay-role")
                    Text(L10n.t(store.role == .operator ? "relay.role.operator.detail" : "relay.role.member.detail"))
                        .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                }
                LabeledContent(L10n.t("relay.status"), value: store.statusText)
                    .debugFrame("relay-state")
            }
            if !configured {
                fields
            } else {
                // A relay in use: its actions first (the prompt for one of them shows below).
                ManageSection(store: store)
            }
            if store.kind == .selfhost, store.role == .member, let text = store.sendToOperator {
                Section {
                    Text(L10n.t("relay.member.send"))
                    ReadOnlyBox(text: text, id: "relay-send")
                }
            }
            if let p = store.prompt {
                Section {
                    ReadOnlyBox(text: p.prompt, id: "relay-prompt")
                    Text(L10n.t("relay.prompt.paste")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                    HStack {
                        if let g = store.guideLink {
                            Button(L10n.t("relay.openGuide")) { NSWorkspace.shared.open(g) }
                                .debugFrame("relay-open-guide")
                        }
                        Spacer()
                    }
                }
            }
            if store.kind == .selfhost, store.role == .operator, s.selfhost?.binaryError != nil {
                Section {
                    ProblemView(problem: SetupProblem(code: "binary_error", message: L10n.t("relay.selfhost.noBinary"),
                                                      remedy: L10n.t("relay.selfhost.noBinaryRemedy")), tone: .attention)
                }
            }
            if !configured {
                ManualSection(store: store)
            }
            if let removal = store.lastRemoval, !configured {
                Section { Text(removal.reminder).debugFrame("relay-reminder") }
            }
            if configured, let devices, !devices.machines.isEmpty {
                Section {
                    ForEach(devices.machines.sorted { machineName($0) < machineName($1) }) { m in
                        Toggle(isOn: Binding(get: { m.relayEnabled }, set: { on in
                            Task {
                                await store.setRelayAccess(machineId: m.id, on: on)
                                await devices.refresh()
                            }
                        })) {
                            Text(machineName(m)).font(.yahui(.macBody))
                            Text(m.relayEnabled ? "\(L10n.t("relay.machineSwitchDetail")) \(m.relayLink.title)."
                                 : L10n.t("relay.machineSwitchDetail"))
                        }
                        .debugFrame("machine-relay:\(m.label)")
                    }
                } header: {
                    Text(L10n.t("relay.machineSwitch"))
                }
            }
            if let p = store.problem { Section { ProblemView(problem: p) } }
        }
        .formStyle(.grouped)
        .task {
            // The status refreshes by itself: `relay show` every 5 s, `relay check` every 30 s while waiting.
            while !Task.isCancelled {
                await store.refresh(autoCheck: true)
                await devices?.refresh()
                try? await Task.sleep(nanoseconds: 5_000_000_000)
            }
        }
        .confirmationDialog(L10n.t("relay.removeTitle"), isPresented: Binding(get: { store.confirmingRemoval },
                                                                             set: { store.confirmingRemoval = $0 })) {
            Button(L10n.t("relay.removeConfirm"), role: .destructive) { Task { await store.confirmRemoval() } }
        } message: {
            Text(L10n.t(store.kind == .cloudflare ? "relay.removeMessage.cloudflare"
                        : store.setting.role == .member ? "relay.removeMessage.member" : "relay.selfhost.removeMessage"))
        }
        .debugFrame("settings-remoteAccess")
    }

    /// The optional fields that go into the prompt (re-made a moment after typing stops).
    @ViewBuilder private var fields: some View {
        if store.kind == .selfhost {
            Section {
                if store.role == .operator {
                    TextField(L10n.t("relay.field.domain"), text: Binding(get: { store.urlText }, set: { store.urlText = $0; store.fieldsChanged() }),
                              prompt: Text(L10n.t("relay.field.domainPlaceholder")))
                        .debugFrame("relay-selfhost-url")
                    TextField(L10n.t("relay.selfhost.ssh"), text: Binding(get: { store.sshText }, set: { store.sshText = $0; store.fieldsChanged() }),
                              prompt: Text(L10n.t("relay.selfhost.sshPlaceholder")))
                        .debugFrame("relay-selfhost-ssh")
                    DisclosureGroup(L10n.t("relay.selfhost.arch")) {
                        Picker(L10n.t("relay.selfhost.arch"), selection: Binding(get: { store.arch }, set: { store.arch = $0; store.fieldsChanged() })) {
                            Text(L10n.t("relay.selfhost.arch.x86")).tag("x86_64")
                            Text(L10n.t("relay.selfhost.arch.arm")).tag("aarch64")
                        }
                        .labelsHidden()
                        .debugFrame("relay-selfhost-arch")
                    }
                } else {
                    TextField(L10n.t("relay.selfhost.url"), text: Binding(get: { store.urlText }, set: { store.urlText = $0; store.fieldsChanged() }),
                              prompt: Text(L10n.t("relay.selfhost.urlPlaceholder")))
                        .debugFrame("relay-member-url")
                    if store.sendToOperator == nil {
                        Text(L10n.t("relay.member.needsURL")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                    }
                }
            }
        }
    }
}

/// Once a relay is configured: Check, and rotation, upgrade and removal as prompts for the agent
/// (Cloudflare, operator) or direct buttons where no server is touched (a member; removal from this Mac).
private struct ManageSection: View {
    let store: RemoteAccessStore

    var body: some View {
        let s = store.setting
        let member = store.kind == .selfhost && s.role == .member
        Section {
            if store.upgradeDue {
                Text(L10n.t("relay.upgradeDue"))
                    .debugFrame("relay-upgrade-due")
            }
            HStack {
                Button(L10n.t("relay.check")) { Task { await store.check() } }
                    .disabled(store.busy)
                    .debugFrame("relay-check")
                Spacer()
                if member {
                    if s.rotating {
                        Button(L10n.t("relay.finishRotation")) { Task { await store.finishRotation() } }
                            .disabled(store.busy)
                            .debugFrame("relay-finish")
                    } else {
                        Button(L10n.t("relay.member.rotate")) { Task { await store.beginRotation() } }
                            .disabled(store.busy)
                            .debugFrame("relay-rotate")
                    }
                } else {
                    CopyPromptButton(store: store, task: "rotate", title: L10n.t("relay.prompt.rotate"))
                    if store.kind == .selfhost {
                        CopyPromptButton(store: store, task: "upgrade", title: L10n.t("relay.prompt.upgrade"))
                    }
                    CopyPromptButton(store: store, task: "remove", title: L10n.t("relay.prompt.remove"))
                }
                Button(L10n.t(member ? "relay.member.remove" : "relay.removeHere")) { store.askRemoval() }
                    .disabled(store.busy)
                    .debugFrame("relay-remove")
            }
        }
    }
}

/// Copy prompt to rotate | upgrade | remove: the prompt goes into the page's box and onto the pasteboard.
private struct CopyPromptButton: View {
    let store: RemoteAccessStore
    let task: String
    let title: String
    @State private var copied = false

    var body: some View {
        Button(copied ? L10n.t("relay.copied") : title) {
            Task {
                if let p = await store.taskPrompt(task) {
                    NSPasteboard.yahui.clearContents()
                    NSPasteboard.yahui.setString(p, forType: .string)
                    copied = true
                    try? await Task.sleep(nanoseconds: UInt64(DesignTokens.Motion.copyFeedback * 1_000_000_000))
                    copied = false
                }
            }
        }
        .disabled(store.busy)
        .debugFrame("relay-prompt-\(task)")
    }
}

/// The fallback for a relay set up by hand: its URL, Check, and Use This Relay once it takes the credential.
private struct ManualSection: View {
    let store: RemoteAccessStore
    @Environment(\.theme) private var theme

    var body: some View {
        Section {
            DisclosureGroup(L10n.t("relay.manual")) {
                Text(L10n.t("relay.manual.detail")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                HStack {
                    TextField(L10n.t("relay.selfhost.url"), text: Binding(get: { store.manualURL }, set: { store.manualURL = $0 }),
                              prompt: Text(L10n.t(store.kind == .cloudflare ? "relay.urlPlaceholder" : "relay.selfhost.urlPlaceholder")))
                        .textFieldStyle(.roundedBorder)
                        .onSubmit { Task { await store.checkManual() } }
                        .debugFrame("relay-manual-url")
                    Button(L10n.t("relay.check")) { Task { await store.checkManual() } }
                        .disabled(store.busy || store.manualURL.isEmpty)
                        .debugFrame("relay-manual-check")
                    if store.manualCheck?.credentialAccepted == true {
                        Button(L10n.t("relay.use")) { Task { await store.useManual() } }
                            .disabled(store.busy)
                            .debugFrame("relay-use")
                    }
                }
            }
            .debugFrame("relay-manual")
        }
    }
}

/// A read-only text (the prompt, the member's text for the operator): monospaced, selectable, with a Copy icon.
private struct ReadOnlyBox: View {
    let text: String
    let id: String
    @State private var copied = false
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(alignment: .top) {
            ScrollView {
                Text(text).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxHeight: 220)
            Button {
                NSPasteboard.yahui.clearContents()
                NSPasteboard.yahui.setString(text, forType: .string)
                copied = true
                DispatchQueue.main.asyncAfter(deadline: .now() + DesignTokens.Motion.copyFeedback) { copied = false }
            } label: {
                Image(systemName: copied ? "checkmark" : "doc.on.doc")
            }
            .buttonStyle(.borderless)
            .help(copied ? L10n.t("relay.copied") : L10n.t("relay.copy"))
            .accessibilityLabel(copied ? L10n.t("relay.copied") : L10n.t("relay.copy"))
            .debugFrame(id + ":copy")
        }
        .padding(8)
        .background(RoundedRectangle(cornerRadius: 6).fill(theme.color(.nativeHoverFill)))
        .debugFrame(id)
    }
}
#endif
