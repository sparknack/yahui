#if DEBUG
import AppState
import Foundation

// The walkthrough's fault-injecting client reports through the live client
// it wraps, so Network Debug also works in `--control` runs.
extension FaultClient: NetworkDebugSource {
    func openNetworkDebug(intervalMs: UInt32) -> any NetworkDebugStream {
        (base as? NetworkDebugSource)?.openNetworkDebug(intervalMs: intervalMs) ?? ClosedNetworkDebugStream()
    }
}
#endif
