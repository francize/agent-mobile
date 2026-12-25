import SwiftUI

/// What agents may do with an Android phone beyond the screen. In the More menu and the menu bar, and nowhere else: an
/// agent has no other way to these settings either.
struct AgentAccessItems: View {
    let model: AppModel

    var body: some View {
        // Said on the outside too, so that nobody has to open it to find out.
        Menu(model.agentMayUseShell ? L("menu.agents.shellIsOn") : L("menu.agents")) {
            Button(L("menu.agents.folder")) { model.chooseSharedFolder() }
            if let folder = model.sharedFolder {
                Text(L("menu.agents.folder.now", folder.name))
                Button(L("menu.agents.folder.none")) { model.setSharedFolder(nil) }
            }
            Divider()
            Toggle(L("menu.agents.shell"), isOn: Binding { model.agentMayUseShell } set: { model.allowShell($0) })
            if model.agentMayUseShell { Text(L("menu.agents.shell.now")) }
        }
    }
}
