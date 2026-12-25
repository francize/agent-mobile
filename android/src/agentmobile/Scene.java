package agentmobile;

import android.graphics.Rect;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.util.List;

/** Everything on the screen at one moment, what is on top last. Also what the keyboard hides. */
final class Scene implements Walk.Source<AccessibilityNodeInfo> {
    final Screen screen;
    final Walk<AccessibilityNodeInfo> walk;
    /** Package of the app in front. null: unknown. */
    String front;
    /** The keyboard is one control. Its keys would be found in place of the words of the app. */
    AccessibilityNodeInfo keyboard;
    final Rect keyboardArea = new Rect();

    private Scene(Screen screen, long limit) {
        this.screen = screen;
        walk = new Walk<>(this, limit);
    }

    /** windows: topmost first. null: the one in front has no content, because it opens, closes or hangs. */
    static Scene look(List<AccessibilityWindowInfo> windows, Screen screen, long limit) {
        Scene scene = new Scene(screen, limit);
        for (AccessibilityWindowInfo window : windows) {
            if (!scene.add(window)) return null;
        }
        scene.walk.reverse();
        return scene;
    }

    /** Whether one of them is where a window is that has the whole screen. */
    static boolean fills(List<AccessibilityWindowInfo> windows, Screen screen) {
        Rect whole = new Rect(0, 0, screen.width, screen.height);
        Rect area = new Rect();
        for (AccessibilityWindowInfo window : windows) {
            window.getBoundsInScreen(area);
            if (area.equals(whole)) return true;
        }
        return false;
    }

    private boolean add(AccessibilityWindowInfo window) {
        Rect area = new Rect();
        window.getBoundsInScreen(area);
        int type = window.getType();
        if (type == AccessibilityWindowInfo.TYPE_SYSTEM && screen.isBar(area.left, area.top, area.right, area.bottom)) {
            return true;
        }
        AccessibilityNodeInfo root = root(window);
        if (root == null) {
            if (type == AccessibilityWindowInfo.TYPE_APPLICATION) walk.miss();
            return !window.isActive();
        }
        if (type == AccessibilityWindowInfo.TYPE_INPUT_METHOD) {
            keyboard = root;
            keyboardArea.set(area);
        } else if (window.isActive() || front == null && type == AccessibilityWindowInfo.TYPE_APPLICATION) {
            front = root.getPackageName() == null ? null : root.getPackageName().toString();
        }
        walk.add(root);
        return true;
    }

    /** null: it has none. The system remembers the content of an app that hangs, so the one in front is asked. */
    private static AccessibilityNodeInfo root(AccessibilityWindowInfo window) {
        AccessibilityNodeInfo root = window.getRoot();
        return root == null || window.isActive() && !root.refresh() ? null : root;
    }

    @Override
    public int children(AccessibilityNodeInfo of) {
        return of == keyboard ? 0 : of.getChildCount();
    }

    @Override
    public AccessibilityNodeInfo child(AccessibilityNodeInfo of, int index) {
        AccessibilityNodeInfo child = of.getChild(index);
        return child == null || !child.isVisibleToUser() ? null : child;
    }
}
