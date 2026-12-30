package agentmobile;

import android.graphics.Rect;
import android.hardware.display.VirtualDisplay;
import android.os.IBinder;
import android.view.Surface;
import java.io.IOException;

/** Renders the selected display or its desktop into one encoder. */
final class Mirror {
    private static final String NAME = "agent-mobile";
    private IBinder token;
    private VirtualDisplay display;

    /** SurfaceControl works up to Android 14. The display service takes over from 14 on. */
    static Mirror open(Surface to, Screen screen, int width, int height) throws IOException {
        Mirror mirror = new Mirror();
        try {
            if (screen.home) Desktop.draw(to, width, height, screen);
            else if (screen.displayId == 0 || android.os.Build.VERSION.SDK_INT < 34) mirror.compose(to, screen, width, height);
            else mirror.copy(to, screen, width, height);
            return mirror;
        } catch (ReflectiveOperationException first) {
            mirror.close();
            if (screen.displayId != 0 && android.os.Build.VERSION.SDK_INT >= 34) throw new IOException("cannot mirror virtual display", first);
            try {
                mirror.copy(to, screen, width, height);
            } catch (ReflectiveOperationException second) {
                second.addSuppressed(first);
                throw new IOException("cannot mirror the display", second);
            }
            return mirror;
        }
    }

    private void copy(Surface to, Screen screen, int width, int height) throws ReflectiveOperationException, IOException {
        display = (VirtualDisplay) Class.forName("android.hardware.display.DisplayManager")
                .getMethod("createVirtualDisplay", String.class, int.class, int.class, int.class, Surface.class)
                .invoke(null, NAME, width, height, screen.displayId, to);
        if (display == null) throw new IOException("no display");
    }

    String path() {
        return token != null ? "SurfaceControl" : "DisplayManager";
    }

    void close() {
        if (display != null) display.release();
        if (token == null) return;
        try {
            surfaceControl("destroyDisplay", new Class<?>[] {IBinder.class}, token);
        } catch (ReflectiveOperationException e) {
            android.util.Log.w(Agent.TAG, "destroyDisplay", e);
        }
        token = null;
    }

    private void compose(Surface to, Screen screen, int width, int height) throws ReflectiveOperationException {
        if (screen.displayId != 0 && screen.layerStack <= 0) throw new IllegalStateException("missing layer stack");
        token = (IBinder) surfaceControl("createDisplay", new Class<?>[] {String.class, boolean.class}, NAME, false);
        Rect all = new Rect(0, 0, screen.width, screen.height);
        Rect video = new Rect(0, 0, width, height);
        surfaceControl("openTransaction", new Class<?>[0]);
        try {
            surfaceControl("setDisplaySurface", new Class<?>[] {IBinder.class, Surface.class}, token, to);
            surfaceControl("setDisplayProjection",
                    new Class<?>[] {IBinder.class, int.class, Rect.class, Rect.class}, token, 0, all, video);
            surfaceControl("setDisplayLayerStack", new Class<?>[] {IBinder.class, int.class}, token, screen.layerStack);
        } finally {
            surfaceControl("closeTransaction", new Class<?>[0]);
        }
    }

    private static Object surfaceControl(String name, Class<?>[] types, Object... args)
            throws ReflectiveOperationException {
        return Class.forName("android.view.SurfaceControl").getMethod(name, types).invoke(null, args);
    }
}
