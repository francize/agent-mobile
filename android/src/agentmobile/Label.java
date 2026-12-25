package agentmobile;

import android.content.pm.ActivityInfo;
import android.content.pm.ApplicationInfo;
import android.content.res.AssetManager;
import android.content.res.Resources;
import java.lang.reflect.Constructor;
import java.lang.reflect.Method;

/** What the phone writes under an icon, read out of the app itself. */
final class Label {
    private Label() {}

    /** The label of the activity, then that of the app. The package, when the app does not tell. */
    static String of(ActivityInfo activity) {
        boolean own = activity.nonLocalizedLabel != null || activity.labelRes != 0;
        if (!own) return of(activity.applicationInfo);
        return text(activity.applicationInfo, activity.nonLocalizedLabel, activity.labelRes);
    }

    static String of(ApplicationInfo app) {
        return text(app, app.nonLocalizedLabel, app.labelRes);
    }

    private static String text(ApplicationInfo app, CharSequence text, int id) {
        if (text != null) return text.toString();
        try {
            return resources(app).getString(id);
        } catch (ReflectiveOperationException | RuntimeException e) {
            return app.packageName;
        }
    }

    /**
     * Without a Context, which some phones do not give to a program like this, and without the package manager of the
     * system library: that one needs an app around it, and it would not hear of an update.
     */
    @SuppressWarnings("deprecation")
    private static Resources resources(ApplicationInfo app) throws ReflectiveOperationException {
        Constructor<AssetManager> make = AssetManager.class.getDeclaredConstructor();
        make.setAccessible(true);
        AssetManager assets = make.newInstance();
        Method add = AssetManager.class.getMethod("addAssetPath", String.class);
        add.invoke(assets, app.sourceDir);
        // Google Play puts translations into files of their own.
        String[] parts = app.splitSourceDirs == null ? new String[0] : app.splitSourceDirs;
        for (String part : parts) add.invoke(assets, part);
        Resources system = Resources.getSystem();
        return new Resources(assets, system.getDisplayMetrics(), system.getConfiguration());
    }
}
