#if os(iOS)
import AppState
import UIKit
import WebKit

// An SVG for the native image viewer, drawn once into a UIImage.
//
// Why this way: iOS has no public API that decodes SVG (UIImage and ImageIO
// do not), and bundling an SVG renderer would be a second, less tested
// parser. WebKit already draws these SVGs as thumbnails on the chat page, the
// same way: as an `<img>`. An SVG drawn as an image runs no script and fetches
// nothing outside itself; on top of that the web view has JavaScript off, a
// non-persistent data store, a page policy allowing only `data:` images, and
// a navigation delegate that allows nothing but the page itself
// (SvgImage.page). The web view is asked for a PDF of the page (vector, and
// made without the web view being on screen), and the PDF is drawn into a
// bitmap sharp up to the viewer's zoom (SvgImage.rasterScale). The result is
// an ordinary UIImage, so the viewer's zoom, pan, paging and Share work for it
// exactly as for any other image.

@MainActor final class SvgRasterizer: NSObject, WKNavigationDelegate {
    /// The SVG drawn at its own size in points (nil: WebKit could not load or draw it).
    static func image(_ data: Data, screenScale: CGFloat) async -> UIImage? {
        let r = SvgRasterizer(data)
        return await r.run(screenScale: screenScale)
    }

    private let size: CGSize
    private let html: String
    private let web: WKWebView
    private var loaded: CheckedContinuation<Bool, Never>?

    private init(_ data: Data) {
        size = SvgImage.size(data)
        html = SvgImage.page(data, size: size)
        let c = WKWebViewConfiguration()
        c.websiteDataStore = .nonPersistent()
        c.defaultWebpagePreferences.allowsContentJavaScript = false
        c.suppressesIncrementalRendering = true
        web = WKWebView(frame: CGRect(origin: .zero, size: size), configuration: c)
        web.isOpaque = false
        web.backgroundColor = .clear
        web.scrollView.backgroundColor = .clear
        web.scrollView.contentInsetAdjustmentBehavior = .never
        super.init()
        web.navigationDelegate = self
    }

    private func run(screenScale: CGFloat) async -> UIImage? {
        let ok = await withCheckedContinuation { (c: CheckedContinuation<Bool, Never>) in
            loaded = c
            web.loadHTMLString(html, baseURL: nil)
        }
        guard ok else { return nil }
        let conf = WKPDFConfiguration()
        conf.rect = CGRect(origin: .zero, size: size)
        let pdf: Data? = await withCheckedContinuation { c in
            web.createPDF(configuration: conf) { r in c.resume(returning: try? r.get()) }
        }
        guard let pdf, let provider = CGDataProvider(data: pdf as CFData), let doc = CGPDFDocument(provider),
              let page = doc.page(at: 1) else { return nil }
        let box = page.getBoxRect(.mediaBox)
        guard box.width > 0, box.height > 0 else { return nil }
        let format = UIGraphicsImageRendererFormat()
        format.opaque = false
        format.scale = SvgImage.rasterScale(size: size, screenScale: screenScale)
        let size = self.size
        return UIGraphicsImageRenderer(size: size, format: format).image { ctx in
            let g = ctx.cgContext
            g.translateBy(x: 0, y: size.height)
            g.scaleBy(x: size.width / box.width, y: -size.height / box.height)
            g.translateBy(x: -box.minX, y: -box.minY)
            g.drawPDFPage(page)
        }
    }

    private func finish(_ ok: Bool) {
        loaded?.resume(returning: ok)
        loaded = nil
    }

    // MARK: WKNavigationDelegate

    /// Only the page itself (loaded from a string, so `about:blank`) is loaded; nothing navigates anywhere else.
    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        action.request.url?.absoluteString == "about:blank" ? .allow : .cancel
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) { finish(true) }
    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: any Error) { finish(false) }
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: any Error) { finish(false) }
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) { finish(false) }
}
#endif
