import Foundation

/// The Mac app's bundle id moved from `local.yahui.mac` to `dev.yahui.mac` with the signed releases,
/// and its UserDefaults domain with it. On the first launch under the new id the old
/// domain's keys are copied into the new one (sidebar, drafts, settings, window frames); the old domain
/// is left where it is.
public enum PreferencesMove {
    /// The domain before the move (test builds still run under this id and never move it).
    public static let oldDomain = "local.yahui.mac"
    /// Written into the new domain, holding the old domain's name, when the keys were copied.
    public static let marker = "yahui.movedFrom"

    /// The new domain after the move, or nil when there is nothing to do: the old domain is empty, the
    /// move was done before (the marker), or the new domain already holds the app's own preferences
    /// (`yahui.` keys: the new id was in use before). Keys already in the new domain keep their values.
    public static func moved(old: [String: Any], new: [String: Any]) -> [String: Any]? {
        guard new[marker] == nil, !old.isEmpty, !new.keys.contains(where: { $0.hasPrefix("yahui.") }) else { return nil }
        var out = new
        for (key, value) in old where out[key] == nil { out[key] = value }
        out[marker] = oldDomain
        return out
    }

    /// Moves the old domain into `domain` (this app's) once. Not for test runs with `--prefs-file`, and not
    /// when this app is still the old id. Returns the number of keys copied.
    @discardableResult
    public static func run(domain: String?, defaults: UserDefaults = .standard) -> Int {
        guard let domain, domain != oldDomain,
              let out = moved(old: defaults.persistentDomain(forName: oldDomain) ?? [:],
                              new: defaults.persistentDomain(forName: domain) ?? [:]) else { return 0 }
        let before = defaults.persistentDomain(forName: domain)?.count ?? 0
        defaults.setPersistentDomain(out, forName: domain)
        return out.count - before - 1
    }
}
