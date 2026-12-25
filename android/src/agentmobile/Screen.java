package agentmobile;

import java.lang.reflect.Method;

/** Size and direction of the main display at one moment. */
final class Screen {
    static final int MAIN_DISPLAY = 0;
    private static Object displays;
    private static Method info;

    final int width;
    final int height;
    final int rotation;
    final int layerStack;
    /** Counts the turns of the phone. Set once, by `Input.show`. */
    int turn;

    private Screen(Object info) throws ReflectiveOperationException {
        width = info.getClass().getField("logicalWidth").getInt(info);
        height = info.getClass().getField("logicalHeight").getInt(info);
        rotation = info.getClass().getField("rotation").getInt(info);
        layerStack = info.getClass().getField("layerStack").getInt(info);
    }

    static synchronized Screen now() throws ReflectiveOperationException {
        if (info == null) {
            displays = Services.get("display", "android.hardware.display.IDisplayManager");
            info = displays.getClass().getMethod("getDisplayInfo", int.class);
        }
        return new Screen(info.invoke(displays, MAIN_DISPLAY));
    }

    boolean same(Screen other) {
        return other != null && width == other.width && height == other.height && rotation == other.rotation;
    }
}
