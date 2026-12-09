import CoreGraphics
import Foundation

// An SVG in the native image viewer (iPhone, iPad). An SVG has no byte
// signature and UIImage cannot decode it, so the viewer picks it by the mime
// its read carries (the source types an SVG document `image/svg+xml`) and
// draws it through a web view as an `<img>` (ChatHost/SvgRasterizer). This is
// the part of that without UIKit or WebKit: which images take that path, the
// size the SVG is drawn at, how many pixels the drawing gets, and the page the
// web view loads.

public enum SvgImage {
    /// The size an SVG without a usable width, height or viewBox is drawn at (a browser's default object size).
    public static let defaultSize = CGSize(width: 300, height: 150)

    /// The read is an SVG: its mime (from the read, the content block, or a data URL) is `image/svg+xml`,
    /// with any parameters.
    public static func isSvg(mime: String?) -> Bool {
        guard let m = mime?.split(separator: ";", maxSplits: 1).first else { return false }
        return m.trimmingCharacters(in: .whitespaces).lowercased() == "image/svg+xml"
    }

    /// The mime a `data:` URL is labelled with (nil: not a data URL, or none given).
    public static func mime(dataUrl: String) -> String? {
        guard dataUrl.hasPrefix("data:"), let end = dataUrl.firstIndex(where: { $0 == ";" || $0 == "," }) else { return nil }
        let m = dataUrl[dataUrl.index(dataUrl.startIndex, offsetBy: 5)..<end]
        return m.isEmpty ? nil : String(m)
    }

    /// The SVG's own size in CSS pixels, from its root element: `width` and `height` (px, unitless or pt);
    /// one of them with the viewBox's proportions; else the viewBox's size; else `defaultSize`.
    /// Percentages and font-relative units count as not given. Each side is kept within 1…16384.
    public static func size(_ data: Data) -> CGSize {
        let text = String(decoding: data.prefix(64 * 1024), as: UTF8.self)
        guard let tag = rootTag(text) else { return defaultSize }
        let w = attribute("width", in: tag).flatMap(length), h = attribute("height", in: tag).flatMap(length)
        let box = attribute("viewBox", in: tag).flatMap(viewBox)
        let s: CGSize
        switch (w, h, box) {
        case let (w?, h?, _): s = CGSize(width: w, height: h)
        case let (w?, nil, b?): s = CGSize(width: w, height: w * b.height / b.width)
        case let (nil, h?, b?): s = CGSize(width: h * b.width / b.height, height: h)
        case let (nil, nil, b?): s = b
        case let (w?, nil, nil): s = CGSize(width: w, height: defaultSize.height)
        case let (nil, h?, nil): s = CGSize(width: defaultSize.width, height: h)
        case (nil, nil, nil): s = defaultSize
        }
        return CGSize(width: min(16384, max(1, s.width)), height: min(16384, max(1, s.height)))
    }

    /// Pixels per point of the drawing: sharp up to 3× the SVG's own size on this screen (the viewer zooms an image
    /// fitted at its own size to 3×), with at most `maxPixels` on the long side.
    public static func rasterScale(size: CGSize, screenScale: CGFloat, maxPixels: CGFloat = 4096) -> CGFloat {
        let long = max(1, size.width, size.height)
        return min(max(1, screenScale) * 3, maxPixels / long)
    }

    /// The page the web view loads: the SVG only as an `<img>` from a base64 data URL, at `size`. An SVG drawn as an
    /// image runs no script and loads nothing outside itself; the page's policy also allows no script and no source but
    /// `data:` images (the web view has JavaScript off as well). The SVG's text never appears in the page as markup.
    public static func page(_ data: Data, size: CGSize) -> String {
        let w = Int(size.width.rounded(.up)), h = Int(size.height.rounded(.up))
        return "<!doctype html><html><head><meta charset=\"utf-8\">"
            + "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src data:; style-src 'unsafe-inline'\">"
            + "<meta name=\"viewport\" content=\"width=\(w), initial-scale=1\">"
            + "<style>html,body{margin:0;padding:0;background:transparent;overflow:hidden}"
            + "img{display:block;width:\(w)px;height:\(h)px}</style></head>"
            + "<body><img alt=\"\" src=\"data:image/svg+xml;base64,\(data.base64EncodedString())\"></body></html>"
    }

    // MARK: Parsing the root element

    /// The root `<svg …>` start tag's attributes (comments, an XML declaration and a doctype before it are skipped).
    static func rootTag(_ text: String) -> String? {
        var rest = Substring(text)
        while let open = rest.firstIndex(of: "<") {
            let after = rest[open...]
            if after.hasPrefix("<!--") {
                guard let end = after.range(of: "-->") else { return nil }
                rest = after[end.upperBound...]
                continue
            }
            if after.hasPrefix("<?") || after.hasPrefix("<!") {
                guard let end = after.firstIndex(of: ">") else { return nil }
                rest = after[after.index(after: end)...]
                continue
            }
            // The root element: `<svg` or a prefixed `<x:svg`.
            let name = after.dropFirst().prefix { !$0.isWhitespace && $0 != ">" && $0 != "/" }
            guard name == "svg" || name.hasSuffix(":svg"), let end = after.firstIndex(of: ">") else { return nil }
            return String(after[name.endIndex..<end])
        }
        return nil
    }

    static func attribute(_ name: String, in tag: String) -> String? {
        let pattern = "(?:^|\\s)" + NSRegularExpression.escapedPattern(for: name) + "\\s*=\\s*(?:\"([^\"]*)\"|'([^']*)')"
        guard let re = try? NSRegularExpression(pattern: pattern),
              let m = re.firstMatch(in: tag, range: NSRange(tag.startIndex..., in: tag)) else { return nil }
        for i in 1...2 { if let r = Range(m.range(at: i), in: tag) { return String(tag[r]) } }
        return nil
    }

    /// A length in CSS pixels: a number, `px` or `pt`; nil for anything else or not positive.
    static func length(_ s: String) -> CGFloat? {
        let t = s.trimmingCharacters(in: .whitespaces).lowercased()
        let pt = t.hasSuffix("pt"), num = t.hasSuffix("px") || pt ? t.dropLast(2) : Substring(t)
        guard let v = Double(num.trimmingCharacters(in: .whitespaces)), v.isFinite, v > 0 else { return nil }
        return CGFloat(pt ? v * 4 / 3 : v)
    }

    /// The width and height of a `viewBox` ("min-x min-y width height", spaces or commas); nil unless both are positive.
    static func viewBox(_ s: String) -> CGSize? {
        let parts = s.split(whereSeparator: { $0 == "," || $0.isWhitespace }).compactMap { Double($0) }
        guard parts.count == 4, parts[2].isFinite, parts[3].isFinite, parts[2] > 0, parts[3] > 0 else { return nil }
        return CGSize(width: parts[2], height: parts[3])
    }
}
