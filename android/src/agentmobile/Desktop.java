package agentmobile;

import android.app.ActivityManager.RunningTaskInfo;
import android.app.KeyguardManager;
import android.content.AttributionSource;
import android.content.Context;
import android.content.ContextWrapper;
import android.content.Intent;
import android.content.pm.ResolveInfo;
import android.graphics.Canvas;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Shader;
import android.graphics.drawable.Drawable;
import android.hardware.display.DisplayManager;
import android.hardware.display.VirtualDisplay;
import android.media.ImageReader;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import android.view.Display;
import android.view.Surface;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.TimeUnit;

/** One display per connection. The two encoders use the same launcher and hit map. */
final class Desktop {
    private static final int WIDTH = 900, HEIGHT = 1600, PAGE = 24;
    private static final int[][] COLORS = {{0xff16415a, 0xff317e82}, {0xff292340, 0xff81536d},
            {0xff191f2b, 0xff364150}};
    private static Desktop instance;
    private static int revision;
    private static boolean selected;
    private final Context context;
    private final ImageReader sink;
    private final VirtualDisplay normal;
    private VirtualDisplay display;
    private volatile DraftDevice draft;
    private int id;
    private final boolean isolated, touchable;
    private boolean wrote;
    private final List<ResolveInfo> apps;
    private final List<ResolveInfo> visible = new ArrayList<>();
    private final List<ResolveInfo> pinned = new ArrayList<>();
    private ResolveInfo conflict;
    private String filter = "";
    private String active = "";
    private long checked;
    private android.graphics.Bitmap background;
    private int paintedRevision = -1;
    private long paintedMinute;
    private static final String CALCULATOR = "com.coloros.calculator";
    private boolean home = true;
    private int page, theme;
    private String notice = "";
    private final boolean zh = Locale.getDefault().getLanguage().equals("zh");

    private static Context shell() throws Exception {
        Class<?> type = Class.forName("android.app.ActivityThread");
        Object thread = type.getMethod("systemMain").invoke(null);
        Context base = (Context) type.getMethod("getSystemContext").invoke(thread);
        Context pkg = base.createPackageContext("com.android.shell", 0);
        if (Build.VERSION.SDK_INT < 31) return pkg;
        return attributed(pkg);
    }

    // Keep references to AttributionSource out of the pre-S path.
    private static Context attributed(Context pkg) {
        return new ContextWrapper(pkg) {
            @Override public Context getApplicationContext() { return this; }
            @Override public String getOpPackageName() { return "com.android.shell"; }
            @Override public AttributionSource getAttributionSource() {
                return new AttributionSource.Builder(android.os.Process.myUid()).setPackageName(getOpPackageName()).build();
            }
        };
    }

    private static int flag(Class<?> type, String field) throws ReflectiveOperationException {
        return type.getField(field).getInt(null);
    }

    private static int optionalFlag(Class<?> type, String name) {
        try { return flag(type, name); } catch (ReflectiveOperationException | SecurityException e) { return 0; }
    }

    private static boolean canTargetInput() {
        if (Build.VERSION.SDK_INT < 29) return false;
        try {
            android.view.InputEvent.class.getMethod("setDisplayId", int.class);
            android.view.InputEvent.class.getMethod("getDisplayId");
            return true;
        } catch (ReflectiveOperationException | SecurityException unsupported) { return false; }
    }

    private static boolean protectFocus(Display target) {
        try {
            int required = flag(Display.class, "FLAG_OWN_FOCUS") | flag(Display.class, "FLAG_STEAL_TOP_FOCUS_DISABLED");
            if ((target.getFlags() & required) != required) return false;
            Object wm = Services.get("window", "android.view.IWindowManager");
            int hide = flag(android.view.WindowManager.class, "DISPLAY_IME_POLICY_HIDE");
            Services.method(wm, "setDisplayImePolicy").invoke(wm, target.getDisplayId(), hide);
            return (int) Services.method(wm, "getDisplayImePolicy").invoke(wm, target.getDisplayId()) == hide;
        } catch (Exception unsupported) { return false; }
    }

    private Desktop() throws Exception {
        int focus = optionalFlag(DisplayManager.class, "VIRTUAL_DISPLAY_FLAG_OWN_FOCUS");
        if (focus != 0) focus |= optionalFlag(DisplayManager.class, "VIRTUAL_DISPLAY_FLAG_STEAL_TOP_FOCUS_DISABLED");
        context = shell();
        if (Build.VERSION.SDK_INT >= 31) {
            try {
                android.graphics.Typeface.class.getMethod("setSystemFontMap", Class.forName("android.os.SharedMemory"))
                        .invoke(null, new Object[]{null});
            } catch (NoSuchMethodException ignored) { /* Older releases initialize fonts at boot. */ }
        }
        if (!unlocked()) throw new IllegalStateException("locked");
        DisplayManager manager = DisplayManager.class.getConstructor(Context.class).newInstance(context);
        sink = ImageReader.newInstance(WIDTH, HEIGHT, PixelFormat.RGBA_8888, 3);
        sink.setOnImageAvailableListener(reader -> {
            try (android.media.Image image = reader.acquireLatestImage()) {
                if (image != null && draft != null) draft.focus.observe(image);
            }
        }, new Handler(Looper.getMainLooper()));
        // Own content, trusted input, no migration of tasks to display zero on release.
        int base = DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC | DisplayManager.VIRTUAL_DISPLAY_FLAG_PRESENTATION
                | DisplayManager.VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY
                | optionalFlag(DisplayManager.class, "VIRTUAL_DISPLAY_FLAG_DESTROY_CONTENT_ON_REMOVAL")
                | optionalFlag(DisplayManager.class, "VIRTUAL_DISPLAY_FLAG_SUPPORTS_TOUCH")
                | optionalFlag(DisplayManager.class, "VIRTUAL_DISPLAY_FLAG_ROTATES_WITH_CONTENT");
        int trusted = optionalFlag(DisplayManager.class, "VIRTUAL_DISPLAY_FLAG_TRUSTED");
        VirtualDisplay created;
        try {
            created = manager.createVirtualDisplay("AgentMobile Desktop", WIDTH, HEIGHT, 320,
                    sink.getSurface(), base | trusted | focus);
        } catch (SecurityException | IllegalArgumentException denied) {
            created = manager.createVirtualDisplay("AgentMobile Desktop", WIDTH, HEIGHT, 320, sink.getSurface(), base);
        }
        normal = display = created;
        if (display == null) throw new IllegalStateException("no display");
        Display target = display.getDisplay();
        id = target.getDisplayId();
        if (id <= 0) throw new IllegalStateException("not a secondary display");
        touchable = canTargetInput();
        isolated = touchable && protectFocus(target);
        apps = new ArrayList<>(context.getPackageManager().queryIntentActivities(launcher(), 0));
        apps.sort(new ResolveInfo.DisplayNameComparator(context.getPackageManager()));
        visible.addAll(apps);
    }

    private static Intent launcher() {
        return new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER);
    }

    private boolean unlocked() {
        return context.getSystemService(PowerManager.class).isInteractive()
                && !context.getSystemService(KeyguardManager.class).isKeyguardLocked();
    }

    private String foreground() throws Exception {
        for (Task task : tasks()) if (task.display == id && task.top != null) return task.top;
        return "";
    }

    private void checkTask() {
        long now = android.os.SystemClock.uptimeMillis();
        if (home || now - checked < 200) return;
        checked = now;
        try {
            String current = foreground();
            if (current.equals(active)) return;
            if (borrowing()) draft.focus.interrupt();
            wrote = false;
            active = current;
            if (current.isEmpty()) home = true;
            revision++;
        } catch (Exception e) {
            throw new IllegalStateException("cannot verify task");
        }
    }

    static synchronized int[] target() {
        if (instance != null && (!instance.unlocked() || !instance.display.getDisplay().isValid()))
            throw new IllegalStateException("display unavailable");
        if (selected) instance.checkTask();
        int features = !selected && instance != null ? 0x040000 : 0;
        if (selected && instance.home && instance.conflict != null) features = 0x080000;
        if (selected) {
            if (!instance.isolated) features |= 0x800000;
            if (!instance.touchable) features |= 0x040000;
            if (!instance.home && instance.wrote) features |= 0x080000;
            if (instance.borrowing()) {
                features |= 0x800000;
                if (instance.draft.focus.verified()) features |= DraftDevice.MODE;
            } else if (instance.isolated && !instance.home && CALCULATOR.equals(instance.active)) features |= 0x100000;
        }
        return new int[] {selected ? instance.id : 0, revision, selected && instance.home ? 1 : 0, features};
    }

    private boolean borrowing() {
        return draft != null && display == draft.display && !home;
    }

    static synchronized DraftFocus focus(Screen screen) {
        return selected && instance.borrowing() && screen.revision == revision && screen.displayId == instance.id
                ? instance.draft.focus : null;
    }

    static synchronized boolean current(Screen screen) {
        return focus(screen) != null && instance.unlocked() && instance.display.getDisplay().isValid();
    }

    static synchronized void interrupt() {
        if (instance != null && instance.draft != null) instance.draft.focus.interrupt();
    }

    static synchronized void written(Screen screen, boolean result) {
        if (focus(screen) != null) {
            instance.wrote = result;
            revision++;
        }
    }

    static synchronized boolean command(String action) {
        try {
            if (action.equals("virtual")) {
                if (instance == null) {
                    if (Looper.myLooper() == Looper.getMainLooper()) instance = new Desktop();
                    else {
                        java.util.concurrent.FutureTask<Desktop> start = new java.util.concurrent.FutureTask<>(Desktop::new);
                        new Handler(Looper.getMainLooper()).post(start);
                        instance = start.get(6, TimeUnit.SECONDS);
                    }
                }
                selected = true;
            } else if (action.equals("main")) {
                selected = false;
            } else if (selected && !instance.home && action.startsWith("write:")) {
                instance.wrote = instance.write(action.substring(6));
            } else if (selected && action.equals("home")) {
                instance.wrote = false;
                instance.home = true;
                instance.conflict = null;
                instance.display.setSurface(null);
                instance.notice = "";
            } else if (selected && instance.home && action.startsWith("find:")) {
                instance.filter = action.substring(5).trim().toLowerCase(Locale.ROOT);
                instance.arrange();
            } else if (selected && instance.home && action.equals("move") && instance.conflict != null) {
                ResolveInfo app = instance.conflict;
                instance.conflict = null;
                if (keyboardIdle()) instance.launch(app, true);
                else instance.notice = instance.zh ? "请先在手机上结束输入" : "Finish typing on the phone first";
            } else if (selected && instance.home && (action.equals("next") || action.equals("previous"))) {
                instance.page = Math.floorMod(instance.page + (action.equals("next") ? 1 : -1), instance.pages());
                instance.conflict = null;
                instance.notice = "";
            } else if (selected && instance.home && action.equals("wallpaper")) {
                instance.theme = (instance.theme + 1) % COLORS.length;
            } else return false;
            revision++;
            return true;
        } catch (Exception e) {
            android.util.Log.w(Agent.TAG, "virtual display unavailable: " + e.getClass().getSimpleName());
            Agent.quit("virtual display unavailable", null);
            return false;
        }
    }

    static synchronized void draw(Surface surface, int width, int height, Screen screen) {
        if (!selected || !instance.home || screen.revision != revision) return;
        Canvas canvas = surface.lockHardwareCanvas();
        try {
            Desktop d = instance;
            long minute = System.currentTimeMillis() / 60000;
            if (d.background == null)
                d.background = android.graphics.Bitmap.createBitmap(WIDTH, HEIGHT, android.graphics.Bitmap.Config.ARGB_8888);
            if (d.paintedRevision != revision || minute != d.paintedMinute) {
                d.paint(new Canvas(d.background));
                d.paintedMinute = minute;
                d.paintedRevision = revision;
            }
            canvas.scale(width / (float) WIDTH, height / (float) HEIGHT);
            canvas.drawBitmap(d.background, 0, 0, null);
        } finally {
            surface.unlockCanvasAndPost(canvas);
        }
    }

    private void arrange() {
        visible.clear();
        page = 0;
        notice = "";
        conflict = null;
        if (filter.isEmpty()) visible.addAll(pinned);
        for (ResolveInfo app : apps) {
            if (filter.isEmpty() && pinned.contains(app)) continue;
            if (filter.isEmpty() || app.loadLabel(context.getPackageManager()).toString()
                    .toLowerCase(Locale.ROOT).contains(filter)) visible.add(app);
        }
        if (visible.isEmpty()) notice = zh ? "没有匹配的应用" : "No matching apps";
    }

    private int pages() { return Math.max(1, (visible.size() + PAGE - 1) / PAGE); }

    private void paint(Canvas c) {
        Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        p.setShader(new LinearGradient(0, 0, WIDTH, HEIGHT, COLORS[theme], null, Shader.TileMode.CLAMP));
        c.drawPaint(p);
        p.setShader(null);
        p.setColor(0x12ffffff);
        c.drawCircle(860, 1480, 680, p);
        c.drawCircle(60, 1880, 740, p);
        p.setColor(0xffffffff);
        p.setTextSize(50);
        p.setFakeBoldText(true);
        c.drawText(zh ? "虚拟屏" : "Virtual screen", 54, 104, p);
        p.setFakeBoldText(false);
        p.setTextSize(28);
        c.drawText(notice.isEmpty() ? "AgentMobile" : notice, 55, 158, p);
        p.setTextAlign(Paint.Align.CENTER);
        c.drawText(new java.text.SimpleDateFormat("HH:mm", Locale.ROOT).format(new java.util.Date()), 785, 90, p);
        for (int i = 0; i < PAGE && page * PAGE + i < visible.size(); i++) {
            ResolveInfo app = visible.get(page * PAGE + i);
            int x = 120 + 220 * (i % 4), y = 284 + 200 * (i / 4);
            if (pinned.contains(app)) c.drawText("★", x + 76, y - 32, p);
            Drawable icon = app.loadIcon(context.getPackageManager());
            if (icon != null) {
                icon.setBounds(x - 56, y - 56, x + 56, y + 56);
                icon.draw(c);
            }
            String label = app.loadLabel(context.getPackageManager()).toString();
            int end = p.breakText(label, true, 175, null);
            c.drawText(end == label.length() ? label : label.substring(0, end) + "…", x, y + 96, p);
        }
        c.drawText("‹     " + (page + 1) + "  /  " + pages() + "     ›", 450, 1515, p);
        c.drawText(zh ? "壁纸" : "Wallpaper", 765, 1515, p);
    }

    /** The desktop is drawn locally. An app needs a fresh task check before encoding for the agent. */
    static synchronized boolean canShare(Screen screen) {
        if (!selected || screen.revision != revision) return false;
        if (instance.home) return true;
        try {
            if (instance.borrowing()) return instance.draft.focus.verified() && instance.unlocked();
            return instance.isolated && CALCULATOR.equals(instance.active) && CALCULATOR.equals(instance.foreground());
        } catch (Exception e) {
            return false;
        }
    }

    static synchronized boolean mayAct(Screen screen) {
        if (!selected || revision != screen.revision || instance.id != screen.displayId
                || !instance.unlocked() || !instance.touchable) return false;
        if (instance.home) return true;
        try {
            return instance.active.equals(instance.foreground())
                    && (instance.borrowing() ? instance.draft.focus.verified() : instance.isolated || keyboardIdle());
        } catch (Exception unavailable) { return false; }
    }

    static synchronized boolean matches(Screen screen, String pkg) {
        return mayAct(screen) && !instance.home && pkg.equals(instance.active);
    }

    static synchronized boolean navigate(Screen screen, String action) {
        if (!mayAct(screen)) return false;
        if (instance.home && (action.equals("previous") || action.equals("next") || action.equals("wallpaper")))
            return command(action);
        if (!action.startsWith("open:")) return false;
        if (!instance.isolated) {
            try { if (!keyboardIdle()) return false; }
            catch (Exception unknown) { return false; }
        }
        String name = action.substring(5).trim();
        if (name.isEmpty() || name.length() > 256) return false;
        ResolveInfo match = null;
        for (ResolveInfo item : instance.apps) {
            if (!name.equals(item.activityInfo.packageName)
                    && !name.equalsIgnoreCase(item.loadLabel(instance.context.getPackageManager()).toString())) continue;
            if (match != null && !match.activityInfo.packageName.equals(item.activityInfo.packageName)) return false;
            match = item;
        }
        if (match == null) return false;
        try {
            instance.conflict = null;
            instance.wrote = false;
            instance.launch(match, false);
            return instance.conflict == null && !instance.home
                    && match.activityInfo.packageName.equals(instance.foreground());
        } catch (Exception unavailable) {
            return false;
        } finally { revision++; }
    }

    static synchronized String desktopTree(Screen screen, long reading) throws org.json.JSONException {
        if (!selected || !instance.home || revision != screen.revision || instance.id != screen.displayId)
            return null;
        org.json.JSONArray nodes = new org.json.JSONArray();
        for (int i = 0; i < PAGE && instance.page * PAGE + i < instance.visible.size(); i++) {
            ResolveInfo item = instance.visible.get(instance.page * PAGE + i);
            int x = 120 + 220 * (i % 4), y = 284 + 200 * (i / 4);
            nodes.put(new org.json.JSONObject().put("role", "button").put("clickable", true)
                    .put("label", item.loadLabel(instance.context.getPackageManager()).toString())
                    .put("id", item.activityInfo.packageName).put("box", new org.json.JSONArray()
                            .put(x - 92).put(y - 66).put(x + 92).put(y + 98)));
        }
        return new org.json.JSONObject().put("nodes", nodes).put("complete", false).put("reading", reading)
                .put("width", WIDTH).put("height", HEIGHT).toString();
    }

    static synchronized boolean canTap(Screen screen, float x, float y) {
        if (!selected || screen.revision != revision) return false;
        if (instance.home) return x >= 0 && x <= 1 && y >= 0.90f && y <= 1;
        return canShare(screen);
    }

    static synchronized void tap(Screen screen, float x, float y, boolean hold) {
        if (!selected || !instance.home || revision != screen.revision) return;
        Desktop d = instance;
        int px = Math.round(x * WIDTH), py = Math.round(y * HEIGHT);
        d.notice = "";
        d.conflict = null;
        if (py >= 1420) {
            if (px >= 650) d.theme = (d.theme + 1) % COLORS.length;
            else d.page = Math.floorMod(d.page + (px < 450 ? -1 : 1), d.pages());
        } else if (py >= 200 && py < 1400 && px >= 10 && px < 890) {
            int index = d.page * PAGE + (py - 200) / 200 * 4 + (px - 10) / 220;
            if (index >= d.visible.size()) return;
            try {
                ResolveInfo app = d.visible.get(index);
                if (hold) {
                    if (!d.pinned.remove(app)) d.pinned.add(app);
                    d.arrange();
                } else d.launch(app, false);
            } catch (Exception e) {
                d.notice = d.zh ? "无法确认应用位置，已暂停" : "Could not verify the app display";
                android.util.Log.w(Agent.TAG, "launch unavailable: " + e.getClass().getSimpleName());
            }
        } else return;
        revision++;
    }

    private boolean write(String text) {
        if (borrowing() || !isolated || Build.VERSION.SDK_INT < 36 || text.isEmpty() || text.length() > 256
                || text.codePoints().anyMatch(Character::isISOControl)) return false;
        try {
            return active.equals(foreground()) && VirtualEditor.write(id, active, text,
                    () -> unlocked() && active.equals(foreground()));
        } catch (Exception unavailable) {
            return false;
        }
    }

    private static final class Task {
        final int display;
        final String base, top;
        Task(int display, android.content.ComponentName base, android.content.ComponentName top) {
            this.display = display;
            this.base = base == null ? null : base.getPackageName();
            this.top = top == null ? null : top.getPackageName();
        }
    }

    private List<Task> tasks() throws Exception {
        List<Task> result = new ArrayList<>();
        boolean old = Build.VERSION.SDK_INT < 29;
        Object service = old ? Services.get("activity", "android.app.IActivityManager")
                : Services.get("activity_task", "android.app.IActivityTaskManager");
        if (Build.VERSION.SDK_INT < 30) {
            // StackInfo exposes the display of a task before TaskInfo did.
            for (Object stack : (List<?>) Services.method(service, "getAllStackInfos").invoke(service)) {
                Class<?> type = stack.getClass();
                int display = type.getField("displayId").getInt(stack);
                android.content.ComponentName top = (android.content.ComponentName) type.getField("topActivity").get(stack);
                String[] names = (String[]) type.getField("taskNames").get(stack);
                result.add(new Task(display, null, top));
                if (names != null) for (String name : names) {
                    if (name != null) result.add(new Task(display, android.content.ComponentName.unflattenFromString(name), null));
                }
            }
            return result;
        }
        java.lang.reflect.Method get = Services.method(service, "getTasks");
        Object[] args = get.getParameterCount() == 4 ? new Object[]{256, false, false, -1}
                : get.getParameterCount() == 3 ? new Object[]{256, false, false} : new Object[]{256, false};
        for (Object item : (List<?>) get.invoke(service, args)) {
            RunningTaskInfo t = (RunningTaskInfo) item;
            result.add(new Task(t.getClass().getField("displayId").getInt(t), t.baseActivity, t.isRunning ? t.topActivity : null));
        }
        return result;
    }

    /** Both the service and its client must agree. Unknown vendor formats block a move. */
    static boolean keyboardIdle() throws Exception {
        Process check = new ProcessBuilder("sh", "-c",
                "dumpsys -t 1 input_method | grep -E 'mInputShown=|mServedInputConnection=|mWindowVisible=|mInputViewStarted='").start();
        try {
            if (!check.waitFor(1500, TimeUnit.MILLISECONDS) || check.exitValue() != 0) return false;
            java.io.BufferedReader reader = new java.io.BufferedReader(new java.io.InputStreamReader(check.getInputStream()));
            boolean hidden = false, idle = false, windowHidden = false, stopped = false;
            for (String line; (line = reader.readLine()) != null;) {
                if (line.contains("mInputShown=true") || line.contains("mWindowVisible=true") || line.contains("mInputViewStarted=true")) return false;
                if (line.contains("mServedInputConnection=") && !line.contains("mServedInputConnection=null")) return false;
                stopped |= line.contains("mInputViewStarted=false");
                hidden |= line.contains("mInputShown=false");
                windowHidden |= line.contains("mWindowVisible=false");
                idle |= line.contains("mServedInputConnection=null");
            }
            return hidden && idle && windowHidden && stopped;
        } finally {
            check.destroy();
        }
    }

    private void launch(ResolveInfo app, boolean confirmed) throws Exception {
        String pkg = app.activityInfo.packageName;
        boolean chat = DraftDevice.WECHAT.equals(pkg) && isolated && Build.VERSION.SDK_INT >= 36;
        if (chat && draft == null) {
            int flags = DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC | DisplayManager.VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY
                    | flag(DisplayManager.class, "VIRTUAL_DISPLAY_FLAG_OWN_FOCUS")
                    | flag(DisplayManager.class, "VIRTUAL_DISPLAY_FLAG_TRUSTED")
                    | flag(DisplayManager.class, "VIRTUAL_DISPLAY_FLAG_SUPPORTS_TOUCH")
                    | flag(DisplayManager.class, "VIRTUAL_DISPLAY_FLAG_DESTROY_CONTENT_ON_REMOVAL")
                    | flag(DisplayManager.class, "VIRTUAL_DISPLAY_FLAG_ROTATES_WITH_CONTENT");
            draft = DraftDevice.open(context, sink.getSurface(), flags);
        }
        VirtualDisplay target = chat && draft != null ? draft.display : normal;
        int targetId = target.getDisplay().getDisplayId();
        for (Task t : tasks()) {
            if (t.display != targetId && (pkg.equals(t.base) || pkg.equals(t.top))) {
                if (confirmed && t.display == 0) continue;
                if (t.display == 0) conflict = app;
                notice = app.loadLabel(context.getPackageManager()) + (zh ? " 已在其他屏幕打开" : " is on another screen");
                return;
            }
        }
        int main = -1;
        if (target != normal) {
            main = draft.focus.beforeLaunch();
            if (main < 0) {
                notice = zh ? "请先在手机上结束输入" : "Finish typing on the phone first";
                return;
            }
        }
        display = target;
        id = targetId;
        try { start(app, pkg); }
        finally { if (main >= 0) draft.focus.launched(main); }
    }

    private void start(ResolveInfo app, String pkg) throws Exception {
        display.setSurface(sink.getSurface());
        Process start = new ProcessBuilder("am", "start", "--display", Integer.toString(id),
                "-a", Intent.ACTION_MAIN, "-c", Intent.CATEGORY_LAUNCHER,
                "-n", pkg + "/" + app.activityInfo.name).start();
        try {
            if (!start.waitFor(2, TimeUnit.SECONDS) || start.exitValue() != 0)
                throw new IllegalStateException("start failed");
        } finally {
            start.destroy();
        }
        for (int i = 0; i < 12; i++) {
            for (Task t : tasks()) {
                if (t.display != id || t.top == null) continue;
                if (pkg.equals(t.top)) {
                    active = pkg;
                    checked = android.os.SystemClock.uptimeMillis();
                    home = false;
                    return;
                }
                break;
            }
            android.os.SystemClock.sleep(40);
        }
        throw new IllegalStateException("launch not verified");
    }
}
