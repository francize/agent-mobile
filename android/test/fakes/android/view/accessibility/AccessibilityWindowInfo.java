package android.view.accessibility;

import android.graphics.Rect;

public class AccessibilityWindowInfo {
    public static final int TYPE_APPLICATION = 1;
    public static final int TYPE_INPUT_METHOD = 2;
    public static final int TYPE_SYSTEM = 3;

    public int type = TYPE_APPLICATION;
    public boolean active;
    public Rect box = new Rect(0, 0, 1080, 2400);
    public AccessibilityNodeInfo root;

    public int getType() {
        return type;
    }

    public boolean isActive() {
        return active;
    }

    public AccessibilityNodeInfo getRoot() {
        return root;
    }

    public void getBoundsInScreen(Rect to) {
        to.set(box);
    }
}
