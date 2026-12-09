import Foundation

/// The name a device proposes when it pairs. iOS gives apps only a generic
/// "iPhone" for the device's name (without an entitlement), but the model
/// identifier (`hw.machine`, e.g. `iPhone17,1`) is available, and the
/// model's name is a better default ("iPhone 16 Pro"). The user can edit it
/// before pairing, and rename the device later (here or on the Mac).
public enum DeviceName {
    /// Model identifiers of recent devices and their names. Unknown ones
    /// (newer models, the Simulator) fall back to the family.
    static let models: [String: String] = [
        "iPhone13,1": "iPhone 12 mini", "iPhone13,2": "iPhone 12", "iPhone13,3": "iPhone 12 Pro",
        "iPhone13,4": "iPhone 12 Pro Max", "iPhone14,4": "iPhone 13 mini", "iPhone14,5": "iPhone 13",
        "iPhone14,2": "iPhone 13 Pro", "iPhone14,3": "iPhone 13 Pro Max", "iPhone14,6": "iPhone SE",
        "iPhone14,7": "iPhone 14", "iPhone14,8": "iPhone 14 Plus", "iPhone15,2": "iPhone 14 Pro",
        "iPhone15,3": "iPhone 14 Pro Max", "iPhone15,4": "iPhone 15", "iPhone15,5": "iPhone 15 Plus",
        "iPhone16,1": "iPhone 15 Pro", "iPhone16,2": "iPhone 15 Pro Max", "iPhone17,3": "iPhone 16",
        "iPhone17,4": "iPhone 16 Plus", "iPhone17,1": "iPhone 16 Pro", "iPhone17,2": "iPhone 16 Pro Max",
        "iPhone17,5": "iPhone 16e", "iPhone18,1": "iPhone 17 Pro", "iPhone18,2": "iPhone 17 Pro Max",
        "iPhone18,3": "iPhone 17", "iPhone18,4": "iPhone Air",
        "iPad13,18": "iPad", "iPad13,19": "iPad", "iPad14,1": "iPad mini", "iPad14,2": "iPad mini",
        "iPad16,1": "iPad mini", "iPad16,2": "iPad mini", "iPad13,16": "iPad Air", "iPad13,17": "iPad Air",
        "iPad14,8": "iPad Air", "iPad14,9": "iPad Air", "iPad14,10": "iPad Air", "iPad14,11": "iPad Air",
        "iPad16,3": "iPad Pro", "iPad16,4": "iPad Pro", "iPad16,5": "iPad Pro", "iPad16,6": "iPad Pro"
    ]

    /// The name to propose for a model identifier.
    public static func proposed(model: String) -> String {
        if let n = models[model] { return n }
        if model.hasPrefix("iPad") { return "iPad" }
        return "iPhone"
    }

    /// `iPhone` or `iPad`, as the hub records the kind.
    public static func kind(model: String) -> String {
        model.hasPrefix("iPad") ? "iPad" : "iPhone"
    }

    /// A name as it is sent: trimmed, at most 64 characters, never empty.
    public static func cleaned(_ name: String, model: String) -> String {
        let n = String(name.trimmingCharacters(in: .whitespacesAndNewlines).prefix(64))
        return n.isEmpty ? proposed(model: model) : n
    }
}
