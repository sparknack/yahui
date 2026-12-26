import Foundation

/// A model's name without its broad word, for a chip too narrow for the whole name: what tells models apart stays.
/// Read from the name's text alone (never from the agent). Broad words: a family name leading the name, followed by a
/// space or a hyphen ("Gemini Carbon", "Gemini-Carbon" → "Carbon"; "GPT-6.2-Sol" → "6.2-Sol"; "Claude Opus 5.5" →
/// "Opus 5.5"), and a word that wraps the name in brackets ("Orchestrator(Carbon)", "Orchestrator (Carbon)" →
/// "Carbon"). Matched without regard to case.
public enum ModelNameForms {
    static let families = ["Gemini", "GPT", "Claude"]
    static let wrappers = ["Orchestrator"]

    /// The name without its broad word; nil when it has none, or is only that word.
    public static func short(_ name: String) -> String? {
        let text = name.trimmingCharacters(in: .whitespaces)
        for w in wrappers {
            guard let rest = after(w, in: text)?.drop(while: { $0 == " " }), rest.first == "(", rest.last == ")" else { continue }
            let inner = rest.dropFirst().dropLast().trimmingCharacters(in: .whitespaces)
            if !inner.isEmpty { return short(inner) ?? inner }
        }
        for f in families {
            guard let rest = after(f, in: text), let sep = rest.first, sep == " " || sep == "-" else { continue }
            let tail = rest.dropFirst().trimmingCharacters(in: .whitespaces)
            if !tail.isEmpty { return tail }
        }
        return nil
    }

    /// The text after `word` when the text starts with it.
    private static func after(_ word: String, in text: String) -> Substring? {
        guard text.count > word.count, text.prefix(word.count).caseInsensitiveCompare(word) == .orderedSame else { return nil }
        return text.dropFirst(word.count)
    }
}
