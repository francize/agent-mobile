package agentmobile;

import android.graphics.Rect;
import android.os.SystemClock;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityNodeInfo.RangeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.Arrays;
import java.util.Collections;

/** What the host learns of a screen, without a phone. */
public final class ReadingTest {
    private static final long LATER = Long.MAX_VALUE;

    public static void main(String[] args) throws Exception {
        parentsComeBeforeTheirChildren();
        aTreeWithoutAnEndStopsAtTheLimit();
        aSlowAppKeepsWhatWasRead();
        aWholeTreeOfTheGreatestSizeIsComplete();
        aScreenBecomesTheExample();
        whatIsOnTopComesLast();
        aKeyboardOverTheWholeScreenHidesNothing();
        theHomeScreenIsNoApp();
        aWindowInFrontWithoutContentIsNoReading();
        anotherWindowWithoutContentIsMissing();
        hugeTextsEndTheReading();
        classesAndRolesOfPages();
        labelsIdsAndPositions();
        whatIsChosenSaysSo();
        whatOnlyLooksChosenDoesNot();
        theBarsOfTheSystem();
        whenToLookAgain();
        aStopwatchDoesNotHoldUpTheReading();
        System.out.println("ReadingTest: 18 passed");
    }

    /** A tree of numbers: `width` children each, `depth` levels. */
    private static Walk<int[]> walk(int width, int depth, long limit, int msEach) {
        Walk<int[]> walk = new Walk<>(new Walk.Source<int[]>() {
            @Override
            public int children(int[] of) {
                return of[0] < depth ? width : 0;
            }

            @Override
            public int[] child(int[] of, int index) {
                SystemClock.now += msEach;
                return index == 1 ? null : new int[] {of[0] + 1, index};
            }
        }, limit);
        walk.add(new int[] {0, 0});
        return walk;
    }

    private static void parentsComeBeforeTheirChildren() {
        Walk<int[]> walk = walk(3, 2, LATER, 0);
        walk.add(new int[] {2, 9});
        StringBuilder seen = new StringBuilder();
        for (int[] node : walk.nodes) seen.append(node[0]).append(node[1]).append(' ');
        // The child in the middle cannot be seen.
        Check.same("00 10 20 22 12 20 22 29 ", seen.toString());
        Check.same(Arrays.asList(-1, 0, 1, 1, 0, 4, 4, -1), walk.parents);
        Check.that(walk.isComplete(), "nothing is missing");
    }

    private static void aTreeWithoutAnEndStopsAtTheLimit() {
        Walk<int[]> walk = walk(1, Integer.MAX_VALUE, LATER, 0);
        Check.same(Walk.NODES, walk.nodes.size());
        Check.same(Walk.NODES - 2, walk.parents.get(Walk.NODES - 1));
        Check.that(!walk.isComplete(), "there is more");
        walk.add(new int[] {0, 0});
        Check.same(Walk.NODES, walk.nodes.size());
    }

    private static void aSlowAppKeepsWhatWasRead() {
        Walk<int[]> walk = walk(6_000, 1, SystemClock.now + 2_000, 100);
        Check.that(!walk.isComplete(), "there is more");
        // The root, and what came within the time but for the one that nobody can see.
        Check.same(21, walk.nodes.size());
        Check.that(!walk(1, 1, SystemClock.now - 1, 0).nodes.isEmpty(), "at least the root");
    }

    private static void aWholeTreeOfTheGreatestSizeIsComplete() {
        // The root, one that nobody can see, and the rest.
        Walk<int[]> walk = walk(Walk.NODES, 1, LATER, 0);
        Check.same(Walk.NODES, walk.nodes.size());
        Check.that(walk.isComplete(), "nothing is missing");
    }

    private static AccessibilityNodeInfo node(String type, int left, int top, int right, int bottom,
            AccessibilityNodeInfo... children) {
        AccessibilityNodeInfo node = new AccessibilityNodeInfo(children);
        node.type = type;
        node.box = new Rect(left, top, right, bottom);
        return node;
    }

    private static AccessibilityNodeInfo field(String hint, int input, int top) {
        AccessibilityNodeInfo field = node("android.widget.EditText", 40, top, 1040, top + 120);
        field.editable = true;
        field.hint = hint;
        field.input = input;
        return field;
    }

    private static AccessibilityWindowInfo window(int type, AccessibilityNodeInfo root) {
        AccessibilityWindowInfo window = new AccessibilityWindowInfo();
        window.type = type;
        window.root = root;
        if (root != null) window.box = root.box;
        return window;
    }

    private static AccessibilityWindowInfo front(AccessibilityNodeInfo root) {
        AccessibilityWindowInfo window = window(AccessibilityWindowInfo.TYPE_APPLICATION, root);
        window.active = true;
        return window;
    }

    private static Screen portrait() throws Exception {
        Services.width = 1080;
        Services.height = 2400;
        Services.rotation = 0;
        return Screen.now();
    }

    private static AccessibilityNodeInfo page() {
        AccessibilityNodeInfo title = node("android.widget.TextView", 40, 120, 1040, 240);
        title.text = "Notes";
        title.id = "com.example.notes:id/title";
        AccessibilityNodeInfo sync = node("android.widget.Switch", 40, 240, 1040, 360);
        sync.text = "Sync";
        sync.checkable = sync.checked = sync.clickable = true;
        AccessibilityNodeInfo save = node("android.widget.Button", 40, 360, 1040, 480);
        save.text = "Save";
        save.enabled = false;
        save.clickable = true;
        AccessibilityNodeInfo name = field("Title", 1, 480);
        name.text = "say \"hi\"\n你好 👋";
        name.focused = true;
        AccessibilityNodeInfo amount = field("Amount", 2, 600);
        AccessibilityNodeInfo password = field("Password", 0x81, 720);
        password.text = "••••";
        password.password = true;
        AccessibilityNodeInfo volume = node("android.widget.SeekBar", 40, 840, 1040, 960);
        volume.description = "Volume";
        volume.range = new RangeInfo(0, 20, 6);
        AccessibilityNodeInfo photo = node("android.widget.ImageView", 40, 970, 140, 1070);
        photo.description = "Photo";
        AccessibilityNodeInfo row = node("android.widget.LinearLayout", 0, 960, 1080, 1080, photo);
        row.row = row.clickable = true;
        // Under the keyboard. The host knows that a tap would not get there.
        AccessibilityNodeInfo more = node("android.widget.Button", 0, 1650, 1080, 1700);
        more.text = "More";
        more.clickable = true;
        AccessibilityNodeInfo list = node("androidx.recyclerview.widget.RecyclerView", 0, 960, 1080, 1700, row, more);
        list.list = list.scrollable = true;
        AccessibilityNodeInfo comment = field("Comment", 0, 1100);
        comment.box.bottom = 1300;
        comment.extras.putCharSequence("AccessibilityNodeInfo.chromeRole", "textField");
        AccessibilityNodeInfo web = node("android.webkit.WebView", 0, 1080, 1080, 1600, comment);
        AccessibilityNodeInfo gone = node("android.widget.Button", 0, 0, 10, 10);
        gone.visible = false;
        return node("android.widget.FrameLayout", 0, 0, 1080, 2400,
                title, sync, save, name, gone, amount, password, volume, list, web);
    }

    private static void aScreenBecomesTheExample() throws Exception {
        AccessibilityNodeInfo clock = node("android.widget.TextView", 0, 0, 1080, 100);
        AccessibilityNodeInfo key = node("android.widget.Button", 0, 1700, 100, 1800);
        AccessibilityNodeInfo keyboard = node("android.widget.FrameLayout", 0, 0, 1080, 2400, key);
        AccessibilityWindowInfo keys = window(AccessibilityWindowInfo.TYPE_INPUT_METHOD, keyboard);
        keys.box = new Rect(0, 1600, 1080, 2400);
        AccessibilityWindowInfo status = window(AccessibilityWindowInfo.TYPE_SYSTEM, clock);
        Scene scene = Scene.look(Arrays.asList(status, keys, front(page())), portrait(), LATER);
        // The host reads the same file in its tests.
        byte[] example = Files.readAllBytes(Paths.get("test/reading.json"));
        Check.same(new String(example, StandardCharsets.UTF_8).replace("\n", ""), write(scene).replace("\n", ""));
        Check.same(15, scene.walk.nodes.size());
    }

    private static void whatIsOnTopComesLast() throws Exception {
        AccessibilityNodeInfo name = field("Name", 1, 480);
        AccessibilityNodeInfo save = node("android.widget.Button", 40, 600, 1040, 720);
        AccessibilityNodeInfo page = node("android.widget.FrameLayout", 0, 0, 1080, 2400, name, save);
        AccessibilityNodeInfo word = node("android.widget.TextView", 40, 600, 1040, 700);
        AccessibilityNodeInfo words = node("android.widget.ListView", 40, 600, 1040, 900, word);
        AccessibilityWindowInfo list = window(AccessibilityWindowInfo.TYPE_APPLICATION, words);
        Scene scene = Scene.look(Arrays.asList(list, front(page)), portrait(), LATER);
        Check.same(Arrays.asList(page, name, save, words, word), scene.walk.nodes);
        Check.same(Arrays.asList(-1, 0, 0, -1, 3), scene.walk.parents);
        // It is still the first one that is read.
        scene = Scene.look(Arrays.asList(list, front(page)), portrait(), SystemClock.now - 1);
        Check.same(Collections.singletonList(words), scene.walk.nodes);
    }

    /** What Android shows for most fields in landscape. */
    private static void aKeyboardOverTheWholeScreenHidesNothing() throws Exception {
        portrait();
        Services.width = 2400;
        Services.height = 1080;
        Services.rotation = 1;
        AccessibilityNodeInfo name = field("Name", 1, 100);
        name.focused = true;
        AccessibilityWindowInfo app = front(node("android.widget.FrameLayout", 0, 0, 2400, 1080, name));
        AccessibilityNodeInfo keys = node("android.widget.FrameLayout", 0, 0, 2400, 1080);
        AccessibilityWindowInfo keyboard = window(AccessibilityWindowInfo.TYPE_INPUT_METHOD, keys);
        Scene scene = Scene.look(Arrays.asList(keyboard, app), Screen.now(), LATER);
        String json = write(scene);
        Check.that(json.contains("\"hint\":\"Name\",\"field\":\"set\",\"focused\":true"), json);
    }

    private static String write(Scene scene) throws IOException {
        return new SceneWriter(scene, new AppNames()).write(7);
    }

    private static void theHomeScreenIsNoApp() throws Exception {
        AccessibilityNodeInfo root = node("android.view.View", 0, 0, 1080, 2400);
        root.app = "com.example.launcher";
        Scene scene = Scene.look(Collections.singletonList(front(root)), portrait(), LATER);
        Check.same("com.example.launcher", scene.front);
        Check.same("{\"reading\":7,\"width\":1080,\"height\":2400,\"nodes\":[{\"box\":[0,0,1080,2400]}],"
                + "\"complete\":true}", write(scene));
    }

    private static void aWindowInFrontWithoutContentIsNoReading() throws Exception {
        Check.same(null, Scene.look(Collections.singletonList(front(null)), portrait(), LATER));
        AccessibilityNodeInfo hangs = node("android.view.View", 0, 0, 1080, 2400);
        hangs.there = false;
        Check.same(null, Scene.look(Collections.singletonList(front(hangs)), portrait(), LATER));
    }

    private static void anotherWindowWithoutContentIsMissing() throws Exception {
        AccessibilityNodeInfo root = node("android.view.View", 0, 1200, 1080, 2400);
        AccessibilityWindowInfo half = window(AccessibilityWindowInfo.TYPE_APPLICATION, null);
        Scene scene = Scene.look(Arrays.asList(half, front(root)), portrait(), LATER);
        Check.that(!scene.walk.isComplete(), "the other half of the screen is missing");
        Check.same(1, scene.walk.nodes.size());
    }

    private static void hugeTextsEndTheReading() throws Exception {
        AccessibilityNodeInfo root = node("android.view.View", 0, 0, 1080, 2400);
        char[] letters = new char[100_000];
        Arrays.fill(letters, '字');
        for (int i = 0; i < 100; i++) {
            AccessibilityNodeInfo text = node("android.widget.TextView", 0, 0, 1080, 100);
            text.text = new String(letters);
            root.children.add(text);
        }
        String json = write(Scene.look(Collections.singletonList(front(root)), portrait(), LATER));
        Check.that(json.getBytes(StandardCharsets.UTF_8).length < 16 << 20, "the host would refuse more");
        Check.that(json.endsWith("\"complete\":false}"), "and learns that something is missing");
    }

    private static void classesAndRolesOfPages() {
        Object[][] apps = {
            {"android.widget.Button", Role.BUTTON}, {"android.widget.ImageButton", Role.BUTTON},
            {"android.widget.CheckBox", Role.CHECKBOX}, {"android.widget.RadioButton", Role.RADIO},
            {"android.widget.ToggleButton", Role.SWITCH}, {"android.widget.ProgressBar", Role.PROGRESS},
            {"android.app.ActionBar$Tab", Role.TAB}, {"androidx.appcompat.app.ActionBar.Tab", Role.TAB},
            {"android.widget.ListView", Role.LIST}, {"android.widget.FrameLayout", Role.OTHER}, {"", Role.OTHER},
        };
        for (Object[] each : apps) Check.same(each[1], Role.of((String) each[0], null, false, false, false, false));
        Object[][] pages = {
            {"link", Role.LINK}, {"checkBox", Role.CHECKBOX}, {"heading", Role.TEXT}, {"listItem", Role.CELL},
            {"textField", Role.TEXT_FIELD}, {"genericContainer", Role.OTHER},
        };
        String plain = "android.view.View";
        for (Object[] each : pages) Check.same(each[1], Role.of(plain, (String) each[0], false, false, false, false));
        Check.same(Role.TEXT_FIELD, Role.of(plain, "genericContainer", true, false, false, false));
        Check.same(Role.CELL, Role.of("android.widget.TextView", null, false, false, false, true));
        Check.same(Role.CELL, Role.of("android.widget.LinearLayout", null, false, true, false, true));
        Check.same(Role.SWITCH, Role.of("android.widget.Switch", null, false, true, false, true));
        Check.same(Role.SWITCH, Role.of(plain, null, false, true, false, false));
        Check.same(Role.LIST, Role.of(plain, null, false, false, true, false));
        Check.same(Role.OTHER, Role.of("androidx.viewpager.widget.ViewPager", null, false, false, true, false));
    }

    private static void labelsIdsAndPositions() {
        Check.same("Save", Words.label("Save", "Saves the note"));
        Check.same("Search", Words.label(" \n", "Search"));
        Check.same(null, Words.label(null, ""));
        Check.same("title", Words.id("com.example.notes:id/title"));
        Check.same("search-input", Words.id("search-input"));
        Check.same(null, Words.id("android:id/title"));
        Check.same(null, Words.id(null));
        Check.same("30%", Words.percent(-10, 10, -4));
        Check.same(null, Words.percent(0, 0, 0));
    }

    private static AccessibilityNodeInfo named(String type, String text, boolean selected,
            AccessibilityNodeInfo... children) {
        AccessibilityNodeInfo node = node(type, 0, 0, 100, 100, children);
        node.text = text;
        node.selected = selected;
        node.clickable = true;
        return node;
    }

    /** The state in the reading of each control with a text: true, false, or - for none. */
    private static String states(AccessibilityNodeInfo... controls) throws Exception {
        AccessibilityNodeInfo page = node("android.widget.FrameLayout", 0, 0, 1080, 2400, controls);
        String json = write(Scene.look(Collections.singletonList(front(page)), portrait(), LATER));
        StringBuilder states = new StringBuilder();
        for (String node : json.split("\\},?")) {
            if (!node.contains("\"label\"")) continue;
            states.append(node.contains("\"checked\":true") ? "true " : node.contains("\"checked\"") ? "false " : "- ");
        }
        return states.toString().trim();
    }

    /** As on an iPhone. */
    private static void whatIsChosenSaysSo() throws Exception {
        String tab = "androidx.appcompat.app.ActionBar.Tab";
        Check.same("true false", states(named(tab, "Chats", true), named(tab, "Calls", false)));
        // Nothing tells whether the others could be chosen.
        String button = "android.widget.Button";
        Check.same("true -", states(named(button, "Home", true), named(button, "Me", false)));
        String text = "android.widget.TextView";
        Check.same("true -", states(named(text, "All", true), named(text, "Unread", false)));
        // What can be on or off says that itself.
        AccessibilityNodeInfo box = named("android.widget.CheckBox", "Remember me", true);
        box.checkable = true;
        Check.same("false", states(box));
    }

    private static void whatOnlyLooksChosenDoesNot() throws Exception {
        // Android passes the state on to everything inside.
        AccessibilityNodeInfo word = named("android.widget.Button", "Home", true);
        AccessibilityNodeInfo inner = node("android.widget.LinearLayout", 0, 0, 100, 100, word);
        inner.selected = true;
        Check.same("true -", states(named("android.widget.FrameLayout", "Row", true, inner)));
        // Apps select a text to make it run along when it is too long.
        AccessibilityNodeInfo title = named("android.widget.TextView", "A long title", true);
        title.clickable = false;
        Check.same("-", states(title));
        AccessibilityNodeInfo display = named("android.widget.EditText", "12", true);
        display.description = "12";
        Check.same("-", states(display));
    }

    private static void theBarsOfTheSystem() throws Exception {
        Screen screen = portrait();
        Check.that(screen.isBar(0, 0, 1080, 118), "status bar");
        Check.that(screen.isBar(0, 2256, 1080, 2400), "navigation bar");
        Check.that(!screen.isBar(0, 0, 1080, 2400), "notifications");
        Check.that(!screen.isBar(40, 80, 1040, 380), "a message that pops up");
        Check.that(!screen.isBar(0, 1000, 1080, 1100), "something in the middle");
        Services.width = 2400;
        Services.height = 1080;
        Services.rotation = 1;
        Check.that(Screen.now().isBar(2256, 0, 2400, 1080), "navigation bar at the side");
    }

    private static void whenToLookAgain() {
        Calm calm = new Calm();
        long begin = 10_000;
        long limit = begin + 1_500;
        Check.same(begin + 800, calm.until(begin, begin, limit));
        calm.changed(begin - 1);
        Check.same(begin + 800, calm.until(begin, begin, limit));
        // Heard while the finger was still down.
        Check.same(begin + 250, calm.until(begin - 1, begin, limit));
        Check.same(begin + 250, calm.until(begin - 900, begin, limit));
        calm.changed(begin + 700);
        Check.same(begin + 950, calm.until(begin, begin, limit));
        // A stopwatch.
        calm.changed(begin + 1_400);
        Check.same(limit, calm.until(begin, begin, limit));
    }

    private static void aStopwatchDoesNotHoldUpTheReading() throws Exception {
        Calm calm = new Calm();
        long begin = SystemClock.now;
        Thread stopwatch = new Thread(() -> {
            for (int i = 0; i < 100; i++) {
                SystemClock.now += 50;
                calm.changed(SystemClock.now);
                Thread.yield();
            }
        });
        stopwatch.start();
        calm.await(begin, begin + 1_500);
        long seen = SystemClock.now;
        stopwatch.join();
        Check.that(seen >= begin + 1_500, "it changed all the time");
    }
}
