import SwiftUI
import UsageWidget
import WidgetKit

// YahuiPhoneWidget: the Home Screen widget extension. Everything it draws and reads is the UsageWidget target of
// apple/Packages/YahuiPhone (the app writes the file the widget reads).

@main
struct YahuiWidgets: WidgetBundle {
    var body: some Widget {
        UsageLimitsWidget()
    }
}
