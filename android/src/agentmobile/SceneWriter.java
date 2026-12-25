package agentmobile;

import android.graphics.Rect;
import android.util.JsonWriter;
import android.view.accessibility.AccessibilityNodeInfo;
import java.io.IOException;
import java.io.StringWriter;
import java.util.Locale;

/**
 * One reading as JSON: reading, width, height, app, nodes, complete. The boxes are pixels of a screen of that size.
 * What the phone does not say is left out. test/reading.json is an example.
 */
final class SceneWriter {
    /** Letters. The host refuses 16 MiB, and a letter can need three bytes. */
    private static final int LONGEST = 2_000_000;

    private final Scene scene;
    private final AppNames names;
    private final StringWriter text = new StringWriter();
    private final JsonWriter json = new JsonWriter(text);

    SceneWriter(Scene scene, AppNames names) {
        this.scene = scene;
        this.names = names;
    }

    String write(long reading) throws IOException {
        json.beginObject();
        json.name("reading").value(reading);
        json.name("width").value(scene.screen.width);
        json.name("height").value(scene.screen.height);
        if (scene.front != null && !names.isHome(scene.front)) app(scene.front);
        json.name("nodes").beginArray();
        for (int i = 0; i < scene.walk.nodes.size(); i++) {
            if (text.getBuffer().length() > LONGEST) {
                scene.walk.miss();
                break;
            }
            node(scene.walk.nodes.get(i), scene.walk.parents.get(i));
        }
        json.endArray();
        json.name("complete").value(scene.walk.isComplete());
        json.endObject();
        return text.toString();
    }

    private void app(String front) throws IOException {
        json.name("app").beginObject();
        json.name("name").value(names.of(front));
        json.name("id").value(front);
        json.endObject();
    }

    private void node(AccessibilityNodeInfo node, int parent) throws IOException {
        Rect box = new Rect();
        node.getBoundsInScreen(box);
        json.beginObject();
        if (parent >= 0) json.name("parent").value(parent);
        if (node == scene.keyboard) {
            role(Role.KEYBOARD);
            box = scene.keyboardArea;
        } else {
            describe(node, parent >= 0 && scene.walk.nodes.get(parent).isSelected());
        }
        json.name("box").beginArray().value(box.left).value(box.top).value(box.right).value(box.bottom).endArray();
        json.endObject();
    }

    @SuppressWarnings("deprecation") // isChecked: what replaces it is new in Android 16.
    private void describe(AccessibilityNodeInfo node, boolean inSelected) throws IOException {
        Field field = Typing.kind(node);
        boolean password = Typing.isPassword(node);
        String type = node.getClassName() == null ? "" : node.getClassName().toString();
        Role role = Role.of(type, Typing.webRole(node), field != null, node.isCheckable(),
                node.getCollectionInfo() != null, node.getCollectionItemInfo() != null);
        role(role);
        CharSequence text = field == null && !password ? node.getText() : null;
        words("label", Words.label(text, node.getContentDescription()));
        if (!password) words("value", field == null ? position(node) : Typing.held(node));
        words("hint", node.getHintText());
        words("id", Words.id(node.getViewIdResourceName()));
        if (field != null) words("field", field.name().toLowerCase(Locale.ROOT));
        if (node.isCheckable()) json.name("checked").value(node.isChecked());
        else if (role == Role.TAB) json.name("checked").value(node.isSelected());
        else flag("checked", isChosen(node, role) && !inSelected);
        flag("password", password);
        flag("disabled", !node.isEnabled());
        flag("focused", node.isFocused());
        flag("clickable", node.isClickable());
        flag("scrollable", node.isScrollable());
    }

    /**
     * Android passes this on to everything inside, so it counts for the outermost control only. Apps also select a text
     * just to make it run along, and fields to show the cursor.
     */
    private static boolean isChosen(AccessibilityNodeInfo node, Role role) {
        if (role == Role.TEXT_FIELD) return false;
        return node.isSelected() && (node.isClickable() || role != Role.TEXT && role != Role.IMAGE);
    }

    private static String position(AccessibilityNodeInfo node) {
        AccessibilityNodeInfo.RangeInfo range = node.getRangeInfo();
        return range == null ? null : Words.percent(range.getMin(), range.getMax(), range.getCurrent());
    }

    private void role(Role role) throws IOException {
        if (role != Role.OTHER) words("role", role.name().toLowerCase(Locale.ROOT));
    }

    private void words(String name, CharSequence words) throws IOException {
        if (words != null && words.length() > 0) json.name(name).value(words.toString());
    }

    private void flag(String name, boolean on) throws IOException {
        if (on) json.name(name).value(true);
    }
}
