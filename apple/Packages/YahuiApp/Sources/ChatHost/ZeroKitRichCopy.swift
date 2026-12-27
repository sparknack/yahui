import Foundation

/// What a copy of the transcript puts on the pasteboard beside its text, for editors that keep formatting: the
/// copied Markdown as HTML. Paragraphs, headings, lists, quotes, code blocks, inline code, bold, italic, struck text,
/// links, tables and rules keep their form; math and diagrams are not drawn, their source goes in a code element.
public enum ZeroKitRichCopy {
    /// `markdown` as one HTML fragment (UTF-8, its charset declared for readers that guess otherwise).
    public static func html(fromMarkdown markdown: String) -> String {
        var out = #"<meta charset="utf-8">"#
        // The open lists, outermost first: their tags.
        var lists: [String] = []
        func closeLists(to depth: Int) {
            while lists.count > depth { out += "</\(lists.removeLast())>" }
        }
        for block in ZeroKitMarkdown.parse(markdown, allowHerdr: false) {
            if case .listItem(let indent, let marker, let task, let inlines, _) = block {
                let tag = task == nil && marker.first?.isNumber == true ? "ol" : "ul"
                let depth = max(0, indent) + 1
                closeLists(to: depth)
                if lists.count == depth, lists.last != tag { closeLists(to: depth - 1) }
                while lists.count < depth { out += "<\(tag)>"; lists.append(tag) }
                let box = task.map { $0 == .checked ? "☑ " : "☐ " } ?? ""
                out += "<li>\(box)\(inline(inlines))</li>"
                continue
            }
            closeLists(to: 0)
            switch block {
            case .heading(let level, let inlines):
                let n = max(1, min(6, level))
                out += "<h\(n)>\(inline(inlines))</h\(n)>"
            case .paragraph(let inlines):
                out += "<p>\(inline(inlines))</p>"
            case .quote(let depth, let inlines):
                let d = max(1, depth)
                out += String(repeating: "<blockquote>", count: d) + "<p>\(inline(inlines))</p>"
                    + String(repeating: "</blockquote>", count: d)
            case .codeBlock(let language, let lines, _):
                out += code(lines.joined(separator: "\n"), language: language)
            case .referenced(let body):
                out += code(body.preview ?? "", language: nil)
            case .mermaid(let source):
                out += code(source, language: "mermaid")
            case .mathBlock(let tex):
                out += code(tex, language: "math")
            case .table(let headers, let alignments, let rows):
                func cell(_ tag: String, _ nodes: [[ZeroKitMarkdown.InlineNode]], _ i: Int) -> String {
                    let align: String
                    switch i < alignments.count ? alignments[i] : .leading {
                    case .leading: align = ""
                    case .center: align = #" style="text-align:center""#
                    case .trailing: align = #" style="text-align:right""#
                    }
                    return "<\(tag)\(align)>\(i < nodes.count ? inline(nodes[i]) : "")</\(tag)>"
                }
                out += "<table><thead><tr>" + headers.indices.map { cell("th", headers, $0) }.joined() + "</tr></thead><tbody>"
                for row in rows {
                    out += "<tr>" + headers.indices.map { cell("td", row, $0) }.joined() + "</tr>"
                }
                out += "</tbody></table>"
            case .image(let source, let alt):
                if case .remoteURL(let url, _, _) = source {
                    out += #"<p><img src="\#(escape(url))" alt="\#(escape(alt))"></p>"#
                } else if !alt.isEmpty {
                    out += "<p>\(escape(alt))</p>"
                }
            case .pathTiles:
                break
            case .thematicBreak:
                out += "<hr>"
            case .listItem:
                break
            }
        }
        closeLists(to: 0)
        return out
    }

    private static func code(_ text: String, language: String?) -> String {
        let cls = language.flatMap { $0.isEmpty ? nil : #" class="language-\#(escape($0))""# } ?? ""
        return "<pre><code\(cls)>\(escape(text))</code></pre>"
    }

    private static func inline(_ nodes: [ZeroKitMarkdown.InlineNode]) -> String {
        nodes.map { node -> String in
            switch node {
            case .text(let s, let style):
                if case .remoteImage(let url, let alt, _)? = style.target {
                    return #"<img src="\#(escape(url))" alt="\#(escape(alt))">"#
                }
                var html = escape(s)
                if style.isCode { html = "<code>\(html)</code>" }
                if style.isStrikethrough { html = "<del>\(html)</del>" }
                if style.isItalic { html = "<em>\(html)</em>" }
                if style.isBold { html = "<strong>\(html)</strong>" }
                if case .link(let url)? = style.target {
                    html = #"<a href="\#(escape(url))">\#(html)</a>"#
                }
                return html
            case .inlineMath(_, let raw):
                return "<code>\(escape(raw))</code>"
            case .inlineLocalImage(let path, let alt):
                return escape(alt.isEmpty ? (path as NSString).lastPathComponent : alt)
            }
        }.joined()
    }

    static func escape(_ s: String) -> String {
        var out = ""
        out.reserveCapacity(s.utf8.count)
        for ch in s {
            switch ch {
            case "&": out += "&amp;"
            case "<": out += "&lt;"
            case ">": out += "&gt;"
            case "\"": out += "&quot;"
            default: out.append(ch)
            }
        }
        return out
    }
}
