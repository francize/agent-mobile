package agentmobile;

import android.app.UiAutomation;
import android.os.SystemClock;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.util.List;
import java.util.concurrent.Callable;

/** One explicit local edit. Never use the global focused node or fall back to a key or a paste. */
final class VirtualEditor {
    static boolean write(int display, String pkg, String text, Callable<Boolean> current) throws Exception {
        if (display <= 0 || pkg.isEmpty()) return false;
        Automation automation = new Automation(new Calm());
        Patience host = new Patience(SystemClock.uptimeMillis() + 1800);
        try {
            UiAutomation link = automation.connection(host.end);
            AccessibilityNodeInfo node = null;
            for (int i = 0; i < 5 && !host.isOver(); i++) {
                link.clearCache();
                List<AccessibilityWindowInfo> windows = link.getWindowsOnAllDisplays().get(display);
                if (windows != null && !windows.isEmpty()) {
                    AccessibilityWindowInfo window = windows.get(0);
                    if (window.getDisplayId() != display || window.getType() != AccessibilityWindowInfo.TYPE_APPLICATION)
                        return false;
                    AccessibilityNodeInfo root = window.getRoot();
                    if (root != null) node = root.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
                    if (node != null && node.getWindowId() == window.getId()) break;
                    node = null;
                }
                SystemClock.sleep(60);
            }
            return node != null && current.call() && Typing.fillEmpty(node, pkg, text, host);
        } finally {
            automation.close();
        }
    }
}
