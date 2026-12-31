package agentmobile;

import android.content.AttributionSource;
import android.content.ComponentName;
import android.content.Context;
import android.content.pm.ApplicationInfo;
import android.hardware.display.VirtualDisplay;
import android.os.Binder;
import android.os.Bundle;
import android.os.IBinder;
import android.view.Surface;
import java.io.File;
import java.io.InputStream;
import java.nio.file.Files;
import java.security.MessageDigest;
import java.util.Locale;
import java.util.concurrent.TimeUnit;

/** Optional Android 16 companion. The normal virtual desktop keeps its no-steal flags. */
final class DraftDevice {
    static final String WECHAT = "com.tencent.mm";
    static final int MODE = 0x900000;
    private static final String PKG = "run.agentmobile.draft";
    private static final File PIN = new File("/data/local/tmp/agentmobile-draft.sha256");
    private final Context context;
    private final int uid;
    private final Object device;
    final VirtualDisplay display;
    final DraftFocus focus;

    static DraftDevice open(Context context, Surface surface, int flags) {
        if (!PIN.isFile()) return null;
        try {
            ApplicationInfo app = context.getPackageManager().getApplicationInfo(PKG, 0);
            if (app.uid >= 100000 || app.splitSourceDirs != null || PIN.length() != 65) return null;
            MessageDigest hash = MessageDigest.getInstance("SHA-256");
            try (InputStream in = Files.newInputStream(new File(app.sourceDir).toPath())) {
                byte[] buffer = new byte[8192];
                for (int n; (n = in.read(buffer)) > 0;) hash.update(buffer, 0, n);
            }
            StringBuilder digest = new StringBuilder();
            for (byte b : hash.digest()) digest.append(String.format(Locale.ROOT, "%02x", b));
            if (!digest.toString().equals(Files.readAllLines(PIN.toPath()).get(0))) return null;
            if (!PKG.equals(context.getPackageManager().resolveContentProvider(PKG, 0).packageName)) return null;
            if (!"8.0.79".equals(context.getPackageManager().getPackageInfo(WECHAT, 0).versionName)) return null;
            int association = association();
            return association > 0 ? new DraftDevice(context, app.uid, association, surface, flags) : null;
        } catch (Exception unavailable) {
            android.util.Log.w(Agent.TAG, "draft unavailable: " + unavailable.getClass().getSimpleName());
            return null;
        }
    }

    private static int association() throws Exception {
        Process p = new ProcessBuilder("cmd", "companiondevice", "list", "0").start();
        try {
            if (!p.waitFor(1, TimeUnit.SECONDS) || p.exitValue() != 0) return -1;
            java.io.BufferedReader in = new java.io.BufferedReader(new java.io.InputStreamReader(p.getInputStream()));
            for (String line; (line = in.readLine()) != null;) {
                String[] parts = line.split("[|]");
                if (parts.length == 3 && "com.android.shell".equals(parts[1].trim())
                        && "02:41:4d:44:52:46".equalsIgnoreCase(parts[2].trim()))
                    return Integer.parseInt(parts[0].trim());
            }
            return -1;
        } finally { p.destroy(); }
    }

    private DraftDevice(Context context, int uid, int association, Surface surface, int flags) throws Exception {
        this.context = context;
        this.uid = uid;
        String prefix = "android.companion.virtual.";
        Class<?> params = Class.forName(prefix + "VirtualDeviceParams");
        Class<?> manager = Class.forName(prefix + "VirtualDeviceManager");
        String api = prefix + "IVirtualDeviceManager";
        Object service = manager.getConstructor(Class.forName(api), Context.class)
                .newInstance(Services.get("virtualdevice", api), context);
        Object builder = Class.forName(prefix + "VirtualDeviceParams$Builder").getConstructor().newInstance();
        builder.getClass().getMethod("setInputMethodComponent", ComponentName.class)
                .invoke(builder, new ComponentName(PKG, PKG + ".DraftIme"));
        Object config = builder.getClass().getMethod("build").invoke(builder);
        device = manager.getMethod("createVirtualDevice", int.class, params).invoke(service, association, config);
        try {
            Class<?> type = Class.forName("android.hardware.display.VirtualDisplayConfig$Builder");
            Object panel = type.getConstructor(String.class, int.class, int.class, int.class)
                    .newInstance("AgentMobile Draft", 900, 1600, 320);
            type.getMethod("setFlags", int.class).invoke(panel, flags);
            type.getMethod("setSurface", Surface.class).invoke(panel, surface);
            Object spec = type.getMethod("build").invoke(panel);
            display = (VirtualDisplay) device.getClass().getMethod("createVirtualDisplay", spec.getClass(),
                    java.util.concurrent.Executor.class, VirtualDisplay.Callback.class).invoke(device, spec, null, null);
            int id = display.getDisplay().getDisplayId();
            if (id <= 0 || (display.getDisplay().getFlags()
                    & android.view.Display.class.getField("FLAG_OWN_FOCUS").getInt(null)) == 0)
                throw new IllegalStateException();
            focus = new DraftFocus(this, id, uid);
        } catch (Exception failure) {
            device.getClass().getMethod("close").invoke(device);
            throw failure;
        }
    }

    private static final String DRAFT_IME = PKG + "/.DraftIme";

    private static String selectedIme() throws Exception {
        Process query = new ProcessBuilder("settings", "get", "secure", "default_input_method").start();
        try {
            if (!query.waitFor(400, TimeUnit.MILLISECONDS) || query.exitValue() != 0) return null;
            return new java.io.BufferedReader(new java.io.InputStreamReader(query.getInputStream())).readLine();
        } finally { query.destroy(); }
    }

    // Save only the component, never editor content or keyboard state.
    String mainIme() throws Exception {
        String selected = selectedIme();
        if (selected == null || DRAFT_IME.equals(selected) || ComponentName.unflattenFromString(selected) == null)
            throw new IllegalStateException("main keyboard unavailable");
        return selected;
    }

    // On some devices IME selection can finish after task focus has already returned.
    // Only undo our own virtual IME, never a different keyboard selected by the user.
    void restoreIme(String previous, java.util.function.BooleanSupplier current) throws Exception {
        if (previous == null || !DRAFT_IME.equals(selectedIme())) return;
        Process status = new ProcessBuilder("sh", "-c", "dumpsys -t 1 input_method | "
                + "grep -E 'mCurId=|mCurTokenDisplayId=|mDeviceIdToShowIme='").start();
        boolean ours = false, main = false, display = false;
        try {
            if (!status.waitFor(500, TimeUnit.MILLISECONDS) || status.exitValue() != 0) return;
            java.io.BufferedReader in = new java.io.BufferedReader(new java.io.InputStreamReader(status.getInputStream()));
            for (String line; (line = in.readLine()) != null;) {
                String value = line.trim();
                if (value.startsWith("mCurId=")) ours = value.equals("mCurId=" + DRAFT_IME);
                if (value.startsWith("mCurTokenDisplayId=")) display = value.equals("mCurTokenDisplayId=0");
                if (value.startsWith("mDeviceIdToShowIme=")) main = value.equals("mDeviceIdToShowIme=0");
            }
        } finally { status.destroy(); }
        if (!ours || !main || !display || !current.getAsBoolean() || !DRAFT_IME.equals(selectedIme())) return;
        // Pass the identifier as one argument. The system checks it is still enabled.
        Process reset = new ProcessBuilder("ime", "set", "--user", "0", previous).start();
        try {
            if (!reset.waitFor(900, TimeUnit.MILLISECONDS) || reset.exitValue() != 0)
                android.util.Log.w(Agent.TAG, "main keyboard restore failed");
        } finally { reset.destroy(); }
    }

    private interface Use { void of(Object holder) throws Exception; }

    /** Android starts its process first when there is none. */
    private void provider(Use use) throws Exception {
        Object manager = Services.get("activity", "android.app.IActivityManager");
        Binder token = new Binder();
        Object holder = Services.method(manager, "getContentProviderExternal")
                .invoke(manager, PKG, 0, token, "AgentMobile");
        if (holder == null) throw new IllegalStateException();
        try {
            use.of(holder);
        } finally {
            Services.method(manager, "removeContentProviderExternal").invoke(manager, PKG, token);
        }
    }

    /** Before the focus is borrowed: a start can take longer than the loan may. */
    void wake() throws Exception { provider(holder -> { }); }

    void prepare(IBinder ticket, int displayId) throws Exception {
        provider(holder -> {
            if (context.getPackageManager().getApplicationInfo(PKG, 0).uid != uid) throw new SecurityException();
            Object provider = holder.getClass().getField("provider").get(holder);
            Bundle args = new Bundle();
            args.putBinder("ticket", ticket);
            args.putInt("display", displayId);
            Class.forName("android.content.IContentProvider").getMethod("call", AttributionSource.class,
                    String.class, String.class, String.class, Bundle.class)
                    .invoke(provider, context.getAttributionSource(), PKG, "prepare", null, args);
        });
    }
}
