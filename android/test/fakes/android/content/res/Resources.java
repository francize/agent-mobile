package android.content.res;

import android.content.pm.PackageManager;

/** The texts of an installed app. */
public class Resources {
    /** How often a text was read out of an app. */
    public static int read;
    private final AssetManager assets;

    public Resources(AssetManager assets, Object metrics, Object configuration) {
        this.assets = assets;
    }

    public static Resources getSystem() {
        return new Resources(new AssetManager(), null, null);
    }

    public Object getDisplayMetrics() {
        return null;
    }

    public Object getConfiguration() {
        return null;
    }

    public String getString(int id) {
        read++;
        if (!assets.files.startsWith(PackageManager.folder)) throw new IllegalStateException("no such text");
        return id == PackageManager.ICON ? PackageManager.label : "The whole app";
    }
}
