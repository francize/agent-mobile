package agentmobile;

import java.lang.reflect.Method;

/** Size and direction of the selected display at one moment. */
final class Screen {
    private static Object displays;
    private static Method info;

    final int displayId;
    final int revision;
    final int features;
    final boolean home;
    final int width;
    final int height;
    final int rotation;
    final int layerStack;
    /** Identifies a displayed generation including its target. Set once, by `Input.show`. */
    int turn;

    private Screen(Object info, int[] target) throws ReflectiveOperationException {
        displayId = target[0];
        revision = target[1];
        features = target[3];
        home = target[2] != 0;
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
        int[] target = Desktop.target();
        return new Screen(info.invoke(displays, target[0]), target);
    }

    boolean isLandscape() {
        return width > height;
    }

    /** The status bar and the navigation bar: strips along a whole side. */
    boolean isBar(int left, int top, int right, int bottom) {
        int thin = Math.min(width, height) / 6;
        boolean across = right - left >= width * 3 / 4 && bottom - top <= thin && (top <= 0 || bottom >= height);
        boolean along = bottom - top >= height * 3 / 4 && right - left <= thin && (left <= 0 || right >= width);
        return across || along;
    }

    boolean same(Screen other) {
        return other != null && displayId == other.displayId && revision == other.revision && features == other.features
                && width == other.width && height == other.height && rotation == other.rotation;
    }
}
