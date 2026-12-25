package agentmobile;

/** What a control says. */
final class Words {
    /** What a person reads there, else what a person hears. null: neither. */
    static String label(CharSequence text, CharSequence description) {
        return isBlank(text) ? isBlank(description) ? null : description.toString() : text.toString();
    }

    static boolean isBlank(CharSequence text) {
        return text == null || text.toString().trim().isEmpty();
    }

    /** Position of a slider, or how far something has come. null: it has no range. */
    static String percent(float min, float max, float now) {
        float part = (now - min) / (max - min);
        return part >= 0 && part <= 1 ? Math.round(part * 100) + "%" : null;
    }

    /** Without the package. null: not given by the developer of the app, as in "android:id/title". */
    static String id(String name) {
        if (name == null || name.startsWith("android:")) return null;
        return name.substring(name.indexOf(":id/") < 0 ? 0 : name.indexOf(":id/") + 4);
    }
}
