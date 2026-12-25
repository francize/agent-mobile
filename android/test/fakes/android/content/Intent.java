package android.content;

public class Intent {
    public static final String ACTION_MAIN = "android.intent.action.MAIN";
    public static final String CATEGORY_HOME = "android.intent.category.HOME";
    public static final String CATEGORY_LAUNCHER = "android.intent.category.LAUNCHER";
    public final String action;
    public String category;
    public String packageName;

    public Intent(String action) {
        this.action = action;
    }

    public Intent addCategory(String category) {
        this.category = category;
        return this;
    }

    public Intent setPackage(String packageName) {
        this.packageName = packageName;
        return this;
    }
}
