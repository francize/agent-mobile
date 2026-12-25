package agentmobile;

import android.content.Context;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.util.Log;
import java.lang.reflect.Constructor;
import java.util.List;

/** What the apps are called, and which one is the home screen. Must be used on a thread with a looper. */
final class AppNames {
    private PackageManager packages;
    /** Of the app that was in front last. An update goes into a new file. */
    private String file;
    private String name;

    /** As under its icon. The package, when the phone does not tell. */
    String of(String app) {
        try {
            ApplicationInfo info = packages().getApplicationInfo(app, 0);
            if (!info.sourceDir.equals(file)) {
                name = label(info);
                file = info.sourceDir;
            }
            return name;
        } catch (Exception | LinkageError e) {
            Log.w(Agent.TAG, "app name", e);
            return app;
        }
    }

    /** Like in the list of apps. Some apps have no icon. */
    private String label(ApplicationInfo info) {
        Intent icon = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER).setPackage(info.packageName);
        List<ResolveInfo> icons = packages.queryIntentActivities(icon, 0);
        return icons.isEmpty() ? Label.of(info) : Label.of(icons.get(0).activityInfo);
    }

    boolean isHome(String app) {
        try {
            Intent home = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_HOME);
            ResolveInfo found = packages().resolveActivity(home, PackageManager.MATCH_DEFAULT_ONLY);
            return found != null && found.activityInfo.packageName.equals(app);
        } catch (Exception | LinkageError e) {
            Log.w(Agent.TAG, "home screen", e);
            return false;
        }
    }

    /** Asking for apps takes a context. This program is no app and has none, so it makes one. */
    private PackageManager packages() throws ReflectiveOperationException {
        if (packages != null) return packages;
        Class<?> type = Class.forName("android.app.ActivityThread");
        Constructor<?> create = type.getDeclaredConstructor();
        create.setAccessible(true);
        Context context = (Context) type.getMethod("getSystemContext").invoke(create.newInstance());
        packages = context.getPackageManager();
        return packages;
    }
}
