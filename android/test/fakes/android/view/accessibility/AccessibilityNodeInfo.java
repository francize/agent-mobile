package android.view.accessibility;

import android.graphics.Rect;
import android.os.Bundle;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** A control that a test can shape. It does what a field of Android does, unless the test says otherwise. */
public class AccessibilityNodeInfo {
    public static final int FOCUS_INPUT = 1;
    public static final int ACTION_FOCUS = 1;
    public static final int ACTION_SET_TEXT = 0x200000;
    public static final String ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE = "text";
    public static final int ACTION_SET_SELECTION = 0x20000;
    public static final String ACTION_ARGUMENT_SELECTION_START_INT = "start";
    public static final String ACTION_ARGUMENT_SELECTION_END_INT = "end";

    public final List<AccessibilityNodeInfo> children = new ArrayList<>();
    public final Bundle extras = new Bundle();
    /** What was done to it. */
    public final List<String> done = new ArrayList<>();
    public Rect box = new Rect(0, 0, 100, 100);
    public String type = "android.view.View";
    public String app = "com.example.notes";
    public CharSequence text;
    public String description;
    public String hint;
    public String id;
    public int input;
    public boolean visible = true;
    public boolean enabled = true;
    public boolean editable;
    public boolean password;
    public boolean checkable;
    public boolean checked;
    public boolean selected;
    public boolean focused;
    public boolean clickable;
    public boolean scrollable;
    public boolean list;
    public boolean row;
    public RangeInfo range;
    /** False: it is not on the screen any more, or its app hangs. */
    public boolean there = true;
    public boolean canFocus = true;
    public boolean takesText = true;
    public boolean selects = true;
    /** What it goes on to show, whatever it is given. */
    public String kept;

    public AccessibilityNodeInfo(AccessibilityNodeInfo... children) {
        this.children.addAll(Arrays.asList(children));
    }

    /** What the app makes of a new text. */
    protected CharSequence accept(CharSequence next) {
        return next;
    }

    public boolean refresh() {
        return there;
    }

    public boolean performAction(int action) {
        done.add(action == ACTION_FOCUS ? "focus" : action == AccessibilityAction.IME_ENTER ? "enter" : "?");
        if (action == ACTION_FOCUS) focused = canFocus;
        return action != ACTION_FOCUS || canFocus;
    }

    public boolean performAction(int action, Bundle with) {
        if (action == ACTION_SET_SELECTION) {
            done.add("select " + with.getInt(ACTION_ARGUMENT_SELECTION_START_INT) + " "
                    + with.getInt(ACTION_ARGUMENT_SELECTION_END_INT));
            return selects;
        }
        done.add("set");
        text = accept(with.getCharSequence(ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE));
        return true;
    }

    public List<AccessibilityAction> getActionList() {
        List<AccessibilityAction> actions = new ArrayList<>();
        if (editable && enabled && takesText) actions.add(AccessibilityAction.ACTION_SET_TEXT);
        if (editable && focused) actions.add(AccessibilityAction.ACTION_IME_ENTER);
        return actions;
    }

    public int getChildCount() {
        return children.size();
    }

    public AccessibilityNodeInfo getChild(int index) {
        return children.get(index);
    }

    public void getBoundsInScreen(Rect to) {
        to.set(box);
    }

    public CharSequence getPackageName() {
        return app;
    }

    public CharSequence getClassName() {
        return type;
    }

    /** An empty field gives what it asks for as its text. */
    public CharSequence getText() {
        if (kept != null) return kept;
        return isShowingHintText() ? hint : text;
    }

    public CharSequence getContentDescription() {
        return description;
    }

    public CharSequence getHintText() {
        return hint;
    }

    public String getViewIdResourceName() {
        return id;
    }

    public Bundle getExtras() {
        return extras;
    }

    public int getInputType() {
        return input;
    }

    public boolean isShowingHintText() {
        return hint != null && (text == null || text.length() == 0);
    }

    public boolean isVisibleToUser() {
        return visible;
    }

    public boolean isEnabled() {
        return enabled;
    }

    public boolean isEditable() {
        return editable;
    }

    public boolean isPassword() {
        return password;
    }

    public boolean isCheckable() {
        return checkable;
    }

    public boolean isChecked() {
        return checked;
    }

    public boolean isSelected() {
        return selected;
    }

    public boolean isFocused() {
        return focused;
    }

    public boolean isClickable() {
        return clickable;
    }

    public boolean isScrollable() {
        return scrollable;
    }

    public CollectionInfo getCollectionInfo() {
        return list ? new CollectionInfo() : null;
    }

    public CollectionItemInfo getCollectionItemInfo() {
        return row ? new CollectionItemInfo() : null;
    }

    public RangeInfo getRangeInfo() {
        return range;
    }

    public static class CollectionInfo {}

    public static class CollectionItemInfo {}

    public static class RangeInfo {
        private final float min;
        private final float max;
        private final float current;

        public RangeInfo(float min, float max, float current) {
            this.min = min;
            this.max = max;
            this.current = current;
        }

        public float getMin() {
            return min;
        }

        public float getMax() {
            return max;
        }

        public float getCurrent() {
            return current;
        }
    }

    public static class AccessibilityAction {
        static final int IME_ENTER = 0x1020054;
        public static final AccessibilityAction ACTION_SET_TEXT = new AccessibilityAction(0x200000);
        public static final AccessibilityAction ACTION_IME_ENTER = new AccessibilityAction(IME_ENTER);
        private final int id;

        private AccessibilityAction(int id) {
            this.id = id;
        }

        public int getId() {
            return id;
        }
    }
}
