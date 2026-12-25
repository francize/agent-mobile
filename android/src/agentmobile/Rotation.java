package agentmobile;

import android.os.SystemClock;
import java.lang.reflect.Method;

/** The rotation that the settings of the phone ask for. An app in front may still show itself another way. */
final class Rotation {
    private static final long TURN_MS = 1_500;
    private static final long LOOK_MS = 50;

    private final boolean locked;
    private final int user;

    private Rotation(boolean locked, int user) {
        this.locked = locked;
        this.user = user;
    }

    static Rotation now() throws Exception {
        boolean locked = (boolean) call("isRotationFrozen", 0);
        // The display is no answer here: it follows the app in front.
        String user = locked ? Services.setting("user_rotation") : "null";
        return new Rotation(locked, "null".equals(user) ? 0 : Integer.parseInt(user));
    }

    void restore() throws ReflectiveOperationException {
        if (locked) call("freezeRotation", user);
        else call("thawRotation", 0);
    }

    /** Gives what the phone really shows then. When the app in front does not turn, nothing is left behind. */
    static boolean turn(boolean landscape, Patience host) throws Exception {
        Screen screen = Screen.now();
        Rotation before = now();
        boolean landscapeByNature = screen.isLandscape() == (screen.rotation % 2 == 0);
        int wanted = landscapeByNature == landscape ? 0 : 1;
        boolean isShown = screen.isLandscape() == landscape;
        // An app that stays as it is hides that the phone is locked to the other direction. The next one would show it.
        if (isShown && (!before.locked || before.user % 2 == wanted)) return landscape;
        if (host.isOver()) throw new TreeError(TreeError.STUCK);
        call("freezeRotation", wanted);
        long limit = SystemClock.uptimeMillis() + TURN_MS;
        while (Screen.now().isLandscape() != landscape) {
            if (SystemClock.uptimeMillis() > limit) {
                before.restore();
                return Screen.now().isLandscape();
            }
            SystemClock.sleep(LOOK_MS);
        }
        return landscape;
    }

    /** ([rotation], [caller]): Android 15 also wants to know who asks. */
    private static Object call(String name, int rotation) throws ReflectiveOperationException {
        Object windows = Services.get("window", "android.view.IWindowManager");
        Method method = Services.method(windows, name);
        Class<?>[] types = method.getParameterTypes();
        Object[] args = new Object[types.length];
        for (int i = 0; i < types.length; i++) args[i] = types[i] == int.class ? (Object) rotation : Agent.TAG;
        return method.invoke(windows, args);
    }
}
