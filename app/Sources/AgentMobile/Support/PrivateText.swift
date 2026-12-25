import SwiftUI

/// A value that becomes stars when the user hides what the window tells about the phone and the account.
struct PrivateText: View {
    @Environment(AppModel.self) private var model
    let value: String

    init(_ value: String) { self.value = value }

    var body: some View {
        if model.masksDetails {
            Text(AppModel.mask).accessibilityLabel(L("a11y.masked"))
        } else {
            Text(value)
        }
    }
}
