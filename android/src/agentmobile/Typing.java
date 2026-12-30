package agentmobile;

import android.os.Build;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.KeyEvent;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction;

/**
 * Text for one field, without the clipboard and without the keyboard on the screen. An app that hangs holds up every
 * look at its field. When it wakes up and the host has lost its patience, it gets nothing.
 */
final class Typing {
    /** A page answers later than the action returns. */
    private static final long READ_BACK_MS = 800;
    private static final long FOCUS_MS = 500;
    private static final long LOOK_MS = 20;

    /** Replaces what is there. Gives what the field holds then. null: nobody can read that. */
    static String set(AccessibilityNodeInfo field, String text, Patience host) throws TreeError {
        refresh(field, host);
        return setRefreshed(field, text, host);
    }

    /** Re-check after refresh, before writing. A hidden value is not an empty field. */
    static boolean fillEmpty(AccessibilityNodeInfo field, String pkg, String text, Patience host) throws TreeError {
        refresh(field, host);
        if (!field.isFocused() || !field.isVisibleToUser() || !pkg.contentEquals(String.valueOf(field.getPackageName()))
                || !field.isEditable() || !field.isEnabled() || isPassword(field) || !held(field).isEmpty()
                || (!field.isShowingHintText() && field.getText() == null) || host.isOver()) return false;
        return text.equals(setRefreshed(field, text, host));
    }

    private static String setRefreshed(AccessibilityNodeInfo field, String text, Patience host) throws TreeError {
        Field kind = kind(field);
        if (kind == null) throw new TreeError(TreeError.NO_FIELD);
        if (!field.isEnabled()) throw new TreeError(TreeError.DISABLED);
        if (kind == Field.PASTE) throw new TreeError(TreeError.PASTE_ONLY);
        if (!kind.accepts(added(text, held(field)))) throw new TreeError(TreeError.NUMBERS_ONLY);
        Bundle with = new Bundle();
        with.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text);
        if (!field.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, with)) throw new TreeError(TreeError.REFUSED);
        return isPassword(field) ? null : readBack(field, text, host);
    }

    /** What the app has let into the field is no business of ours. */
    private static String added(String text, String held) {
        return text.startsWith(held) ? text.substring(held.length()) : text;
    }

    private static String readBack(AccessibilityNodeInfo field, String text, Patience host) {
        long end = Math.min(host.end, SystemClock.uptimeMillis() + READ_BACK_MS);
        while (field.refresh()) {
            String held = held(field);
            if (held.equals(text) || SystemClock.uptimeMillis() > end) return held;
            SystemClock.sleep(LOOK_MS);
        }
        return null;
    }

    /** Of a field that has the focus. Puts the cursor behind its text, or marks all of it: a paste goes there. */
    static void select(AccessibilityNodeInfo field, boolean all, Patience host) throws TreeError {
        refresh(field, host);
        if (!field.isFocused()) throw new TreeError(TreeError.NO_FOCUS);
        int end = held(field).length();
        // Nobody knows whether it is empty or does not tell. Some editors agree to select nothing in front of a text.
        if (end == 0 && !field.isShowingHintText()) throw new TreeError(TreeError.REFUSED);
        Bundle with = new Bundle();
        with.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, all ? 0 : end);
        with.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, end);
        if (!field.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, with)) {
            throw new TreeError(TreeError.REFUSED);
        }
    }

    /** One press of Return, in this field. */
    static void submit(AccessibilityNodeInfo field, Input input, Patience host) throws TreeError {
        refresh(field, host);
        focus(field, host);
        // A field offers this once it has the focus. Older systems and own editors only know the key.
        boolean offers = Build.VERSION.SDK_INT >= 30
                && field.getActionList().contains(AccessibilityAction.ACTION_IME_ENTER);
        boolean sent = offers
                ? field.performAction(AccessibilityAction.ACTION_IME_ENTER.getId())
                : input.key(KeyEvent.KEYCODE_ENTER);
        if (!sent) throw new TreeError(TreeError.REFUSED);
    }

    private static void focus(AccessibilityNodeInfo field, Patience host) throws TreeError {
        if (field.isFocused()) return;
        field.performAction(AccessibilityNodeInfo.ACTION_FOCUS);
        long end = SystemClock.uptimeMillis() + FOCUS_MS;
        refresh(field, host);
        while (!field.isFocused()) {
            if (SystemClock.uptimeMillis() > end) throw new TreeError(TreeError.NO_FOCUS);
            SystemClock.sleep(LOOK_MS);
            refresh(field, host);
        }
    }

    /** Comes before everything that is done to the field. This is where an app that hangs takes its time. */
    private static void refresh(AccessibilityNodeInfo field, Patience host) throws TreeError {
        if (!field.refresh()) throw new TreeError(TreeError.GONE);
        if (host.isOver()) throw new TreeError(TreeError.STUCK);
    }

    static Field kind(AccessibilityNodeInfo node) {
        return Field.of(node.isEditable(), node.getActionList().contains(AccessibilityAction.ACTION_SET_TEXT),
                node.isEnabled(), webRole(node) != null, node.getInputType());
    }

    static boolean isPassword(AccessibilityNodeInfo node) {
        return Field.isPassword(node.isPassword(), node.getInputType());
    }

    /** The words that ask for something are not content. */
    static String held(AccessibilityNodeInfo field) {
        return field.isShowingHintText() || field.getText() == null ? "" : field.getText().toString();
    }

    /** null: it does not belong to a page. */
    static String webRole(AccessibilityNodeInfo node) {
        CharSequence role = node.getExtras().getCharSequence("AccessibilityNodeInfo.chromeRole");
        return role == null ? null : role.toString();
    }
}
