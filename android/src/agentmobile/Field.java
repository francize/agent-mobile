package agentmobile;

/** How text gets into a field. The host knows the same names in lower case. */
enum Field {
    /** The app takes the text as a value. */
    SET,
    /** The same, but it would also take letters, which nobody could type there. */
    SET_NUMBER,
    /** The app does not hear of a value that was set. */
    PASTE;

    // android.text.InputType
    private static final int CLASS = 0xF;
    private static final int VARIATION = 0xFF0;
    private static final int TEXT = 1;
    private static final int NUMBER = 2;
    private static final int PASSWORD = 0x80;
    private static final int VISIBLE_PASSWORD = 0x90;
    private static final int WEB_PASSWORD = 0xE0;
    private static final int NUMBER_PASSWORD = 0x10;

    /** null: it is not a field. takesText: it offers the action that sets its text. */
    static Field of(boolean editable, boolean takesText, boolean enabled, boolean web, int input) {
        if (!editable && !takesText) return null;
        // A text area or a rich text of a page keeps the value, but no script learns of it.
        if (web && input == 0) return PASTE;
        // A disabled field does not offer it either, which says nothing about its kind.
        if (enabled && !takesText) return PASTE;
        return (input & CLASS) == NUMBER ? SET_NUMBER : SET;
    }

    boolean accepts(String text) {
        return this != SET_NUMBER || text.chars().allMatch(letter -> "0123456789.,+-".indexOf(letter) >= 0);
    }

    /** Also while the app shows the password in clear letters. */
    static boolean isPassword(boolean hidden, int input) {
        int variation = input & VARIATION;
        if ((input & CLASS) == NUMBER) return hidden || variation == NUMBER_PASSWORD;
        return hidden || (input & CLASS) == TEXT
                && (variation == PASSWORD || variation == VISIBLE_PASSWORD || variation == WEB_PASSWORD);
    }
}
