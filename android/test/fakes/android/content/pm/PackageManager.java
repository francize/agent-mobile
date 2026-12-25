package android.content.pm;

import android.content.Intent;
import java.util.Collections;
import java.util.List;

/** A phone with the app "Notes" and a home screen. */
public class PackageManager {
    public static final int MATCH_DEFAULT_ONLY = 0x10000;
    /** This version of Android does not have what is asked for. */
    public static boolean broken;
    /** null: the user has not chosen one yet. */
    public static String home = "com.example.launcher";
    /** What the app is called, and where it is installed. */
    public static String label = "Notes";
    public static String folder = "/data/app/1";
    public static final int ICON = 1;
    public static final int APP = 2;
    /** An app without one cannot be opened from the home screen. */
    public static boolean hasIcon = true;

    public static class NameNotFoundException extends Exception {}

    public ApplicationInfo getApplicationInfo(String app, int flags) throws NameNotFoundException {
        if (broken) throw new NoSuchMethodError("getApplicationInfo");
        if (!app.equals("com.example.notes")) throw new NameNotFoundException();
        ApplicationInfo info = new ApplicationInfo();
        info.packageName = app;
        info.sourceDir = folder + "/base.apk";
        info.labelRes = APP;
        return info;
    }

    /** The texts of apps cannot be read through this class: in a program that is no app, the real one fails. */
    public List<ResolveInfo> queryIntentActivities(Intent intent, int flags) {
        if (!hasIcon || !Intent.CATEGORY_LAUNCHER.equals(intent.category)) return Collections.emptyList();
        ResolveInfo found = new ResolveInfo();
        try {
            found.activityInfo.applicationInfo = getApplicationInfo(intent.packageName, 0);
        } catch (NameNotFoundException e) {
            return Collections.emptyList();
        }
        found.activityInfo.labelRes = ICON;
        return Collections.singletonList(found);
    }

    public ResolveInfo resolveActivity(Intent intent, int flags) {
        if (broken) throw new NoSuchMethodError("resolveActivity");
        boolean asksForHome = Intent.ACTION_MAIN.equals(intent.action) && Intent.CATEGORY_HOME.equals(intent.category);
        if (!asksForHome || home == null) return null;
        ResolveInfo found = new ResolveInfo();
        found.activityInfo.packageName = home;
        return found;
    }
}
