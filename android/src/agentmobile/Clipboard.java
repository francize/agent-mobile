package agentmobile;

import android.content.ClipData;
import android.util.Log;
import android.view.KeyEvent;
import java.lang.reflect.Method;

/** Puts text on the clipboard and pastes it. */
final class Clipboard {
    private static final String CALLER = "com.android.shell";
    private final Input input;

    Clipboard(Input input) {
        this.input = input;
    }

    /**
     * The system drops a refused write without an error, and answers null while the phone is locked.
     * So the text is read back first: nothing is pasted unless it is this text.
     */
    boolean paste(String text) {
        try {
            Object clipboard = Services.get("clipboard", "android.content.IClipboard");
            call(clipboard, "setPrimaryClip", ClipData.newPlainText(null, text));
            ClipData now = (ClipData) call(clipboard, "getPrimaryClip", null);
            CharSequence held = now == null || now.getItemCount() == 0 ? null : now.getItemAt(0).getText();
            if (held == null || !text.contentEquals(held)) return false;
            return input.key(KeyEvent.KEYCODE_PASTE);
        } catch (ReflectiveOperationException | RuntimeException e) {
            Log.w(Agent.TAG, "paste", e);
            return false;
        }
    }

    /** (clip, caller, [attribution tag], user, [device]): Android 13 to 16 have three forms of it. */
    static Object call(Object clipboard, String name, ClipData clip) throws ReflectiveOperationException {
        Method method = Services.method(clipboard, name);
        Class<?>[] types = method.getParameterTypes();
        Object[] args = new Object[types.length];
        boolean named = false;
        for (int i = 0; i < types.length; i++) {
            if (types[i] == ClipData.class) {
                args[i] = clip;
            } else if (types[i] == String.class) {
                args[i] = named ? null : CALLER;
                named = true;
            } else if (types[i] == int.class) {
                args[i] = 0;
            } else {
                throw new NoSuchMethodException(method.toString());
            }
        }
        return method.invoke(clipboard, args);
    }
}
