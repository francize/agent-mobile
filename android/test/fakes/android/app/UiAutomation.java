package android.app;

import android.accessibilityservice.AccessibilityServiceInfo;
import android.os.Build;
import android.os.HandlerThread;
import android.os.Looper;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

public class UiAutomation {
    public static final int FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES = 1;
    public static final List<AccessibilityWindowInfo> windows = new ArrayList<>();
    public static AccessibilityNodeInfo focus;
    public static OnAccessibilityEventListener listener;
    /** Changes when what was read before is forgotten. Until then the system repeats it. */
    public static int memory;
    private final UiAutomationConnection connection;
    /** The same name as in the system. */
    private HandlerThread mRemoteCallbackThread;

    public interface OnAccessibilityEventListener {
        void onAccessibilityEvent(AccessibilityEvent event);
    }

    public UiAutomation(Looper looper, IUiAutomationConnection connection) {
        this.connection = (UiAutomationConnection) connection;
    }

    /** Starts a thread first, and forgets it when there is no connection. */
    public void connect(int flags) {
        mRemoteCallbackThread = new HandlerThread("UiAutomation");
        mRemoteCallbackThread.start();
        connection.connect(flags);
    }

    public void disconnect() {
        try {
            connection.disconnect();
        } finally {
            mRemoteCallbackThread.quit();
        }
    }

    public AccessibilityServiceInfo getServiceInfo() {
        return new AccessibilityServiceInfo();
    }

    public void setServiceInfo(AccessibilityServiceInfo info) {
        memory++;
    }

    /** Since Android 14. */
    public boolean clearCache() {
        if (Build.VERSION.SDK_INT < 34) throw new NoSuchMethodError("clearCache");
        memory++;
        return true;
    }

    public void setOnAccessibilityEventListener(OnAccessibilityEventListener next) {
        listener = next;
    }

    /** Nothing, when the system side is gone. */
    public List<AccessibilityWindowInfo> getWindows() {
        return UiAutomationConnection.current == connection ? new ArrayList<>(windows) : Collections.emptyList();
    }

    public AccessibilityNodeInfo findFocus(int kind) {
        return focus;
    }
}
