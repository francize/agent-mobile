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
    private int gesture = -1;
    private volatile long fieldAt;
    private float x, y;
    private int task;
    private volatile long header;
    private long tappedHeader;

    // The activity and field IDs are shared by all chats. Invalidate the pending tap
    // when the title strip changes, without retaining the image or its text.
    void observe(android.media.Image frame) {
        if (frame.getWidth() != 900 || frame.getHeight() != 1600) { header = 0; return; }
        android.media.Image.Plane plane = frame.getPlanes()[0];
        java.nio.ByteBuffer data = plane.getBuffer();
        if (plane.getPixelStride() != 4) { header = 0; return; }
        long value = 1;
        boolean contrast = false;
        int first = data.getInt(24 * plane.getRowStride() + 124 * 4);
        for (int row = 24; row < 100; row += 3) {
            for (int column = 124; column < 776; column += 3) {
                int pixel = data.getInt(row * plane.getRowStride() + column * 4);
                if (pixel != first) contrast = true;
                value = value * 31 + pixel;
            }
        }
        header = contrast ? value : 0;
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
        returnFocus(main);
        // A child activity can take focus again after the original tap ends.
        // Never bring a previous task to the front or override a newer gesture.
        for (int delay : new int[]{150, 550, 1100}) {
            check.schedule(() -> {
                try {
                    if (serial == lease && quiet(id, Long.MAX_VALUE) && serial == lease)
                        returnFocus(main);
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

    int beforeLaunch() throws Exception {
        return Desktop.keyboardIdle() && quiet(0, now() - 750) ? top(0).taskId : -1;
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

    boolean down(float px, float py) {
        interrupt();
        try {
            if (writing || !verified() || !Desktop.keyboardIdle() || !quiet(0, now() - 100)) return false;
            lease++;
            task = top(id).taskId;
            gesture = top(0).taskId;
            tappedHeader = header;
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
        if (Math.abs(px - x) < .02 && Math.abs(py - y) < .02 && x > .16 && x < .65 && y > .93 && y < .98)
            fieldAt = now();
    }

    void interrupt() {
        cancel++;
        fieldAt = 0;
        int main = gesture;
        gesture = -1;
        if (main >= 0) restore(main);
    }

    private void notice() throws Exception {
        Object n = Services.get("notification", "android.app.INotificationManager");
        String text = "zh".equals(java.util.Locale.getDefault().getLanguage())
                ? "虚拟屏正在输入，请稍候" : "Typing on the virtual screen. Please wait.";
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

    boolean write(String text, boolean waitForIdle, BooleanSupplier current) {
        long began = now(), generation = cancel, field = fieldAt;
        fieldAt = 0;
        if (tappedHeader == 0 || tappedHeader != header || field == 0 || began - field > 30000 || text.isEmpty() || text.length() > 256
                || text.codePoints().anyMatch(Character::isISOControl)) return false;
        writing = true;
        try {
            int main = top(0).taskId, side = task;
            BooleanSupplier valid = () -> {
                try {
                    return generation == cancel && tappedHeader == header && current.getAsBoolean() && verified()
                            && top(0).taskId == main && top(id).taskId == side;
                } catch (Exception e) { return false; }
            };
            long idle = 0;
            long wait = waitForIdle ? 8000 : 2150;
            while (true) {
                if (now() - began > wait || !valid.getAsBoolean()) return false;
                if (!Desktop.keyboardIdle() || !quiet(0, idle == 0 ? now() - 120 : idle)) {
                    if (idle != 0) return false;
                }
                else if (idle == 0) idle = now();
                else if (now() - idle >= 750) break;
                SystemClock.sleep(90);
            }
            long start = now();
            notice();
            SystemClock.sleep(260);
            Ticket ticket = new Ticket(text, () -> {
                try { return quiet(id, start) && valid.getAsBoolean(); }
                catch (Exception e) { return false; }
            });
            device.prepare(ticket, id);
            if (!Desktop.keyboardIdle() || !quiet(0, start) || !valid.getAsBoolean() || now() - began > wait + 700)
                return false;
            lease++;
            ticket.until = now() + 650;
            try {
                tap(x, y);
                while (now() < ticket.until && generation == cancel) {
                    if (ticket.done.await(18, TimeUnit.MILLISECONDS)) return ticket.verified;
                    if (!quiet(id, start) || !valid.getAsBoolean()) break;
                }
            } finally {
                ticket.until = 0;
                restore(main);
            }
        } catch (Exception e) {
            android.util.Log.w(Agent.TAG, "draft stopped: " + e.getClass().getSimpleName());
        } finally { writing = false; }
        return false;
    }
}
