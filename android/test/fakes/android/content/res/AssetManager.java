package android.content.res;

/** Knows the files that somebody added. */
public class AssetManager {
    String files = "";

    public int addAssetPath(String file) {
        files += file;
        return 1;
    }
}
