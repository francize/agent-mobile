package agentmobile;

import android.app.UiAutomation;
import android.os.Build;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.util.Collections;
import java.util.List;

/** A missing tree never licenses looking at the default display. */
final class VirtualTree {
    private static List<AccessibilityWindowInfo> windows(Screen screen, Automation automation, long limit)
            throws Exception {
        if (screen.displayId <= 0 || Build.VERSION.SDK_INT < 30) return Collections.emptyList();
        UiAutomation link = automation.connection(limit);
        if (Build.VERSION.SDK_INT >= 34) link.clearCache();
        List<AccessibilityWindowInfo> list = link.getWindowsOnAllDisplays().get(screen.displayId);
        if (list == null || list.isEmpty()) return Collections.emptyList();
        for (AccessibilityWindowInfo window : list) {
            if (window.getDisplayId() != screen.displayId) throw new TreeError(TreeError.GONE);
            if (window.getType() == AccessibilityWindowInfo.TYPE_APPLICATION)
                return Collections.singletonList(window);
        }
        return Collections.emptyList();
    }

    static String read(Screen screen, Automation automation, AppNames names, long reading, long limit) throws Exception {
        if (screen.home) return Desktop.desktopTree(screen, reading);
        Scene scene = null;
        try {
            List<AccessibilityWindowInfo> list = windows(screen, automation, limit);
            if (!list.isEmpty()) scene = Scene.look(list, screen, limit);
        } catch (TreeError unavailable) {
            if (TreeError.GONE.equals(unavailable.code)) throw unavailable;
        }
        if (scene == null || scene.front == null) {
            scene = Scene.look(Collections.emptyList(), screen, limit);
            scene.walk.miss();
        }
        return new SceneWriter(scene, names).write(reading);
    }

    static boolean fill(Screen screen, Automation automation, String text, Patience host, Input input) throws Exception {
        if (Build.VERSION.SDK_INT < 36 || (screen.features & 0x800000) != 0 || text.isEmpty() || text.length() > 256
                || text.codePoints().anyMatch(Character::isISOControl)) return false;
        List<AccessibilityWindowInfo> list = windows(screen, automation, host.end);
        if (list.isEmpty()) return false;
        AccessibilityWindowInfo window = list.get(0);
        AccessibilityNodeInfo root = window.getRoot();
        if (root == null || root.getPackageName() == null) return false;
        String pkg = root.getPackageName().toString();
        AccessibilityNodeInfo field = root.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
        return field != null && field.getWindowId() == window.getId()
                && input.virtualScreen(screen.turn) != null && Desktop.matches(screen, pkg)
                && Typing.fillEmpty(field, pkg, text, host);
    }
}
