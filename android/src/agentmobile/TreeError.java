package agentmobile;

/** Why there is no answer. The host knows these words. */
final class TreeError extends Exception {
    /** Another program holds the accessibility connection. There is only one. */
    static final String BUSY = "busy";
    /** The app in front does not answer. */
    static final String STUCK = "stuck";
    static final String NO_WINDOW = "no_window";
    /** The control is not there any more. */
    static final String GONE = "gone";
    // Nothing was typed or sent:
    static final String NO_FIELD = "no_field";
    static final String NO_FOCUS = "no_focus";
    static final String DISABLED = "disabled";
    static final String NUMBERS_ONLY = "numbers_only";
    static final String PASTE_ONLY = "paste_only";
    static final String REFUSED = "refused";
    /** Anything else. */
    static final String FAILED = "failed";

    final String code;

    TreeError(String code) {
        super(code);
        this.code = code;
    }
}
