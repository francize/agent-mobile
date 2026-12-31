package agentmobile;

import android.app.ActivityManager.RunningTaskInfo;
import android.os.Binder;
import android.os.Parcel;
import android.os.SystemClock;
import android.view.InputDevice;
import android.view.InputEvent;
import android.view.MotionEvent;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.function.BooleanSupplier;

/** A lease belongs to one display, task pair, gesture and connection. No retry after a tap. */
final class DraftFocus {
    private final DraftDevice device;
    private final int id, uid;
    private final Object tasks;
    private volatile long cancel;
    private final java.util.concurrent.ScheduledExecutorService check =
            java.util.concurrent.Executors.newSingleThreadScheduledExecutor();
    private volatile long lease;
    private volatile String mainIme;
    private int gesture = -1;
    private volatile long fieldAt;
    private float x, y;
    private int task;
    private volatile DraftView view;
    private volatile DraftView confirmed;
    private volatile Pending pending;
    private volatile long tappedHeader;

    void observe(android.media.Image frame) {
        DraftView next = null;
        if (frame.getWidth() == 900 && frame.getHeight() == 1600) {
            android.media.Image.Plane plane = frame.getPlanes()[0];
            if (plane.getPixelStride() == 4) next = new DraftView(plane.getBuffer(), plane.getRowStride());
        }
        view = next;
        Pending active = pending;
        if (active != null && !active.matches(next)) active.changed = true;
        DraftView proof = confirmed;
        if (proof != null && !proof.sameTarget(next, 1)) confirmed = null;
        if (next == null || tappedHeader != next.title) fieldAt = 0;
    }

    // Created on the reader thread before dispatch so revoke cannot be missed at worker startup.
    final class Pending {
        final long generation = cancel;
        final long began = now();
        final DraftView before = view;
        final BooleanSupplier current;
        final Runnable waiting;
        final int main, side;
        final float row;
        final boolean send;
        volatile boolean changed;

        Pending(float px, float py, BooleanSupplier current, Runnable waiting) throws Exception {
            this.waiting = waiting;
            this.current = current;
            row = py;
            main = top(0).taskId;
            side = top(id).taskId;
            send = px >= .81f && py >= .91f;
        }

        boolean matches(DraftView next) {
            return before != null && before.sameTarget(next, row);
        }

        boolean valid() {
            try {
                return generation == cancel && current.getAsBoolean() && verified()
                        && top(0).taskId == main && top(id).taskId == side && generation == cancel;
            } catch (Exception unavailable) { return false; }
        }

        boolean ready() {
            DraftView proof = confirmed;
            return !changed && matches(view) && (!send || (before.send && proof != null
                    && proof.sameTarget(before, 1))) && valid() && !changed;
        }

        boolean awaitIdle(boolean local) throws Exception {
            IdleWindow window = new IdleWindow(began, local ? 8000 : IdleWindow.AGENT_MS);
            pending = this;
            try {
                while (!window.expired(now()) && ready()) {
                    boolean idle = settled(window.since(now())) && Desktop.keyboardIdle();
                    if (window.ready(now(), idle)) return ready() && !window.expired(now());
                    if (!idle && !local && window.notifyBusy())
                        waiting.run();
                    SystemClock.sleep(90);
                }
                return false;
            } finally { pending = null; }
        }
    }

    private volatile boolean writing;

    DraftFocus(DraftDevice device, int id, int uid) throws Exception {
        this.device = device;
        this.id = id;
        this.uid = uid;
        tasks = Services.get("activity_task", "android.app.IActivityTaskManager");
    }

    private static long now() { return SystemClock.uptimeMillis(); }

    private RunningTaskInfo top(int display) throws Exception {
        for (Object item : (List<?>) Services.method(tasks, "getTasks").invoke(tasks, 256, false, false, -1)) {
            RunningTaskInfo t = (RunningTaskInfo) item;
            if (t.getClass().getField("displayId").getInt(t) == display && t.isRunning && t.topActivity != null)
                return t;
        }
        throw new IllegalStateException();
    }

    boolean verified() {
        try {
            android.content.ComponentName name = top(id).topActivity;
            return DraftDevice.WECHAT.equals(name.getPackageName())
                    && "com.tencent.mm.ui.LauncherUI".equals(name.getClassName());
        } catch (Exception e) { return false; }
    }

    private void restore(int main) {
        if (main < 0) return;
        long serial = ++lease;
        String previous = mainIme;
        returnFocus(main);
        // A child activity can take focus again after the original tap ends.
        // Never bring a previous task to the front or override a newer gesture.
        for (int delay : new int[]{150, 550, 1100}) {
            check.schedule(() -> {
                try {
                    if (serial == lease && quiet(id, Long.MAX_VALUE) && serial == lease)
                        returnFocus(main);
                    if (serial == lease) device.restoreIme(previous, () -> {
                        try { return top(0).taskId == main && quiet(0, Long.MAX_VALUE) && serial == lease; }
                        catch (Exception unavailable) { return false; }
                    });
                } catch (Exception ignored) { /* Fail closed on unknown system state. */ }
            }, delay, TimeUnit.MILLISECONDS);
        }
    }

    private void returnFocus(int main) {
        try {
            if (main >= 0 && top(0).taskId == main)
                tasks.getClass().getMethod("setFocusedTask", int.class).invoke(tasks, main);
        } catch (Exception ignored) { android.util.Log.w(Agent.TAG, "cannot restore focus"); }
    }

    private static boolean quiet(int display, long since) throws Exception {
        Process p = new ProcessBuilder("sh", "-c", "dumpsys -t 1 input | grep -E 'FocusedDisplayId:|"
                + "(MotionEvent|KeyEvent)\\(.*eventTime=.*displayId=(0|-1),' | cut -c1-135").start();
        try {
            if (!p.waitFor(400, TimeUnit.MILLISECONDS) || p.exitValue() != 0) return false;
            BufferedReader in = new BufferedReader(new InputStreamReader(p.getInputStream()));
            boolean focused = false;
            for (String row; (row = in.readLine()) != null;) {
                if (row.trim().equals("FocusedDisplayId: " + display)) focused = true;
                int pos = row.indexOf("eventTime=");
                if (pos != -1 && Long.parseLong(row.substring(pos + 10, row.indexOf(',', pos))) / 1000000 >= since)
                    return false;
            }
            return focused;
        } finally { p.destroy(); }
    }

    /** Quiet, and the main screen has the focus. WeChat can take it long after a tap. When nobody
        uses the main screen, that is no reason to wait: the focus goes back first. */
    private boolean settled(long since) throws Exception {
        if (quiet(0, since)) return true;
        if (writing && pending == null || !quiet(id, now() - IdleWindow.QUIET_MS)) return false;
        returnFocus(top(0).taskId);
        for (long end = now() + 300; now() < end; SystemClock.sleep(30))
            if (quiet(0, since)) return true;
        return false;
    }

    int beforeLaunch() throws Exception {
        if (!settled(now() - 750) || !Desktop.keyboardIdle()) return -1;
        mainIme = device.mainIme();
        lease++;
        return top(0).taskId;
    }

    void launched(int main) { restore(main); }

    boolean back(java.util.function.BooleanSupplier action) {
        try {
            int main = beforeLaunch();
            if (main < 0) return false;
            try { return action.getAsBoolean(); }
            finally { restore(main); }
        } catch (Exception unavailable) { return false; }
    }

    boolean down(float px, float py, BooleanSupplier permission) {
        try {
            String keyboard = device.mainIme();
            if (writing || !settled(now() - 100) || !Desktop.keyboardIdle()
                    || !permission.getAsBoolean()) return false;
            interrupt();
            lease++;
            mainIme = keyboard;
            task = top(id).taskId;
            gesture = top(0).taskId;
            DraftView latest = view;
            tappedHeader = latest == null ? 0 : latest.title;
            x = px;
            y = py;
            return true;
        } catch (Exception unavailable) { return false; }
    }

    void up(float px, float py) {
        int main = gesture;
        gesture = -1;
        if (main < 0) return;
        restore(main);
        if (Math.abs(px - x) < .02 && Math.abs(py - y) < .02 && x > .16 && x < .65 && y > .93 && y < .98 && verified())
            fieldAt = now();
    }

    void interrupt() {
        cancel++;
        confirmed = null;
        fieldAt = 0;
        int main = gesture;
        gesture = -1;
        if (main >= 0) restore(main);
    }

    private void notice(String zh, String en) throws Exception {
        Object n = Services.get("notification", "android.app.INotificationManager");
        String text = "zh".equals(java.util.Locale.getDefault().getLanguage())
                ? zh : en;
        Object result = Services.method(n, "enqueueTextToast").invoke(n, "com.android.shell", new Binder(),
                text, 0, true, 0, null);
        if (Boolean.FALSE.equals(result)) throw new IllegalStateException();
    }

    private void tap(float px, float py) throws Exception {
        Object manager = Services.get("input", "android.hardware.input.IInputManager");
        long start = now();
        for (int action = 0; action <= 1; action++) {
            MotionEvent e = MotionEvent.obtain(start, now(), action, px * 899, py * 1599, 0);
            try {
                e.setSource(InputDevice.SOURCE_TOUCHSCREEN);
                InputEvent.class.getMethod("setDisplayId", int.class).invoke(e, id);
                if ((int) InputEvent.class.getMethod("getDisplayId").invoke(e) != id
                        || !(boolean) manager.getClass().getMethod("injectInputEvent", InputEvent.class, int.class)
                            .invoke(manager, e, 2)) throw new IllegalStateException();
            } finally { e.recycle(); }
        }
    }

    private final class Ticket extends Binder {
        final BooleanSupplier valid;
        final String text;
        final AtomicBoolean claimed = new AtomicBoolean();
        final CountDownLatch done = new CountDownLatch(1);
        volatile long until;
        volatile boolean verified;
        Ticket(String text, BooleanSupplier valid) { this.text = text; this.valid = valid; }

        @Override protected boolean onTransact(int code, Parcel data, Parcel reply, int flags) {
            if (Binder.getCallingUid() != uid) return false;
            if (code == 2) {
                verified = claimed.get() && data.readInt() == 1;
                done.countDown();
                return true;
            }
            if (code != 1 || reply == null || !claimed.compareAndSet(false, true)) return false;
            long identity = Binder.clearCallingIdentity();
            try {
                if (now() >= until || !valid.getAsBoolean() || now() >= until) return false;
                reply.writeString(text);
                reply.writeLong(Math.min(until, now() + 80));
                return true;
            } finally { Binder.restoreCallingIdentity(identity); }
        }
    }

    boolean write(String text, boolean local, Pending request) {
        long field = fieldAt;
        fieldAt = 0;
        confirmed = null;
        if (request.before == null || request.before.send || tappedHeader == 0 || tappedHeader != request.before.title
                || task != request.side || field == 0 || request.began - field > 30000 || text.isEmpty() || text.length() > 256
                || text.codePoints().anyMatch(Character::isISOControl)) return false;
        writing = true;
        try {
            device.wake();
            if (!request.awaitIdle(local)) return false;
            long start = now();
            notice("虚拟屏正在输入，请稍候", "Typing on the virtual screen. Please wait.");
            SystemClock.sleep(260);
            Ticket ticket = new Ticket(text, () -> {
                try { return quiet(id, start) && request.ready(); }
                catch (Exception e) { return false; }
            });
            String keyboard = device.mainIme();
            device.prepare(ticket, id);
            if (!Desktop.keyboardIdle() || !quiet(0, start) || !request.ready() || now() - start > 700) {
                android.util.Log.w(Agent.TAG, "draft not begun after " + (now() - start) + " ms");
                return false;
            }
            lease++;
            mainIme = keyboard;
            ticket.until = now() + 650;
            try {
                tap(x, y);
                while (now() < ticket.until && request.generation == cancel) {
                    if (ticket.done.await(18, TimeUnit.MILLISECONDS)) {
                        if (!ticket.verified || !request.valid()) return false;
                        break;
                    }
                    if (!quiet(id, start) || !request.valid()) return false;
                }
            } finally {
                ticket.until = 0;
                restore(request.main);
            }
            if (!ticket.verified || !request.valid()) return false;
            // Bind a future send to the rendered, read-back draft. Never synthesize a click.
            long end = now() + 550;
            DraftView rendered = null;
            long stable = 0;
            while (now() < end && request.generation == cancel) {
                DraftView latest = view;
                if (latest == null || latest.title != tappedHeader) return false;
                if (rendered == null || !rendered.sameTarget(latest, 1)) {
                    rendered = latest;
                    stable = now();
                } else if (latest.send && now() - stable >= 220 && request.valid()) {
                    confirmed = latest;
                    break;
                }
                SystemClock.sleep(25);
            }
            return request.generation == cancel;
        } catch (Exception e) {
            android.util.Log.w(Agent.TAG, "draft stopped: " + e.getClass().getSimpleName());
        } finally { writing = false; }
        return false;
    }
}
