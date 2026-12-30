package agentmobile;

import android.view.InputEvent;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.List;

/** The three system services that `Input`, `Screen` and `Rotation` use. */
final class Services {
    static final List<String> injected = new ArrayList<>();
    static boolean refuses;
    static int injectedDisplay;
    static int width = 1080;
    static int height = 2400;
    static int rotation;

    /** The rotation of the settings. The user locked it, or not. */
    static boolean locked;
    static String userRotation = "0";
    /** The app in front shows itself in one way only. */
    static boolean stubborn;
    /** How often the display has turned. */
    static int turns;

    static Object get(String service, String type) {
        if (service.equals("window")) return new WindowManager();
        return service.equals("input") ? new InputManager() : new DisplayManager();
    }

    static Method method(Object service, String name) throws NoSuchMethodException {
        for (Method method : service.getClass().getMethods()) {
            if (method.getName().equals(name)) return method;
        }
        throw new NoSuchMethodException(name);
    }

    static String setting(String name) {
        return name.equals("user_rotation") ? userRotation : "null";
    }

    /** As on Android 15. The phone lies in portrait, so without a lock it shows that. */
    public static class WindowManager {
        public boolean isRotationFrozen() {
            return locked;
        }

        public void freezeRotation(int to, String caller) {
            locked = true;
            userRotation = "" + to;
            show(to);
        }

        public void thawRotation(String caller) {
            locked = false;
            show(0);
        }

        private static void show(int to) {
            if (stubborn || (to % 2 == 0) == (rotation % 2 == 0)) return;
            int side = width;
            width = height;
            height = side;
            rotation = to;
            turns++;
        }
    }

    public static class InputManager {
        public boolean injectInputEvent(InputEvent event, int mode) {
            injectedDisplay = event.getDisplayId();
            injected.add(event.toString());
            return !refuses;
        }
    }

    public static class DisplayManager {
        public DisplayInfo getDisplayInfo(int display) {
            return new DisplayInfo();
        }
    }

    public static class DisplayInfo {
        public int logicalWidth = width;
        public int logicalHeight = height;
        public int rotation = Services.rotation;
        public int layerStack;
    }
}
