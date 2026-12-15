#if os(iOS)
import ChatHost
import UIKit

/// The app's orientations: the iPhone stands upright except while the system's full-screen player is up
/// (`MediaFullScreen`); the iPad turns as it is held.
public final class PhoneAppDelegate: NSObject, UIApplicationDelegate {
    public override init() { super.init() }

    public func application(_ application: UIApplication, supportedInterfaceOrientationsFor window: UIWindow?) -> UIInterfaceOrientationMask {
        MediaFullScreen.orientations(for: UIDevice.current.userInterfaceIdiom)
    }
}
#endif
