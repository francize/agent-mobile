package agentmobile;

import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.ResolveInfo;
import java.io.FileDescriptor;
import java.io.FileOutputStream;
import java.io.PrintStream;
import java.lang.reflect.Method;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * Prints the apps that have an icon, one per line: package, version, 1 when it came with the phone,
 * name. No command of the system knows the names. A program of its own, run under app_process.
 */
public final class Apps {
    private static final int FIRST_USER = 0;

    private final Object packages = Services.get("package", "android.content.pm.IPackageManager");
    private final Method packageInfo = Services.method(packages, "getPackageInfo");

    private Apps() throws ReflectiveOperationException {}

    public static void main(String[] args) {
        int code = 0;
        try {
            PrintStream out = new PrintStream(new FileOutputStream(FileDescriptor.out), false, "UTF-8");
            new Apps().print(out);
            out.flush();
        } catch (Throwable e) {
            // Left alone, it would be recorded as a crash of the system.
            System.err.println("Error: " + (e.getCause() == null ? e : e.getCause()));
            code = 1;
        }
        Runtime.getRuntime().halt(code);
    }

    private void print(PrintStream out) throws ReflectiveOperationException {
        Intent icons = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER);
        Object slice = Services.method(packages, "queryIntentActivities")
                .invoke(packages, icons, null, 0, FIRST_USER);
        List<?> found = (List<?>) slice.getClass().getMethod("getList").invoke(slice);
        Set<String> seen = new HashSet<>();
        for (Object icon : found) {
            ActivityInfo activity = ((ResolveInfo) icon).activityInfo;
            if (seen.add(activity.packageName)) out.println(line(activity));
        }
    }

    private String line(ActivityInfo activity) throws ReflectiveOperationException {
        PackageInfo info = (PackageInfo) packageInfo.invoke(packages, activity.packageName, 0, FIRST_USER);
        String version = info == null || info.versionName == null ? "" : info.versionName;
        boolean system = (activity.applicationInfo.flags & ApplicationInfo.FLAG_SYSTEM) != 0;
        return String.join("\t", activity.packageName, plain(version), system ? "1" : "0", plain(Label.of(activity)));
    }

    private static String plain(String text) {
        return text.replaceAll("\\s+", " ").trim();
    }
}
