import AppState
import DesignSystem
import SwiftUI

// Content the design draws the same on every device, wrapped by each
// platform's shell (a Mac sheet or popover, an iPhone sheet or list).

/// Pairing with an invite (paste for now, QR later): the field, what the
/// invite names (never its token), the refusal in words, and Pair.
public struct PairingForm: View {
    @Binding var text: String
    let pasteLabel: String
    let footer: String
    let pair: (String) -> PairingError?
    @State private var error: PairingError?
    @Environment(\.theme) private var theme

    public init(text: Binding<String>, pasteLabel: String, footer: String, pair: @escaping (String) -> PairingError?) {
        _text = text; self.pasteLabel = pasteLabel; self.footer = footer; self.pair = pair
    }

    public var body: some View {
        let found = (try? Pairing.summaries(text)) ?? []
        Section {
            TextEditor(text: $text)
                .font(.system(.footnote, design: .monospaced))
                .frame(minHeight: 120)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
                .accessibilityIdentifier("pair.field")
            PasteButton(payloadType: String.self) { s in
                if let first = s.first { Task { @MainActor in text = first } }
            }
            .accessibilityIdentifier("pair.paste")
        } footer: {
            VStack(alignment: .leading, spacing: 6) {
                if let error { Text(error.message).foregroundStyle(theme.color(.danger)).accessibilityIdentifier("pair.error") }
                else if !found.isEmpty {
                    ForEach(found) { s in
                        Text("\(s.addresses.first ?? "") · \(s.readOnly ? "read" : "control")").accessibilityIdentifier("pair.found")
                    }
                }
                Text(footer)
            }
        }
        Section {
            Button("Pair") { error = pair(text) }
                .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityIdentifier("pair.submit")
        }
        .onChange(of: text) { _, _ in error = nil }
    }
}

/// Every machine with how it is reached (the Mac's status popover, the
/// iPhone's connection sheet).
public struct MachineRoutesSection: View {
    let machines: [MachineInfo]
    let header: String
    /// A drag moved rows (List's `onMove`); nil: the rows stay put.
    let move: ((IndexSet, Int) -> Void)?
    @Environment(\.theme) private var theme

    public init(machines: [MachineInfo], header: String, move: ((IndexSet, Int) -> Void)? = nil) {
        self.machines = machines; self.header = header; self.move = move
    }

    public var body: some View {
        Section(header) {
            ForEach(MachineRouteLine.lines(machines)) { l in
                HStack(spacing: 10) {
                    Circle().fill(l.reconnecting ? theme.color(.attention) : l.reachable ? theme.color(.success) : theme.color(.neutralMuted))
                        .frame(width: 8, height: 8)
                    Text(l.label)
                    Spacer()
                    Text(l.route).foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("machine.\(l.label)")
            }
            .onMove(perform: move)
        }
    }
}

/// The hubs this device is paired with and whether each is connected.
public struct HubsSection: View {
    let hubs: [HubInfo]
    let header: String
    @Environment(\.theme) private var theme

    public init(hubs: [HubInfo], header: String) { self.hubs = hubs; self.header = header }

    public var body: some View {
        Section(header) {
            ForEach(hubs, id: \.index) { h in
                HStack(spacing: 10) {
                    Circle().fill(h.connected ? theme.color(.success) : theme.color(.attention)).frame(width: 8, height: 8)
                    VStack(alignment: .leading, spacing: 2) {
                        if let name = h.name { Text(name) } else {
                            Text(String(h.gatewayId.prefix(12))).font(.system(.body, design: .monospaced))
                        }
                        // The route: the address this connection uses (LAN, Tailscale, a name), and
                        // whether it goes through the device's own Tailscale node.
                        if h.connected, let a = h.address, !a.hasPrefix("unix:") {
                            Text(DeviceRoute.shown(a, link: h.route)).font(.caption.monospaced()).foregroundStyle(.secondary)
                                .accessibilityIdentifier("hub.\(h.index).route")
                        }
                        if h.revoked {
                            Text(L10n.t("hubs.revoked")).font(.caption).foregroundStyle(theme.color(.danger)).lineLimit(3)
                        } else if !h.connected, let e = h.lastError {
                            Text(e).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                        }
                    }
                    Spacer()
                    Text(L10n.t(h.connected ? "sidebar.route.online" : "sidebar.route.reconnecting")).foregroundStyle(.secondary)
                }
                // A container, so the lines inside keep their own identifiers (the route's).
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("hub.\(h.index)")
            }
        }
    }
}
