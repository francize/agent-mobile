package agentmobile;

import android.app.UiAutomation;
import android.app.UiAutomationConnection;
import android.graphics.Rect;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.SystemClock;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Collections;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.function.Consumer;

/** Questions of the host and their answers, with a system that a test can disturb. */
public final class TreeReaderTest {
    private static final long BEGIN = 1_000_000;
    /** Threads: our own for the events, and one of the system. */
    private static final int CONNECTED = 2;
    private static final String NOTES = "\"app\":{\"name\":\"Notes\",\"id\":\"com.example.notes\"}";

    private final RecordClient host = new RecordClient();
    private final AccessibilityWindowInfo window = new AccessibilityWindowInfo();
    private final AccessibilityNodeInfo page = new AccessibilityNodeInfo();
    private final TreeReader reader;
    private int seq;

    private TreeReaderTest() throws Exception {
        UiAutomationConnection.taken = UiAutomationConnection.late = false;
        UiAutomationConnection.current = null;
        UiAutomationConnection.connects = 0;
        UiAutomation.windows.clear();
        UiAutomation.focus = null;
        window.active = true;
        window.root = page;
        UiAutomation.windows.add(window);
        Services.injected.clear();
        Services.refuses = Services.locked = Services.stubborn = false;
        Services.userRotation = "0";
        Services.width = 1080;
        Services.height = 2400;
        Services.rotation = 0;
        SystemClock.now = BEGIN;
        reader = new TreeReader(host, input);
        HandlerThread.running = 0;
    }

    private final Input input = new Input();

    private void virtualReadsNeverFallBackToThePhone() throws Exception {
        Desktop.state = new int[]{7, 9, 1, 0};
        String request = "{\"virtualTurn\":" + input.show().turn + "}";
        check(TreeMessage.READ, "{\"virtual\":true}", ask(TreeMessage.READ, request));
        failed(TreeError.GONE, ask(TreeMessage.READ, "{}"));
        failed(TreeError.REFUSED, ask(TreeMessage.SUBMIT, request));
        Desktop.state = new int[]{0, 10, 0, 0};
        input.show();
        failed(TreeError.GONE, ask(TreeMessage.READ, request));
        Check.same(0, UiAutomationConnection.connects);
    }

    public static void main(String[] args) throws Exception {
        new TreeReaderTest().otherServicesGoOnWhileWeRead();
        new TreeReaderTest().aConnectionThatIsGoneIsMadeAgain();
        new TreeReaderTest().anotherProgramHasTheConnection();
        new TreeReaderTest().aConnectionThatIsLateIsGivenBack();
        new TreeReaderTest().aPhoneWithoutWindowsIsAskedThreeTimes();
        new TreeReaderTest().anAppThatHangsIsToldFromOneThatOpens();
        new TreeReaderTest().nobodyGetsALateAnswer();
        new TreeReaderTest().anAppThatWakesUpLateGetsNothing();
        new TreeReaderTest().whatWasTakenBackIsNotDone();
        new TreeReaderTest().whatIsTakenBackWhileAnAppHangsIsNotDone();
        new TreeReaderTest().readingBackEndsInTime();
        new TreeReaderTest().aControlThatTellsNobodyIsReadAgain(33);
        new TreeReaderTest().aControlThatTellsNobodyIsReadAgain(34);
        new TreeReaderTest().aFieldIsNamedByReadingAndPlace();
        new TreeReaderTest().theFocusedFieldIsSubmitted();
        new TreeReaderTest().noErrorRepeatsTheText();
        new TreeReaderTest().turningOutlivesTheConnection();
        new TreeReaderTest().theSettingsOfTheUserOutliveTheConnection();
        new TreeReaderTest().onlyChangesOfAppsCount();
        new TreeReaderTest().windowsThatStillMoveAreNoReading();
        new TreeReaderTest().virtualReadsNeverFallBackToThePhone();
        System.out.println("TreeReaderTest: 21 passed");
    }

    private String ask(int event, String with) {
        send(event, with);
        Handler.runAll();
        return host.wrote.get(host.wrote.size() - 1);
    }

    private void send(int event, String with) {
        reader.ask(new BaseMessage(BaseMessage.TREE, (byte) event, ++seq, with.getBytes(StandardCharsets.UTF_8)));
    }

    /** An answer to the last question. */
    private void check(int event, String body, String seen) {
        Check.same("7 " + event + " " + seq + " " + body, seen);
    }

    private void failed(String code, String seen) {
        check(TreeMessage.ERROR, "{\"error\":\"" + code + "\",\"detail\":\"\"}", seen);
    }

    private String reading(int number) {
        return "{\"reading\":" + (BEGIN + number) + ",\"width\":1080,\"height\":2400," + NOTES
                + ",\"nodes\":[{\"box\":[0,0,100,100]}],\"complete\":true}";
    }

    private void otherServicesGoOnWhileWeRead() {
        check(TreeMessage.READ, reading(1), ask(TreeMessage.READ, "{}"));
        check(TreeMessage.READ, reading(2), ask(TreeMessage.READ, "{}"));
        Check.same(1, UiAutomationConnection.connects);
        Check.same(UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES, UiAutomationConnection.flags);
        check(TreeMessage.REST, "{}", ask(TreeMessage.REST, "{}"));
        Check.same(null, UiAutomationConnection.current);
        Check.same(0, HandlerThread.running);
        check(TreeMessage.REST, "{}", ask(TreeMessage.REST, "{}"));
        check(TreeMessage.READ, reading(3), ask(TreeMessage.READ, "{}"));
    }

    private void aConnectionThatIsGoneIsMadeAgain() {
        ask(TreeMessage.READ, "{}");
        UiAutomationConnection.current = null;
        check(TreeMessage.READ, reading(2), ask(TreeMessage.READ, "{}"));
        Check.same(2, UiAutomationConnection.connects);
        Check.same(CONNECTED, HandlerThread.running);
    }

    private void anotherProgramHasTheConnection() {
        UiAutomationConnection.taken = true;
        failed(TreeError.BUSY, ask(TreeMessage.READ, "{}"));
        failed(TreeError.BUSY, ask(TreeMessage.MARK, "{}"));
        Check.same(0, HandlerThread.running);
        UiAutomationConnection.taken = false;
        check(TreeMessage.READ, reading(1), ask(TreeMessage.READ, "{}"));
    }

    private void aConnectionThatIsLateIsGivenBack() {
        UiAutomationConnection.late = true;
        String seen = ask(TreeMessage.READ, "{}");
        check(TreeMessage.ERROR, "{\"error\":\"failed\",\"detail\":\"java.lang.IllegalStateException\"}", seen);
        Check.same(3, UiAutomationConnection.connects);
        Check.same(0, HandlerThread.running);
        UiAutomationConnection.late = false;
        check(TreeMessage.READ, reading(1), ask(TreeMessage.READ, "{}"));
    }

    private void aPhoneWithoutWindowsIsAskedThreeTimes() {
        UiAutomation.windows.clear();
        failed(TreeError.NO_WINDOW, ask(TreeMessage.READ, "{}"));
        Check.same(3, UiAutomationConnection.connects);
        Check.same(null, UiAutomationConnection.current);
    }

    private void anAppThatHangsIsToldFromOneThatOpens() {
        page.there = false;
        failed(TreeError.STUCK, ask(TreeMessage.READ, "{}"));
        Check.that(SystemClock.now - BEGIN < 2_200, "before the host gives up");
        Check.same(1, UiAutomationConnection.connects);
        AccessibilityNodeInfo opens = new AccessibilityNodeInfo() {
            @Override
            public boolean refresh() {
                return SystemClock.now > BEGIN + 5_000;
            }
        };
        SystemClock.now = BEGIN + 4_800;
        window.root = opens;
        check(TreeMessage.READ, reading(1), ask(TreeMessage.READ, "{}"));
    }

    private void nobodyGetsALateAnswer() {
        page.editable = true;
        ask(TreeMessage.READ, "{}");
        int answers = host.wrote.size();
        send(TreeMessage.SET_TEXT, "{\"reading\":" + (BEGIN + 1) + ",\"index\":0,\"text\":\"late\"}");
        send(TreeMessage.READ, "{}");
        send(TreeMessage.REST, "{}");
        SystemClock.now += 3_000;
        Handler.runAll();
        Check.same(answers + 1, host.wrote.size());
        check(TreeMessage.REST, "{}", host.wrote.get(answers));
        Check.same(Collections.emptyList(), page.done);
        Check.same(null, UiAutomationConnection.current);
    }

    /** A field of an app that answers `ms` later. */
    private static AccessibilityNodeInfo slow(int ms, boolean own) {
        AccessibilityNodeInfo field = new AccessibilityNodeInfo() {
            @Override
            public boolean refresh() {
                SystemClock.now += ms;
                return true;
            }
        };
        field.editable = !own;
        field.input = 1;
        return field;
    }

    private void anAppThatWakesUpLateGetsNothing() {
        for (boolean own : new boolean[] {false, true}) {
            AccessibilityNodeInfo field = slow(3_500, own);
            page.children.add(field);
            ask(TreeMessage.READ, "{}");
            String with = "{\"reading\":" + (BEGIN + (own ? 2 : 1)) + ",\"index\":" + page.children.size();
            failed(TreeError.STUCK, ask(TreeMessage.SET_TEXT, with + ",\"text\":\"late\"}"));
            failed(TreeError.STUCK, ask(TreeMessage.SUBMIT, with + "}"));
            Check.same(Collections.emptyList(), field.done);
        }
        // It hangs only once it got the focus.
        AccessibilityNodeInfo field = slow(1_200, false);
        UiAutomation.focus = field;
        failed(TreeError.STUCK, ask(TreeMessage.SUBMIT, "{}"));
        Check.same(Collections.singletonList("focus"), field.done);
        Check.same(Collections.emptyList(), Services.injected);
    }

    /** The last question. */
    private void takeBack() {
        reader.ask(new BaseMessage(BaseMessage.TREE, TreeMessage.CANCEL, seq, new byte[0]));
    }

    private void whatWasTakenBackIsNotDone() {
        page.editable = page.focused = true;
        page.text = "a";
        ask(TreeMessage.READ, "{}");
        String field = "{\"reading\":" + (BEGIN + 1) + ",\"index\":0";
        int answers = host.wrote.size();
        send(TreeMessage.SET_TEXT, field + ",\"text\":\"late\"}");
        takeBack();
        send(TreeMessage.SELECT, field + ",\"all\":true}");
        takeBack();
        send(TreeMessage.SUBMIT, field + "}");
        takeBack();
        send(TreeMessage.TURN, "{\"landscape\":true}");
        takeBack();
        Handler.runAll();
        Check.same(Collections.emptyList(), page.done);
        Check.same("0", Services.userRotation);
        Check.same(answers, host.wrote.size());
        // The next one counts again. And letting go happens in any case.
        check(TreeMessage.SUBMIT, "{}", ask(TreeMessage.SUBMIT, field + "}"));
        takeBack();
        send(TreeMessage.REST, "{}");
        takeBack();
        Handler.runAll();
        check(TreeMessage.REST, "{}", host.wrote.get(host.wrote.size() - 1));
        Check.same(null, UiAutomationConnection.current);
    }

    private void whatIsTakenBackWhileAnAppHangsIsNotDone() {
        AccessibilityNodeInfo field = new AccessibilityNodeInfo() {
            @Override
            public boolean refresh() {
                takeBack();
                return true;
            }
        };
        field.editable = field.focused = true;
        field.input = 1;
        field.text = "a";
        page.children.add(field);
        ask(TreeMessage.READ, "{}");
        String with = "{\"reading\":" + (BEGIN + 1) + ",\"index\":1";
        failed(TreeError.STUCK, ask(TreeMessage.SET_TEXT, with + ",\"text\":\"late\"}"));
        failed(TreeError.STUCK, ask(TreeMessage.SELECT, with + ",\"all\":true}"));
        failed(TreeError.STUCK, ask(TreeMessage.SUBMIT, with + "}"));
        Check.same(Collections.emptyList(), field.done);
        // It takes the system a moment to be let go.
        UiAutomationConnection.disconnects = this::takeBack;
        failed(TreeError.STUCK, ask(TreeMessage.TURN, "{\"landscape\":true}"));
        UiAutomationConnection.disconnects = () -> {};
        Check.same("0", Services.userRotation);
    }

    private void readingBackEndsInTime() {
        AccessibilityNodeInfo field = slow(300, false);
        AccessibilityNodeInfo page = new AccessibilityNodeInfo(field);
        window.root = page;
        ask(TreeMessage.READ, "{}");
        long begin = SystemClock.now;
        send(TreeMessage.SET_TEXT, "{\"reading\":" + (BEGIN + 1) + ",\"index\":1,\"text\":\"a\"}");
        SystemClock.now += 1_600;
        field.kept = "old";
        Handler.runAll();
        check(TreeMessage.SET_TEXT, "{\"held\":\"old\"}", host.wrote.get(host.wrote.size() - 1));
        Check.that(SystemClock.now - begin < 2_500, "before the host gives up");
    }

    /** The system repeats what it has read until an event says that it changed. */
    private void aControlThatTellsNobodyIsReadAgain(int sdk) {
        Build.VERSION.SDK_INT = sdk;
        AccessibilityNodeInfo drawn = new AccessibilityNodeInfo() {
            private CharSequence seen;
            private int memory = -1;

            @Override
            public CharSequence getText() {
                if (memory != UiAutomation.memory) seen = text;
                memory = UiAutomation.memory;
                return seen;
            }
        };
        drawn.text = "one";
        page.children.add(drawn);
        Check.that(ask(TreeMessage.READ, "{}").contains("\"one\""), "at first");
        drawn.text = "two";
        Check.that(ask(TreeMessage.READ, "{}").contains("\"two\""), "it changed by itself");
        String now = "{\"since\":" + SystemClock.now + "}";
        // A stopwatch on the same screen says that something changed, but not this control.
        UiAutomation.listener.onAccessibilityEvent(
                new AccessibilityEvent(AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED, "com.example.notes"));
        drawn.text = "three";
        long waited = settle(now, answer -> Check.that(answer.contains("\"three\""), "after an action"));
        Check.that(waited < 800, "it heard of a change");
        Build.VERSION.SDK_INT = 33;
    }

    private void aFieldIsNamedByReadingAndPlace() {
        AccessibilityNodeInfo field = new AccessibilityNodeInfo();
        field.editable = true;
        field.input = 1;
        page.children.add(field);
        ask(TreeMessage.READ, "{}");
        String set = "{\"reading\":" + (BEGIN + 1) + ",\"index\":1,\"text\":\"你好\"}";
        check(TreeMessage.SET_TEXT, "{\"held\":\"你好\"}", ask(TreeMessage.SET_TEXT, set));
        check(TreeMessage.SUBMIT, "{}", ask(TreeMessage.SUBMIT, "{\"reading\":" + (BEGIN + 1) + ",\"index\":1}"));
        Check.same(Arrays.asList("set", "focus", "enter"), field.done);
        String select = "{\"reading\":" + (BEGIN + 1) + ",\"index\":1,\"all\":true}";
        check(TreeMessage.SELECT, "{}", ask(TreeMessage.SELECT, select));
        Check.same("select 0 2", field.done.get(3));
        field.password = true;
        check(TreeMessage.SET_TEXT, "{}", ask(TreeMessage.SET_TEXT, set));

        failed(TreeError.GONE, ask(TreeMessage.SET_TEXT, set.replace("\"index\":1", "\"index\":2")));
        ask(TreeMessage.READ, "{}");
        failed(TreeError.GONE, ask(TreeMessage.SET_TEXT, set));
        ask(TreeMessage.REST, "{}");
        failed(TreeError.GONE, ask(TreeMessage.SET_TEXT, set.replace("" + (BEGIN + 1), "" + (BEGIN + 2))));
    }

    private void theFocusedFieldIsSubmitted() {
        failed(TreeError.NO_FOCUS, ask(TreeMessage.SUBMIT, "{}"));
        UiAutomation.focus = page;
        page.editable = page.focused = true;
        check(TreeMessage.SUBMIT, "{}", ask(TreeMessage.SUBMIT, "{}"));
        Check.same(Collections.singletonList("enter"), page.done);
    }

    private void noErrorRepeatsTheText() {
        String seen = ask(TreeMessage.SET_TEXT, "{\"text\":\"secret\"");
        Check.that(seen.contains("JSONException") && !seen.contains("secret"), seen);
        Check.that(ask(99, "{}").contains("\"error\":\"failed\""), "an unknown question has an answer");
    }

    private void turningOutlivesTheConnection() {
        ask(TreeMessage.READ, "{}");
        Services.turns = 0;
        check(TreeMessage.TURN, "{\"landscape\":true}", ask(TreeMessage.TURN, "{\"landscape\":true}"));
        ask(TreeMessage.READ, "{}");
        ask(TreeMessage.REST, "{}");
        Check.same("true 1 1", Services.locked + " " + Services.userRotation + " " + Services.rotation);
        Check.same(1, Services.turns);
        Services.stubborn = true;
        check(TreeMessage.TURN, "{\"landscape\":true}", ask(TreeMessage.TURN, "{\"landscape\":false}"));
        Check.same("1", Services.userRotation);
    }

    private void theSettingsOfTheUserOutliveTheConnection() {
        // A game shows itself in landscape, though the user locked the phone to portrait.
        Services.locked = true;
        Services.rotation = 1;
        ask(TreeMessage.READ, "{}");
        ask(TreeMessage.REST, "{}");
        Check.same("true 0", Services.locked + " " + Services.userRotation);
        // The user takes the lock off while we read.
        ask(TreeMessage.READ, "{}");
        Services.locked = false;
        ask(TreeMessage.REST, "{}");
        Check.that(!Services.locked, "still off");
    }

    /** Sizes from a real phone. */
    private void windowsThatStillMoveAreNoReading() {
        AccessibilityWindowInfo moving = new AccessibilityWindowInfo() {
            @Override
            public void getBoundsInScreen(Rect to) {
                boolean there = Services.width == 1080 || SystemClock.now >= BEGIN + 400;
                to.set(there ? new Rect(0, 0, Services.width, Services.height) : new Rect(-2, -2, 1081, 1083));
            }
        };
        moving.active = true;
        moving.root = page;
        UiAutomation.windows.set(0, moving);
        ask(TreeMessage.READ, "{}");
        Check.same(BEGIN, SystemClock.now);
        Services.width = 2400;
        Services.height = 1080;
        Services.rotation = 1;
        Check.that(ask(TreeMessage.READ, "{}").contains("\"width\":2400"), "the new direction");
        Check.same(BEGIN + 400, SystemClock.now);
        // Two apps next to each other. It waits once, and not again.
        window.box = new Rect(0, 0, 1080, 1200);
        UiAutomation.windows.set(0, window);
        Services.width = 1080;
        Services.height = 2400;
        Services.rotation = 0;
        Check.that(ask(TreeMessage.READ, "{}").contains("\"complete\":true"), "nothing is missing");
        Check.same(BEGIN + 1_400, SystemClock.now);
        ask(TreeMessage.READ, "{}");
        Check.same(BEGIN + 1_400, SystemClock.now);
    }

    private void onlyChangesOfAppsCount() {
        check(TreeMessage.MARK, "{\"now\":" + BEGIN + "}", ask(TreeMessage.MARK, "{}"));
        String since = "{\"since\":" + BEGIN + "}";
        int text = AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED;
        UiAutomation.listener.onAccessibilityEvent(new AccessibilityEvent(text, "com.android.systemui"));
        UiAutomation.listener.onAccessibilityEvent(
                new AccessibilityEvent(AccessibilityEvent.TYPE_VIEW_CLICKED, "com.example.notes"));
        long waited = settle(since, answer -> check(TreeMessage.SETTLED, reading(1), answer));
        Check.that(waited >= 800, "nothing that counts was heard");
        // Long ago, as at the begin of a long press. What the end of it does is still to come.
        UiAutomation.listener.onAccessibilityEvent(new AccessibilityEvent(text, "com.example.notes"));
        SystemClock.now += 900;
        waited = settle(since, answer -> check(TreeMessage.SETTLED, reading(2), answer));
        Check.that(waited >= 250 && waited < 800, "a quiet moment after the action");
    }

    /** Asks while the clock goes on, and gives how long it took on that clock. */
    private long settle(String since, Consumer<String> check) {
        long begin = SystemClock.now;
        long start = System.nanoTime();
        AtomicBoolean done = new AtomicBoolean();
        Thread clock = new Thread(() -> {
            while (!done.get()) {
                SystemClock.now = begin + (System.nanoTime() - start) / 1_000_000;
                Thread.yield();
            }
        });
        clock.start();
        try {
            check.accept(ask(TreeMessage.SETTLED, since));
        } finally {
            done.set(true);
            join(clock);
        }
        return SystemClock.now - begin;
    }

    private static void join(Thread thread) {
        try {
            thread.join();
        } catch (InterruptedException e) {
            throw new AssertionError(e);
        }
    }
}
