package android.view.accessibility;

public class AccessibilityEvent {
    public static final int TYPE_VIEW_CLICKED = 0x1;
    public static final int TYPE_VIEW_SELECTED = 0x4;
    public static final int TYPE_VIEW_TEXT_CHANGED = 0x10;
    public static final int TYPE_WINDOW_STATE_CHANGED = 0x20;
    public static final int TYPE_WINDOW_CONTENT_CHANGED = 0x800;
    public static final int TYPE_VIEW_SCROLLED = 0x1000;
    private final int type;
    private final String app;

    public AccessibilityEvent(int type, String app) {
        this.type = type;
        this.app = app;
    }

    public int getEventType() {
        return type;
    }

    public CharSequence getPackageName() {
        return app;
    }
}
