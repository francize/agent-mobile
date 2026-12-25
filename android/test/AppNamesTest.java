package agentmobile;

import android.content.pm.PackageManager;
import android.content.res.Resources;

/** What the app in front is called, also when the phone does not say it. */
public final class AppNamesTest {
    private static final String NOTES = "com.example.notes";
    private static final String LAUNCHER = "com.example.launcher";

    public static void main(String[] args) {
        anAppHasTheNameUnderItsIcon();
        anAppWithoutAnIconHasItsOwnName();
        theHomeScreenIsTheOneOfTheUser();
        aPhoneThatDoesNotTellGetsThePackage();
        anUpdateMayBringAnotherName();
        System.out.println("AppNamesTest: 5 passed");
    }

    private static void anAppHasTheNameUnderItsIcon() {
        AppNames names = new AppNames();
        Resources.read = 0;
        Check.same("Notes", names.of(NOTES));
        Check.same("Notes", names.of(NOTES));
        Check.same(1, Resources.read);
        Check.same("com.example.gone", names.of("com.example.gone"));
    }

    private static void anAppWithoutAnIconHasItsOwnName() {
        PackageManager.hasIcon = false;
        Check.same("The whole app", new AppNames().of(NOTES));
        PackageManager.hasIcon = true;
    }

    private static void theHomeScreenIsTheOneOfTheUser() {
        AppNames names = new AppNames();
        Check.that(names.isHome(LAUNCHER) && !names.isHome(NOTES), "the launcher");
        PackageManager.home = "com.example.other";
        Check.that(!names.isHome(LAUNCHER), "the user took another one");
        PackageManager.home = null;
        Check.that(!names.isHome(LAUNCHER), "there is none");
        PackageManager.home = LAUNCHER;
    }

    private static void aPhoneThatDoesNotTellGetsThePackage() {
        PackageManager.broken = true;
        AppNames names = new AppNames();
        Check.same(NOTES, names.of(NOTES));
        Check.that(!names.isHome(LAUNCHER), "an app, as far as anybody knows");
        PackageManager.broken = false;
    }

    /** While the mirroring goes on. The system library keeps names too, and nobody tells it. */
    private static void anUpdateMayBringAnotherName() {
        AppNames names = new AppNames();
        Check.same("Notes", names.of(NOTES));
        PackageManager.label = "Notes Dev";
        PackageManager.folder = "/data/app/2";
        Check.same("Notes Dev", names.of(NOTES));
        // For a moment it is not there.
        PackageManager.broken = true;
        Check.same(NOTES, names.of(NOTES));
        PackageManager.broken = false;
        Check.same("Notes Dev", names.of(NOTES));
        PackageManager.label = "Notes";
        PackageManager.folder = "/data/app/1";
        Check.same("Notes", names.of(NOTES));
    }
}
