#if os(iOS)
import AppState
import AVFoundation
import PhoneState
import PhotosUI
import SharedUI
import SwiftUI
import UniformTypeIdentifiers

/// Pair with a Mac (first launch, or Settings › Machines › Add Machine…).
/// Three ways to enter the code, one flow behind them (PhoneState's
/// `PhonePairingFlow`): scan it with the camera, read it from an image
/// (Photos, Files, or an image dropped here: a screenshot, or the
/// Simulator's photo library in the automated check), or paste the text
/// the Mac's sheet copies. A pasted hub credential (test harnesses) is kept
/// as it is. Pair (for the pasted text) is a bar under the form, above the keyboard, so it is
/// in view whatever the form shows: the pasted text, the keyboard, a short sheet. (As the
/// navigation bar's confirming action, its first tap was lost now and then while a field was
/// being edited.) With the device's own Tailscale node in the build, Settings › Tailscale is pushed
/// over this screen (the entry's Tailscale row, the failure's Set Up Tailscale), which stays beneath it
/// with its code: back from the page, Try Again dials the same code.
struct PairingView: View {
    let env: PhoneEnvironment
    @State private var flow: PhonePairingFlow?
    @State private var text = ""
    @State private var scanning = false
    @State private var photo: PhotosPickerItem?
    @State private var importing = false
    @State private var pasteError: PairingError?
    /// The pages pushed over the screen.
    @State private var pages: [PairingPage] = []
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack(path: $pages) {
            Group {
                if let flow { content(flow) } else { ProgressView() }
            }
            .navigationTitle(PL10n.t("pairing.title"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button(L10n.t("common.cancel")) { dismiss() } } }
            .navigationDestination(for: PairingPage.self) { _ in TailnetSettingsView(tailnet: env.tailnet) }
        }
        .onAppear { if flow == nil { flow = env.pairingFlow() } }
        // Closed: a pairing still waiting for the node goes no further.
        .onDisappear { flow?.cancel() }
        .fullScreenCover(isPresented: $scanning) {
            QRScannerScreen { codes in
                scanning = false
                Task { await flow?.submit(codes) }
            } cancel: { scanning = false }
        }
        .onChange(of: photo) { _, item in
            guard let item else { return }
            photo = nil
            Task {
                let data = try? await item.loadTransferable(type: Data.self)
                await flow?.submit(data.map(QRCode.decode(data:)) ?? [])
            }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.image]) { result in
            guard case .success(let url) = result else { return }
            let ok = url.startAccessingSecurityScopedResource()
            let data = try? Data(contentsOf: url)
            if ok { url.stopAccessingSecurityScopedResource() }
            Task { await flow?.submit(data.map(QRCode.decode(data:)) ?? []) }
        }
        .dropDestination(for: Data.self) { items, _ in
            let codes = items.flatMap(QRCode.decode(data:))
            Task { await flow?.submit(codes) }
            return true
        }
    }

    @ViewBuilder private func content(_ flow: PhonePairingFlow) -> some View {
        switch flow.phase {
        case .entry: entry(flow)
        case .pairing(let p):
            VStack(spacing: 16) {
                ProgressView()
                Text(PL10n.t("pairing.working", p.hubName.isEmpty ? PL10n.t("pairing.theMac") : p.hubName))
                    .accessibilityIdentifier("pairing.working")
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .waiting(_, let secs):
            VStack(spacing: 12) {
                ProgressView()
                Text(PL10n.t("pairing.waiting")).font(.headline).accessibilityIdentifier("pairing.waiting")
                Text(PL10n.t("pairing.waitingDetail")).foregroundStyle(.secondary).multilineTextAlignment(.center)
                if secs > 0 {
                    Text(Date().addingTimeInterval(TimeInterval(secs)), style: .timer).monospacedDigit().foregroundStyle(.secondary)
                }
            }
            .padding()
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .paired(let name):
            VStack(spacing: 12) {
                Image(systemName: "checkmark.circle.fill").font(.system(size: 44)).foregroundStyle(.green)
                Text(PL10n.t("pairing.done", name)).font(.headline).accessibilityIdentifier("pairing.done")
                Text(PL10n.t("pairing.doneDetail")).foregroundStyle(.secondary)
                Button(PL10n.t("connection.done")) { dismiss() }.buttonStyle(.borderedProminent).accessibilityIdentifier("pairing.close")
            }
            .padding()
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .onAppear { env.rememberDeviceName(flow.deviceName) }
        case .failed(let f):
            VStack(alignment: .leading, spacing: 12) {
                Label(f.title, systemImage: "exclamationmark.triangle.fill").font(.headline).foregroundStyle(.orange)
                    .accessibilityIdentifier("pairing.error")
                Text(flow.remedy(f)).foregroundStyle(.secondary)
                if case .unreachable(let detail) = f, !detail.isEmpty {
                    Text(detail).font(.caption.monospaced()).foregroundStyle(.tertiary).lineLimit(3)
                }
                // Side by side when they fit, else one under another.
                ViewThatFits(in: .horizontal) {
                    HStack { failureActions(flow, f) }
                    VStack(alignment: .leading, spacing: 12) { failureActions(flow, f) }
                }
            }
            .padding()
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
    }

    @ViewBuilder private func failureActions(_ flow: PhonePairingFlow, _ f: PhonePairingFailure) -> some View {
        if flow.canRetry {
            Button(PL10n.t("pairing.again")) { Task { await flow.retry() } }.buttonStyle(.borderedProminent)
        }
        // With the Tailscale remedy: its page, over this screen.
        if flow.offersTailnet(f) {
            Button(PL10n.t("pairing.openTailnet")) { pages.append(.tailnet) }
                .buttonStyle(.bordered)
                .accessibilityIdentifier("pairing.openTailnet")
        }
        Button(PL10n.t("pairing.another")) { flow.reset() }.accessibilityIdentifier("pairing.reset")
    }

    private func entry(_ flow: PhonePairingFlow) -> some View {
        Form {
            Section {
                Text(PL10n.t("pairing.intro")).foregroundStyle(.secondary)
                Button { scanning = true } label: { Label(PL10n.t("pairing.scan"), systemImage: "qrcode.viewfinder") }
                    .accessibilityIdentifier("pairing.scan")
                PhotosPicker(selection: $photo, matching: .images) {
                    Label { VStack(alignment: .leading) { Text(PL10n.t("pairing.image")); Text(PL10n.t("pairing.imageDetail")).font(.caption).foregroundStyle(.secondary) } }
                    icon: { Image(systemName: "photo") }
                }
                .accessibilityIdentifier("pairing.image")
                Button { importing = true } label: { Label("Files", systemImage: "folder") }
                    .accessibilityIdentifier("pairing.files")
            } footer: {
                if let n = flow.notice { Text(n).foregroundStyle(.orange).accessibilityIdentifier("pairing.notice") }
            }
            // A device that reaches its Macs only through the tailnet signs in here first.
            if env.tailnet.offered {
                Section {
                    NavigationLink(value: PairingPage.tailnet) {
                        LabeledContent {
                            Text(env.tailnet.stateWords)
                        } label: {
                            Label(SettingsPage.tailnet.title, systemImage: SettingsPage.tailnet.symbol)
                        }
                    }
                    .accessibilityIdentifier("pairing.tailnet")
                }
            }
            Section {
                // How the Mac will list this device (iOS only tells apps "iPhone").
                TextField(PL10n.t("pairing.name"), text: Binding(get: { flow.deviceName }, set: { flow.deviceName = $0 }))
                    .textInputAutocapitalization(.words)
                    .accessibilityIdentifier("pairing.name")
            } header: { Text(PL10n.t("pairing.nameHeader")) }
            Section {
                TextEditor(text: $text)
                    .font(.system(.footnote, design: .monospaced))
                    .frame(minHeight: 90)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .accessibilityIdentifier("pair.field")
                PasteButton(payloadType: String.self) { s in
                    if let first = s.first { Task { @MainActor in text = first } }
                }
                .accessibilityIdentifier("pair.paste")
            } header: { Text(PL10n.t("pairing.paste")) } footer: {
                if let e = pasteError { Text(e.message).foregroundStyle(.red).accessibilityIdentifier("pair.error") }
                else if let p = PairingPreview.parse(text) {
                    Text("\(p.hubName) · \(p.places.joined(separator: ", "))")
                        .accessibilityIdentifier("pair.found")
                } else if let found = try? Pairing.summaries(text), !found.isEmpty {
                    // A hub credential (test harnesses): what it names, never its key.
                    ForEach(found) { s in
                        Text("\(s.addresses.first ?? "") · \(s.readOnly ? "read" : "control")").accessibilityIdentifier("pair.found")
                    }
                } else { Text(PL10n.t("pairing.pasteDetail")) }
            }
            .onChange(of: text) { _, _ in pasteError = nil }
        }
        .safeAreaBar(edge: .bottom) {
            Button { submitText(flow) } label: { Text(PL10n.t("pair.pair")).frame(maxWidth: .infinity) }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityIdentifier("pair.submit")
                .padding(.horizontal)
                .padding(.vertical, 8)
        }
    }

    /// Pairing text → the flow; a hub credential (JSON) → kept as it is.
    private func submitText(_ flow: PhonePairingFlow) {
        if PairingPreview.looksLike(text) {
            Task { await flow.submit(text) }
            return
        }
        do {
            try env.pair(text)
            dismiss()
        } catch {
            pasteError = error
        }
    }
}

/// What the pairing screen pushes.
private enum PairingPage: Hashable {
    /// Settings › Tailscale.
    case tailnet
}

/// The camera, reading QR codes (AVFoundation's metadata output: no
/// frame leaves the device or is kept).
struct QRScannerScreen: View {
    let found: ([String]) -> Void
    let cancel: () -> Void
    @State private var denied = false

    var body: some View {
        ZStack(alignment: .top) {
            if denied {
                Text(PL10n.t("pairing.cameraDenied")).padding().multilineTextAlignment(.center)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                QRScannerRepresentable(found: found).ignoresSafeArea()
            }
            HStack {
                Spacer()
                Button(L10n.t("common.cancel"), action: cancel).buttonStyle(.borderedProminent).padding()
            }
        }
        .task {
            switch AVCaptureDevice.authorizationStatus(for: .video) {
            case .authorized: break
            case .notDetermined: denied = !(await AVCaptureDevice.requestAccess(for: .video))
            default: denied = true
            }
        }
    }
}

private struct QRScannerRepresentable: UIViewControllerRepresentable {
    let found: ([String]) -> Void

    func makeUIViewController(context: Context) -> ScannerController {
        let c = ScannerController()
        c.found = found
        return c
    }

    func updateUIViewController(_ c: ScannerController, context: Context) {}

    final class ScannerController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
        var found: (([String]) -> Void)?
        private let session = AVCaptureSession()
        private var reported = false

        override func viewDidLoad() {
            super.viewDidLoad()
            view.backgroundColor = .black
            guard let device = AVCaptureDevice.default(for: .video), let input = try? AVCaptureDeviceInput(device: device),
                  session.canAddInput(input) else { return }
            session.addInput(input)
            let output = AVCaptureMetadataOutput()
            guard session.canAddOutput(output) else { return }
            session.addOutput(output)
            output.setMetadataObjectsDelegate(self, queue: .main)
            output.metadataObjectTypes = [.qr]
            let preview = AVCaptureVideoPreviewLayer(session: session)
            preview.videoGravity = .resizeAspectFill
            preview.frame = view.layer.bounds
            view.layer.addSublayer(preview)
            let session = session
            DispatchQueue.global(qos: .userInitiated).async { session.startRunning() }
        }

        override func viewDidLayoutSubviews() {
            super.viewDidLayoutSubviews()
            view.layer.sublayers?.first(where: { $0 is AVCaptureVideoPreviewLayer })?.frame = view.layer.bounds
        }

        override func viewWillDisappear(_ animated: Bool) {
            super.viewWillDisappear(animated)
            let session = session
            DispatchQueue.global(qos: .userInitiated).async { session.stopRunning() }
        }

        nonisolated func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject],
                                        from connection: AVCaptureConnection) {
            let codes = objects.compactMap { ($0 as? AVMetadataMachineReadableCodeObject)?.stringValue }
            // Only a pairing code ends the scan; anything else keeps looking.
            guard codes.contains(where: PairingPreview.looksLike) else { return }
            MainActor.assumeIsolated {
                guard !reported else { return }
                reported = true
                found?(codes)
            }
        }
    }
}
#endif
