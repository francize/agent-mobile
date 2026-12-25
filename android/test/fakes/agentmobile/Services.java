package agentmobile;

import android.view.InputEvent;
import java.util.ArrayList;
import java.util.List;

/** The two system services that `Input` and `Screen` use. */
final class Services {
    static final List<String> injected = new ArrayList<>();
    static boolean refuses;
    static int width = 1080;
    static int height = 2400;
    static int rotation;

    static Object get(String service, String type) {
        return service.equals("input") ? new InputManager() : new DisplayManager();
    }

    public static class InputManager {
        public boolean injectInputEvent(InputEvent event, int mode) {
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
