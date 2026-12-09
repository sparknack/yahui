#if os(iOS)
import AppState
import SwiftUI
import UIKit
import WebKit

/// A forwarded page on the iPhone and iPad (docs/01-overview/01.06): an
/// in-app web view (non-persistent store) on `localhost:<port>`, where the
/// forward's listener lives (in this app's process, so Safari cannot reach
/// it). Title (the page's, else the host), back, forward, reload, Done. The
/// forward is stopped when the sheet closes, unless another sheet uses it.
public struct ForwardWebSheet: View {
    let model: AppModel
    let sheet: ForwardStore.WebSheet
    @State private var page = ForwardWebPage()

    public init(model: AppModel, sheet: ForwardStore.WebSheet) { self.model = model; self.sheet = sheet }

    public var body: some View {
        NavigationStack {
            ForwardWebViewRepresentable(page: page, url: sheet.url)
                .ignoresSafeArea(.container, edges: .bottom)
                .navigationTitle(page.title.isEmpty ? (URL(string: sheet.url)?.host ?? sheet.url) : page.title)
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) {
                        Button(L10n.t("forward.done")) { model.forwards.webSheet = nil }.accessibilityIdentifier("forwardSheet.done")
                    }
                    ToolbarItemGroup(placement: .bottomBar) {
                        Button { page.web?.goBack() } label: { Image(systemName: "chevron.backward") }
                            .disabled(!page.canGoBack).accessibilityLabel(L10n.t("forward.back"))
                        Button { page.web?.goForward() } label: { Image(systemName: "chevron.forward") }
                            .disabled(!page.canGoForward).accessibilityLabel(L10n.t("forward.forwardNav"))
                        Spacer()
                        Menu {
                            Button(L10n.t("forward.onlyInYahui")) {}.disabled(true)
                            Text(L10n.t("forward.onlyInYahuiWhy"))
                        } label: { Image(systemName: "info.circle") }
                            .accessibilityLabel(L10n.t("forward.onlyInYahui"))
                        Button { page.web?.reload() } label: { Image(systemName: "arrow.clockwise") }
                            .accessibilityLabel(L10n.t("forward.reload"))
                    }
                }
        }
        .accessibilityIdentifier("forwardSheet")
        .onDisappear {
            // The forward ends with its sheet (it was made for it); a later click makes it again.
            if let id = sheet.forwardId, model.forwards.webSheet?.forwardId != id { model.forwards.stop(id) }
        }
    }
}

@MainActor @Observable final class ForwardWebPage: NSObject, WKNavigationDelegate {
    var title = ""
    var canGoBack = false
    var canGoForward = false
    @ObservationIgnored weak var web: WKWebView?
    @ObservationIgnored var observers: [NSKeyValueObservation] = []

    func attach(_ w: WKWebView) {
        web = w
        observers = [
            w.observe(\.title) { [weak self] w, _ in MainActor.assumeIsolated { self?.title = w.title ?? "" } },
            w.observe(\.canGoBack) { [weak self] w, _ in MainActor.assumeIsolated { self?.canGoBack = w.canGoBack } },
            w.observe(\.canGoForward) { [weak self] w, _ in MainActor.assumeIsolated { self?.canGoForward = w.canGoForward } },
        ]
    }
}

struct ForwardWebViewRepresentable: UIViewRepresentable {
    let page: ForwardWebPage
    let url: String

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        let w = WKWebView(frame: .zero, configuration: config)
        w.allowsBackForwardNavigationGestures = true
        w.accessibilityLabel = "Forwarded page"
        page.attach(w)
        if let u = URL(string: url) { w.load(URLRequest(url: u)) }
        return w
    }

    func updateUIView(_ w: WKWebView, context: Context) {}
}
#endif
