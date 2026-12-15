#if os(macOS)
import AppKit
import AppState
import Combine
import DesignSystem
import PaneLayout
import SharedUI
import SwiftUI

// Settings › Hub and Settings › Devices, and the Add Device sheet
// (docs/02-gateway/02.07). No design exists for these ("to design"):
// built from the Settings window's grouped forms and the sheets' parts,
// plain English in L10n (`hub.*`, `devices.*`, `addDevice.*`). The pages
// re-read the hub every 2 s while shown (the gateway's `hub-ctl status`
// and `devices list`), so connections and revocations appear at once; not
// while Add Device is open (DeviceStore.poll).

/// Settings › Hub: state, version, connected devices, listening
/// addresses, Stop / Start, Start at login. No menu-bar icon, ever.
struct HubPage: View {
    let store: DeviceStore
    @Environment(\.theme) private var theme

    var body: some View {
        let hub = store.hub
        Form {
            Section {
                LabeledContent(L10n.t("settings.hub"), value: hub.summary)
                    .debugFrame("hub-state")
                if hub.running {
                    LabeledContent(L10n.t("hub.version"), value: hub.version)
                    LabeledContent(L10n.t("hub.addresses")) {
                        if hub.addresses.isEmpty {
                            Text(L10n.t("hub.addressesNone")).foregroundStyle(theme.color(.nativeSecondary))
                        } else {
                            VStack(alignment: .trailing, spacing: 2) {
                                ForEach(hub.addresses, id: \.self) { Text($0).font(.system(.body, design: .monospaced)) }
                            }
                            .textSelection(.enabled)
                        }
                    }
                    .debugFrame("hub-addresses")
                }
                HStack {
                    Spacer()
                    if hub.running {
                        Button(L10n.t("hub.stop")) { Task { await store.stopHub() } }
                            .disabled(store.busy)
                            .help(L10n.t("hub.stopDetail"))
                            .debugFrame("hub-stop")
                    } else {
                        Button(L10n.t("hub.start")) { Task { await store.startHub() } }
                            .disabled(store.busy)
                            .debugFrame("hub-start")
                    }
                }
            } footer: {
                Text(L10n.t("hub.footer")).foregroundStyle(theme.color(.nativeSecondary))
            }
            Section {
                Toggle(isOn: Binding(get: { store.loginItem.enabled }, set: { on in Task { await store.setLoginItem(on) } })) {
                    Text(L10n.t("hub.startAtLogin"))
                    Text(L10n.t("hub.startAtLoginDetail"))
                }
                .debugFrame("hub-login")
            }
            if let p = store.problem { Section { ProblemView(problem: p) } }
        }
        .formStyle(.grouped)
        .task { await store.poll() }
        .debugFrame("settings-hub")
    }
}

/// Settings › Devices: Allow devices to connect, the paired devices (name,
/// permission, last seen, current route), Revoke…, Add Device…
struct DevicesPage: View {
    let store: DeviceStore
    /// Machine names by id (the routes devices report).
    var machineNames: [String: String] = [:]
    /// The name an added machine's row shows (`AppModel.machineName(_: MachineSync)`).
    var machineName: (MachineSync) -> String = { $0.label }
    @Environment(\.theme) private var theme

    var body: some View {
        Form {
            Section {
                Toggle(isOn: Binding(get: { store.hub.listening }, set: { on in Task { await store.setListening(on) } })) {
                    Text(L10n.t("devices.allow"))
                    Text(L10n.t("devices.allowDetail"))
                }
                .disabled(!store.hub.running || store.busy)
                .debugFrame("devices-allow")
                if let e = store.hub.listenError {
                    ProblemView(problem: SetupProblem(code: "listen_failed", message: e), tone: .attention)
                }
            }
            Section {
                if store.activeDevices.isEmpty {
                    Text(L10n.t("devices.none")).foregroundStyle(theme.color(.nativeSecondary))
                }
                ForEach(store.activeDevices) { d in
                    DeviceRow(device: d, routes: d.routeLines(names: machineNames),
                              rename: { store.renaming = d }) { store.askRevoke(d) }
                }
                HStack {
                    Spacer()
                    Button(L10n.t("devices.add")) { store.beginAddDevice() }
                        .debugFrame("devices-add")
                }
            }
            if !store.machines.isEmpty {
                // Step 2: each machine's own listener and its copy of the registry.
                Section {
                    ForEach(store.machines.sorted { machineName($0) < machineName($1) }) { m in
                        MachineDirectRow(machine: m, name: machineName(m), revision: store.revision) { on in
                            Task { await store.setDirectAccess(machineId: m.id, on: on) }
                        }
                    }
                } header: {
                    Text(L10n.t("devices.sync.title"))
                } footer: {
                    Text(L10n.t("devices.sync.footer")).foregroundStyle(theme.color(.nativeSecondary))
                }
            }
            if let p = store.problem { Section { ProblemView(problem: p) } }
        }
        .formStyle(.grouped)
        .task { await store.poll() }
        .sheet(isPresented: Binding(get: { store.renaming != nil }, set: { if !$0 { store.renaming = nil } })) {
            if let d = store.renaming { RenameDeviceSheet(store: store, device: d) }
        }
        .sheet(isPresented: Binding(get: { store.addFlow != nil }, set: { if !$0 { store.endAddDevice() } })) {
            if let flow = store.addFlow { AddDeviceSheet(store: store, flow: flow) }
        }
        .sheet(isPresented: Binding(get: { store.revoking != nil }, set: { if !$0 { store.revoking = nil } })) {
            if let d = store.revoking { RevokeSheet(store: store, device: d) }
        }
        .debugFrame("settings-devices")
    }
}

private struct DeviceRow: View {
    let device: PairedDevice
    let routes: [String]
    let rename: () -> Void
    let revoke: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: device.kind == "iPad" ? "ipad" : device.kind == "cli" ? "terminal" : "iphone")
                .foregroundStyle(theme.color(device.connected ? .success : .nativeSecondary))
                .frame(width: 20)
            VStack(alignment: .leading, spacing: 2) {
                Text(device.name).font(.yahui(.macBody))
                Text("\(device.permission.title) · \(device.status())")
                    .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                // How it reaches each machine (direct or via this Mac).
                ForEach(routes, id: \.self) { r in
                    Text(r).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeTertiary))
                }
            }
            Spacer()
            Button(L10n.t("devices.rename"), action: rename).debugFrame("device-rename:\(device.name)")
            Button(L10n.t("devices.revoke"), action: revoke).debugFrame("device-revoke:\(device.name)")
        }
        .accessibilityElement(children: .combine)
        .debugFrame("device:\(device.name)")
    }
}

/// One machine: Allow devices to connect directly, where it listens, and
/// whether it has the newest registry (a revocation reaches it with that).
private struct MachineDirectRow: View {
    let machine: MachineSync
    let name: String
    let revision: Int
    let set: (Bool) -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Toggle(isOn: Binding(get: { machine.directEnabled }, set: set)) {
                Text(name).font(.yahui(.macBody))
                Text(L10n.t("devices.directDetail"))
            }
            .debugFrame("machine-direct:\(machine.label)")
            // Two Macs managing one machine (docs/02-gateway/02.07 "Two Macs"): the switch is this Mac's wish.
            Text(L10n.t("devices.directOtherMac"))
                .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                .fixedSize(horizontal: false, vertical: true)
                .debugFrame("machine-direct-note:\(machine.label)")
            HStack(spacing: 6) {
                Image(systemName: machine.synced(to: revision) ? "checkmark.circle.fill" : "clock")
                    .foregroundStyle(theme.color(machine.synced(to: revision) ? .success : .attention))
                Text(machine.status(registry: revision))
                if machine.listening, !machine.addresses.isEmpty {
                    Text("· " + machine.addresses.map(DeviceRoute.host).joined(separator: ", "))
                        .textSelection(.enabled)
                }
            }
            .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
            .debugFrame("machine-sync:\(machine.label)")
        }
    }
}

private struct RenameDeviceSheet: View {
    let store: DeviceStore
    let device: PairedDevice
    @State private var name = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(L10n.t("devices.renameTitle")).font(.yahui(.macHeadline))
            TextField("", text: $name).textFieldStyle(.roundedBorder).debugFrame("rename-field")
            HStack {
                Spacer()
                Button(L10n.t("common.cancel")) { store.renaming = nil }.keyboardShortcut(.cancelAction)
                Button(L10n.t("devices.rename").replacingOccurrences(of: "…", with: "")) {
                    Task { await store.rename(device, to: name) }
                }
                .keyboardShortcut(.defaultAction)
                .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
                .debugFrame("rename-confirm")
            }
        }
        .padding(20)
        .frame(width: 320)
        .onAppear { name = device.name }
    }
}

private struct RevokeSheet: View {
    let store: DeviceStore
    let device: PairedDevice

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            AppIconImage().frame(width: 48, height: 48).accessibilityHidden(true)
            Text(L10n.t("devices.revokeTitle", device.name)).font(.yahui(.macHeadline))
            Text(L10n.t("devices.revokeMessage", device.name)).font(.yahui(.macBody)).fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button(L10n.t("common.cancel")) { store.revoking = nil }.keyboardShortcut(.cancelAction)
                Button(L10n.t("devices.revokeConfirm"), role: .destructive) { Task { await store.confirmRevoke() } }
                    .keyboardShortcut(.defaultAction)
                    .debugFrame("revoke-confirm")
            }
        }
        .padding(20)
        .frame(width: 320)
        .debugFrame("revoke-sheet")
    }
}

/// Add Device: Control or Read only → (allow connections) → the QR code,
/// the same payload as text, the time left → paired, expired or failed.
/// Closing the sheet withdraws the code.
struct AddDeviceSheet: View {
    let store: DeviceStore
    let flow: AddDeviceFlow
    @State private var copied = false
    @State private var now = Date()
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        VStack(alignment: .leading, spacing: Layout.macSheetSpacing) {
            Text(L10n.t("addDevice.title")).font(.yahui(.macSheetTitle)).foregroundStyle(theme.color(.nativeText))
            content
        }
        .padding(Layout.macSheetPadding)
        .frame(width: Layout.macSheetWidth * 1.3)
        .onReceive(Timer.publish(every: 1, on: .main, in: .common).autoconnect()) { t in
            now = t
            flow.tick(now: t)
        }
        .debugFrame("add-device-sheet")
    }

    @ViewBuilder private var content: some View {
        switch flow.phase {
        case .choose:
            Text(L10n.t("addDevice.permission")).font(.yahui(.macBody))
            Picker("", selection: Binding(get: { flow.permission }, set: { flow.permission = $0 })) {
                ForEach(DevicePermission.allCases, id: \.self) { p in
                    VStack(alignment: .leading) {
                        Text(p.title)
                        Text(p.detail).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                    }
                    .tag(p)
                }
            }
            .pickerStyle(.radioGroup)
            .labelsHidden()
            .debugFrame("add-device-permission")
            buttons(primary: L10n.t("addDevice.showCode")) { Task { await flow.showCode() } }
        case .allowConnections:
            Text(L10n.t("addDevice.allowTitle")).font(.yahui(.macHeadline))
            Text(L10n.t("addDevice.allowMessage")).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeSecondary))
                .fixedSize(horizontal: false, vertical: true)
            buttons(primary: L10n.t("addDevice.allow")) { Task { await flow.allowAndShowCode() } }
        case .starting:
            StatusLine(mark: .progress, text: L10n.t("addDevice.showCode"))
            buttons(primary: nil) {}
        case .showing(let code):
            // The code beside its text: stacked, the sheet was taller than the Settings
            // window and its bottom row (Cancel) was cut off.
            HStack(alignment: .top, spacing: 20) {
                QRCodeView(text: code.payload)
                    .frame(width: 220, height: 220)
                    .padding(10)
                    .background(Color.white, in: RoundedRectangle(cornerRadius: 8))
                VStack(alignment: .leading, spacing: 10) {
                    Text(L10n.t("addDevice.scan")).font(.yahui(.macBody))
                        .fixedSize(horizontal: false, vertical: true)
                    // From the clock now, not the last tick: it started at 5:01.
                    if let left = flow.remaining(now: max(now, Date())) {
                        Text(L10n.t("addDevice.expires", String(format: "%d:%02d", left / 60, left % 60)))
                            .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                            .debugFrame("add-device-expires")
                    }
                    Text(L10n.t("addDevice.textHelp")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                        .fixedSize(horizontal: false, vertical: true)
                    Button(copied ? L10n.t("addDevice.copied") : L10n.t("addDevice.copyText")) {
                        NSPasteboard.yahui.clearContents()
                        NSPasteboard.yahui.setString(code.payload, forType: .string)
                        copied = true
                    }
                    .debugFrame("add-device-copy")
                    Text(L10n.t("addDevice.addresses", code.addresses.map(DeviceRoute.host).joined(separator: ", ")))
                        .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeTertiary))
                        .fixedSize(horizontal: false, vertical: true)
                    Text(L10n.t("addDevice.oneTime")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeTertiary))
                        .fixedSize(horizontal: false, vertical: true)
                    if let line = flow.relayLine(code) {
                        Text(line).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                            .fixedSize(horizontal: false, vertical: true)
                            .debugFrame("add-device-relay")
                    }
                }
            }
            buttons(primary: nil) {}
        case .approval(let a):
            // The device's name as it sent it: plain text (Text(verbatim:) inside the sentence).
            Text(verbatim: a.question).font(.yahui(.macHeadline))
                .fixedSize(horizontal: false, vertical: true)
                .debugFrame("add-device-approval")
            Text(L10n.t("addDevice.approvalHint")).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeSecondary))
            if let left = flow.remaining(now: max(now, Date())) {
                Text(L10n.t("addDevice.approvalLeft", left)).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                    .monospacedDigit()
            }
            HStack {
                Spacer()
                Button(L10n.t("addDevice.approvalDecline")) { flow.decline() }
                    .keyboardShortcut(.cancelAction)
                    .debugFrame("add-device-decline")
                PrimaryButton(title: L10n.t("addDevice.approvalAllow"), submitting: false) { flow.allow() }
                    .debugFrame("add-device-allow")
            }
        case .declined(let reason):
            StatusLine(mark: .note, text: L10n.t(reason == "timeout" ? "addDevice.timeout" : "addDevice.declined"))
            buttons(primary: L10n.t("addDevice.newCode")) { flow.again() }
        case .paired(let d):
            StatusLine(mark: .ok, text: L10n.t("addDevice.paired", d.name))
            done
        case .expired:
            StatusLine(mark: .note, text: L10n.t("addDevice.expired"))
            buttons(primary: L10n.t("addDevice.newCode")) { flow.again() }
        case .failed(let p):
            ProblemView(problem: p)
            buttons(primary: L10n.t("addDevice.newCode")) { flow.again() }
        }
    }

    private var done: some View {
        HStack {
            Spacer()
            PrimaryButton(title: L10n.t("addDevice.done"), submitting: false) { store.endAddDevice() }
                .debugFrame("add-device-done")
        }
    }

    private func buttons(primary: String?, action: @escaping () -> Void) -> some View {
        HStack {
            Spacer()
            Button(L10n.t("common.cancel")) { store.endAddDevice() }
                .keyboardShortcut(.cancelAction)
                .debugFrame("add-device-cancel")
            if let primary {
                PrimaryButton(title: primary, submitting: store.busy, action: action)
                    .debugFrame("add-device-primary")
            }
        }
    }
}
#endif
