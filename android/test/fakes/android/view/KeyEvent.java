package android.view;

public class KeyEvent extends InputEvent {
    public static final int ACTION_DOWN = 0;
    public static final int ACTION_UP = 1;
    public static final int KEYCODE_ENTER = 66;
    private final String text;

    public KeyEvent(long down, long at, int action, int code, int repeat, int meta, int device, int scan, int flags,
            int source) {
        text = "key " + code + (action == ACTION_DOWN ? " down" : " up");
    }

    @Override
    public String toString() {
        return text;
    }
}
