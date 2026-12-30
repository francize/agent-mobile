package agentmobile;

import android.accessibilityservice.AccessibilityServiceInfo;
import android.app.UiAutomation;
import android.os.Build;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.SystemClock;
import android.util.Log;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.lang.reflect.Constructor;
import java.lang.reflect.InvocationTargetException;
import java.util.Collections;
import java.util.List;

/** The accessibility connection of the system. One program at a time can have it. */
final class Automation {
    private static final int TRIES = 3;
    private static final long AGAIN_MS = 150;
    private static final int CHANGES = AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED
            | AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED | AccessibilityEvent.TYPE_VIEW_SCROLLED
            | AccessibilityEvent.TYPE_VIEW_TEXT_CHANGED | AccessibilityEvent.TYPE_VIEW_SELECTED;
    /** Its clock and its signal bars change without any action. */
    private static final String SYSTEM_UI = "com.android.systemui";

    private final Calm calm;
    private HandlerThread events;
    private UiAutomation link;

    Automation(Calm calm) {
        this.calm = calm;
    }

    /** Topmost first. Connects again when the system side is gone, which nobody tells us, but not after `limit`. */
    List<AccessibilityWindowInfo> windows(long limit) throws Exception {
        for (int i = 1; true; i++) {
            open(limit);
            List<AccessibilityWindowInfo> windows = ask();
            if (!windows.isEmpty()) return windows;
            close();
            if (i == TRIES || SystemClock.uptimeMillis() > limit) throw new TreeError(TreeError.NO_WINDOW);
            SystemClock.sleep(AGAIN_MS);
        }
    }

    private List<AccessibilityWindowInfo> ask() {
        try {
            forget();
            return link.getWindows();
        } catch (IllegalStateException disconnected) {
            return Collections.emptyList();
        }
    }

    /**
     * The system repeats what it has read until an event says that it changed. A control that sends none would look
     * the same for ever, next to others that do.
     */
    private void forget() {
        if (Build.VERSION.SDK_INT >= 34) link.clearCache();
        else link.setServiceInfo(link.getServiceInfo());
    }

    UiAutomation connection(long limit) throws Exception {
        open(limit);
        return link;
    }

    /** null: nothing has the focus. */
    AccessibilityNodeInfo focused(long limit) throws Exception {
        open(limit);
        return link.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
    }

    void open(long limit) throws Exception {
        for (int i = 1; link == null; i++) {
            try {
                connect();
            } catch (InvocationTargetException e) {
                boolean last = i == TRIES || SystemClock.uptimeMillis() > limit;
                if (last) throw isTaken(e) ? new TreeError(TreeError.BUSY) : e;
                SystemClock.sleep(AGAIN_MS);
            }
        }
    }

    /** The system has no type and no code for it, only these words. */
    private static boolean isTaken(InvocationTargetException e) {
        return String.valueOf(e.getCause()).contains("already registered");
    }

    private void connect() throws ReflectiveOperationException {
        Object system = Class.forName("android.app.UiAutomationConnection").getDeclaredConstructor().newInstance();
        events = new HandlerThread("tree-events");
        events.start();
        try {
            UiAutomation next = create(events.getLooper(), system);
            join(next, system);
            link = next;
        } finally {
            if (link == null) events.quitSafely();
        }
        try {
            listen();
        } catch (RuntimeException e) {
            close();
            throw e;
        }
    }

    /** Leaves nothing behind when it fails. */
    private static void join(UiAutomation next, Object system) throws ReflectiveOperationException {
        try {
            // Without this flag the system ends TalkBack and every other service while we are connected.
            UiAutomation.class.getMethod("connect", int.class)
                    .invoke(next, UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        } catch (InvocationTargetException e) {
            quitThread(next);
            letGo(system);
            throw e;
        }
    }

    /** The system may have taken the connection and only been late to say so. We would then find it taken for ever. */
    private static void letGo(Object system) throws ReflectiveOperationException {
        try {
            system.getClass().getMethod("disconnect").invoke(system);
        } catch (InvocationTargetException expected) {
            // It did not take it.
        }
    }

    /** It starts one before it connects, and ends it only after a connection. */
    private static void quitThread(UiAutomation next) throws IllegalAccessException {
        try {
            java.lang.reflect.Field field = UiAutomation.class.getDeclaredField("mRemoteCallbackThread");
            field.setAccessible(true);
            HandlerThread thread = (HandlerThread) field.get(next);
            if (thread != null) thread.quitSafely();
        } catch (NoSuchFieldException e) {
            // Older versions of Android use ours.
        }
    }

    private void listen() {
        AccessibilityServiceInfo info = link.getServiceInfo();
        info.flags |= AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS
                | AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS;
        link.setServiceInfo(info);
        link.setOnAccessibilityEventListener(this::heard);
    }

    private static UiAutomation create(Looper looper, Object system) throws ReflectiveOperationException {
        Constructor<UiAutomation> create = UiAutomation.class.getDeclaredConstructor(
                Looper.class, Class.forName("android.app.IUiAutomationConnection"));
        create.setAccessible(true);
        return create.newInstance(looper, system);
    }

    private void heard(AccessibilityEvent event) {
        if ((event.getEventType() & CHANGES) == 0) return;
        if (SYSTEM_UI.equals(String.valueOf(event.getPackageName()))) return;
        calm.changed(SystemClock.uptimeMillis());
    }

    /** Other programs can connect from then on. */
    void close() {
        UiAutomation old = link;
        link = null;
        if (old == null) return;
        // Letting go puts back the rotation that was there on connecting. The user may have changed it since.
        Rotation rotation = rotation();
        try {
            UiAutomation.class.getMethod("disconnect").invoke(old);
            if (rotation != null) rotation.restore();
        } catch (ReflectiveOperationException e) {
            Log.w(Agent.TAG, "disconnect", e);
        }
        events.quitSafely();
    }

    private static Rotation rotation() {
        try {
            return Rotation.now();
        } catch (Exception e) {
            Log.w(Agent.TAG, "rotation", e);
            return null;
        }
    }
}
