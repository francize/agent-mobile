package agentmobile;

import android.os.SystemClock;
import android.util.Log;
import android.view.InputDevice;
import android.view.InputEvent;
import android.view.KeyCharacterMap;
import android.view.KeyEvent;
import android.view.MotionEvent;
import java.lang.reflect.Method;

/** One finger and the keys. A finger that is down belongs to the picture it was put on. */
final class Input {
    private static final int ASYNC = 0;

    private final Object manager;
    private final Method inject;
    private final MotionEvent.PointerProperties[] finger = {new MotionEvent.PointerProperties()};
    private final MotionEvent.PointerCoords[] point = {new MotionEvent.PointerCoords()};
    private Screen screen;
    /** 0: no finger is down. */
    private long downTime;

    Input() throws ReflectiveOperationException {
        manager = Services.get("input", "android.hardware.input.IInputManager");
        inject = manager.getClass().getMethod("injectInputEvent", InputEvent.class, int.class);
        finger[0].id = 0; // it starts as -1, which the system refuses
        finger[0].toolType = MotionEvent.TOOL_TYPE_FINGER;
        point[0].pressure = 1;
        point[0].size = 1;
    }

    /**
     * The screen that a new picture is about to show. Both encoders ask here, so they agree on its turn.
     * Once the phone has turned, touches aimed at an older picture are refused.
     */
    synchronized Screen show() throws ReflectiveOperationException {
        Screen next = Screen.now();
        if (next.same(screen)) return screen;
        cancel();
        next.turn = screen == null ? 1 : (screen.turn + 1) & 0xFFFFFF;
        screen = next;
        return screen;
    }

    /** False: nothing was pressed. */
    synchronized boolean touchDown(int seen, float x, float y) throws ReflectiveOperationException {
        // The screen may have turned a moment ago, before the encoder noticed.
        if (screen == null || seen != screen.turn || !Screen.now().same(screen)) return false;
        cancel();
        downTime = SystemClock.uptimeMillis();
        if (!touch(MotionEvent.ACTION_DOWN, x, y)) downTime = 0;
        return downTime != 0;
    }

    synchronized void touchMove(float x, float y) throws ReflectiveOperationException {
        if (isDown()) touch(MotionEvent.ACTION_MOVE, x, y);
    }

    synchronized void touchUp(float x, float y) throws ReflectiveOperationException {
        if (!isDown()) return;
        touch(MotionEvent.ACTION_UP, x, y);
        downTime = 0;
    }

    /** Not any more when the screen has turned under the finger. */
    private boolean isDown() throws ReflectiveOperationException {
        if (downTime != 0 && !Screen.now().same(screen)) cancel();
        return downTime != 0;
    }

    /** Ends the gesture without a tap. */
    synchronized void cancel() {
        if (downTime == 0) return;
        send(MotionEvent.ACTION_CANCEL);
        downTime = 0;
    }

    /** Ends a gesture that another process began. */
    synchronized void cancelStale() {
        downTime = SystemClock.uptimeMillis();
        cancel();
    }

    /** Press and release. */
    synchronized boolean key(int code) {
        long now = SystemClock.uptimeMillis();
        return key(KeyEvent.ACTION_DOWN, now, code) & key(KeyEvent.ACTION_UP, now, code);
    }

    private boolean key(int action, long now, int code) {
        return send(new KeyEvent(now, now, action, code, 0, 0, KeyCharacterMap.VIRTUAL_KEYBOARD, 0, 0,
                InputDevice.SOURCE_KEYBOARD));
    }

    private boolean touch(int action, float x, float y) {
        point[0].x = clamp(x) * (screen.width - 1);
        point[0].y = clamp(y) * (screen.height - 1);
        return send(action);
    }

    private static float clamp(float part) {
        return Math.max(0, Math.min(1, part));
    }

    private boolean send(int action) {
        MotionEvent event = MotionEvent.obtain(downTime, SystemClock.uptimeMillis(), action, 1, finger, point,
                0, 0, 1, 1, 0, 0, InputDevice.SOURCE_TOUCHSCREEN, 0);
        boolean sent = send(event);
        event.recycle();
        return sent;
    }

    private boolean send(InputEvent event) {
        try {
            if ((boolean) inject.invoke(manager, event, ASYNC)) return true;
            Log.w(Agent.TAG, "input refused");
        } catch (ReflectiveOperationException e) {
            Log.w(Agent.TAG, "input", e);
        }
        return false;
    }
}
