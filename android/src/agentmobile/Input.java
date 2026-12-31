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
    private boolean launcherTap;
    private boolean agentTap;
    private float startX, startY;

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
        next.turn = (screen == null ? 1 : (screen.turn + 1) & 0x03FFFF) | next.features
                | (next.displayId != 0 ? 0x400000 : 0) | (next.home ? 0x200000 : 0);
        screen = next;
        return screen;
    }

    /** False: nothing was pressed. */
    synchronized boolean touchDown(int seen, float x, float y) throws ReflectiveOperationException {
        return touchDown(seen, x, y, false);
    }

    synchronized boolean touchDown(int seen, float x, float y, boolean agent) throws ReflectiveOperationException {
        return touchDown(seen, x, y, agent, false);
    }

    synchronized Screen virtualScreen(int seen) throws ReflectiveOperationException {
        if (screen == null || seen != screen.turn || screen.displayId <= 0 || !Screen.now().same(screen))
            return null;
        return screen;
    }

    synchronized boolean touchDown(int seen, float x, float y, boolean agent, boolean outside) throws ReflectiveOperationException {
        return touchDown(seen, x, y, agent, outside, () -> true);
    }

    synchronized boolean touchDown(int seen, float x, float y, boolean agent, boolean outside,
                                   java.util.function.BooleanSupplier permission) throws ReflectiveOperationException {
        // The screen may have turned a moment ago, before the encoder noticed.
        if (screen == null || seen != screen.turn || !Screen.now().same(screen)) return false;
        if (!screen.home && screen.displayId != 0 && (screen.features & 0x040000) != 0) return false;
        if (outside) {
            if (screen.displayId <= 0 || !Desktop.mayAct(screen)) return false;
        } else if (agent && screen.displayId != 0 && !Desktop.canTap(screen, x, y)) return false;
        agentTap = agent;
        cancel();
        downTime = SystemClock.uptimeMillis();
        if (screen.home) {
            startX = x;
            startY = y;
            launcherTap = true;
            return true;
        }
        DraftFocus focus = Desktop.focus(screen);
        if (focus != null && !focus.down(x, y, permission)) {
            downTime = 0;
            return false;
        }
        if (!touch(MotionEvent.ACTION_DOWN, x, y)) {
            if (focus != null) focus.interrupt();
            downTime = 0;
        }
        return downTime != 0;
    }

    synchronized void touchMove(float x, float y) throws ReflectiveOperationException {
        if (!isDown()) return;
        if (screen.home) {
            if (Math.abs(x - startX) > 0.03 || Math.abs(y - startY) > 0.03) launcherTap = false;
        } else touch(MotionEvent.ACTION_MOVE, x, y);
    }

    synchronized void touchUp(float x, float y) throws ReflectiveOperationException {
        if (!isDown()) return;
        if (screen.home) {
            touchMove(x, y);
            if (launcherTap) Desktop.tap(screen, startX, startY, !agentTap && SystemClock.uptimeMillis() - downTime >= 600);
        } else {
            touch(MotionEvent.ACTION_UP, x, y);
            DraftFocus focus = Desktop.focus(screen);
            if (focus != null) focus.up(x, y);
        }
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
        if (screen == null || !screen.home) send(MotionEvent.ACTION_CANCEL);
        Desktop.interrupt();
        downTime = 0;
    }

    /** Ends a gesture that another process began. */
    synchronized void cancelStale() {
        downTime = SystemClock.uptimeMillis();
        cancel();
    }

    synchronized Screen draft(int seen) {
        return screen != null && seen == screen.turn && downTime == 0 && Desktop.focus(screen) != null
                ? screen : null;
    }

    synchronized boolean virtualAction(int seen, String action) throws ReflectiveOperationException {
        return virtualAction(seen, action, () -> true);
    }

    synchronized boolean virtualAction(int seen, String action, java.util.function.BooleanSupplier permission)
            throws ReflectiveOperationException {
        Screen target = virtualScreen(seen);
        if (target == null || downTime != 0 || !Desktop.mayAct(target) || !permission.getAsBoolean()) return false;
        if (action.equals("home")) return target.home || select(seen, action);
        if (action.equals("back")) return !target.home && select(seen, action);
        return Desktop.navigate(target, action);
    }

    synchronized boolean select(int seen, String action) throws ReflectiveOperationException {
        if (screen == null || screen.turn != seen || !Screen.now().same(screen)) return false;
        cancel();
        if (action.equals("back")) {
            if (screen.displayId == 0 || screen.home || (screen.features & 0x040000) != 0) return false;
            DraftFocus focus = Desktop.focus(screen);
            return focus == null ? key(4) : focus.back(() -> key(4));
        }
        return Desktop.command(action);
    }

    synchronized boolean mainInput(int seen) throws ReflectiveOperationException {
        Screen actual = Screen.now();
        if (actual.displayId != 0) return false;
        if (seen == -1) return actual.revision == 0;
        return actual.same(screen) && screen.turn == seen;
    }

    synchronized boolean physical() throws ReflectiveOperationException {
        return Screen.now().displayId == 0;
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
            if (screen != null && screen.displayId != 0) {
                InputEvent.class.getMethod("setDisplayId", int.class).invoke(event, screen.displayId);
                if ((int) InputEvent.class.getMethod("getDisplayId").invoke(event) != screen.displayId) return false;
            }
            if ((boolean) inject.invoke(manager, event, ASYNC)) return true;
            Log.w(Agent.TAG, "input refused");
        } catch (ReflectiveOperationException e) {
            Log.w(Agent.TAG, "input", e);
        }
        return false;
    }
}
