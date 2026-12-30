package agentmobile;

import android.os.Build;
import android.os.SystemClock;
import android.view.accessibility.AccessibilityNodeInfo;
import java.util.Arrays;
import java.util.Collections;

/** Text for a field, the Return key and the rotation, without a phone. */
public final class TypingTest {
    private static final int TEXT = 1;
    private static final int NUMBER = 2;
    private static final Patience LATER = new Patience(Long.MAX_VALUE);

    public static void main(String[] args) throws Exception {
        howTextGetsIntoAField();
        passwordsStayPasswordsWhenTheyAreShown();
        whatTheFieldHoldsIsReadBack();
        aPageAnswersLater();
        aRefusedTextChangesNothing();
        aNumberFieldMayHoldOtherLetters();
        whereAPasteGoes();
        submittingFocusesFirstAndPressesOnce();
        turningAndWhatStaysBehind();
        anAppThatStaysAsItIsHidesHowThePhoneIsTurned();
        virtualEditsRefuseUncertainOrOccupiedFields();
        System.out.println("TypingTest: 11 passed");
    }

    private static AccessibilityNodeInfo field(int input) {
        AccessibilityNodeInfo field = new AccessibilityNodeInfo();
        field.editable = true;
        field.input = input;
        return field;
    }

    private static void virtualEditsRefuseUncertainOrOccupiedFields() throws Exception {
        AccessibilityNodeInfo f = field(TEXT);
        f.focused = true;
        Check.that(!Typing.fillEmpty(f, f.app, "Test", LATER), "unknown content");
        f.hint = "type here";
        Check.that(!Typing.fillEmpty(f, "another.app", "Test", LATER), "wrong package");
        f.focused = false;
        Check.that(!Typing.fillEmpty(f, f.app, "Test", LATER), "focus gone");
        f.focused = true;
        f.password = true;
        Check.that(!Typing.fillEmpty(f, f.app, "Test", LATER), "password");
        f.password = false;
        Check.that(Typing.fillEmpty(f, f.app, "你好", LATER), "empty field");
        Check.that(!Typing.fillEmpty(f, f.app, "replace", LATER), "occupied");
        Check.same("你好", Typing.held(f));
    }

    private static void howTextGetsIntoAField() {
        Check.same(Field.SET, Field.of(true, true, true, false, TEXT));
        Check.same(Field.SET, Field.of(true, true, true, true, TEXT));
        Check.same(Field.SET, Field.of(true, true, true, false, 0));
        Check.same(Field.SET_NUMBER, Field.of(true, true, true, false, NUMBER | 0x2000));
        Check.same(Field.PASTE, Field.of(true, true, true, true, 0));
        Check.same(Field.PASTE, Field.of(true, false, true, false, TEXT));
        Check.same(Field.SET, Field.of(true, false, false, false, TEXT));
        Check.same(null, Field.of(false, false, true, false, 0));
        Check.that(Field.SET_NUMBER.accepts("-12.5") && Field.SET_NUMBER.accepts(""), "numbers");
        Check.that(!Field.SET_NUMBER.accepts("12a") && !Field.SET_NUMBER.accepts("一"), "no numbers");
        Check.that(Field.SET.accepts("你好 👋"), "anything");
    }

    private static void passwordsStayPasswordsWhenTheyAreShown() {
        Check.that(Field.isPassword(true, 0), "dots");
        for (int input : new int[] {0x81, 0x91, 0xE1, 0x12}) Check.that(Field.isPassword(false, input), "" + input);
        for (int input : new int[] {0, 0x1, 0x21, 0x2, 0x3}) Check.that(!Field.isPassword(false, input), "" + input);
    }

    private static void whatTheFieldHoldsIsReadBack() throws Exception {
        AccessibilityNodeInfo field = field(TEXT);
        field.hint = "Name";
        Check.same("你好 👋", Typing.set(field, "你好 👋", LATER));
        Check.same("", Typing.set(field, "", LATER));
        AccessibilityNodeInfo loud = new AccessibilityNodeInfo() {
            @Override
            protected CharSequence accept(CharSequence next) {
                return next.toString().toUpperCase();
            }
        };
        loud.editable = true;
        loud.input = TEXT;
        Check.same("ABC", Typing.set(loud, "abc", LATER));
        AccessibilityNodeInfo password = field(TEXT | 0x80);
        Check.same(null, Typing.set(password, "secret", LATER));
        Check.same(Collections.singletonList("set"), password.done);
    }

    private static void aPageAnswersLater() throws Exception {
        for (int late : new int[] {300, 5_000}) {
            long begin = SystemClock.now;
            AccessibilityNodeInfo slow = new AccessibilityNodeInfo() {
                @Override
                public CharSequence getText() {
                    return SystemClock.now - begin < late ? "old" : super.getText();
                }
            };
            slow.editable = true;
            slow.input = TEXT;
            Check.same(late == 300 ? "new" : "old", Typing.set(slow, "new", LATER));
            Check.that(SystemClock.now - begin < 900, "it does not wait for ever");
        }
    }

    private static void aRefusedTextChangesNothing() throws Exception {
        AccessibilityNodeInfo disabled = field(TEXT);
        disabled.enabled = false;
        AccessibilityNodeInfo gone = field(TEXT);
        gone.there = false;
        AccessibilityNodeInfo own = field(TEXT);
        own.takesText = false;
        AccessibilityNodeInfo number = field(NUMBER);
        AccessibilityNodeInfo label = new AccessibilityNodeInfo();
        Check.fails(TreeError.DISABLED, () -> Typing.set(disabled, "a", LATER));
        Check.fails(TreeError.GONE, () -> Typing.set(gone, "a", LATER));
        Check.fails(TreeError.PASTE_ONLY, () -> Typing.set(own, "a", LATER));
        Check.fails(TreeError.NUMBERS_ONLY, () -> Typing.set(number, "12a", LATER));
        Check.fails(TreeError.NO_FIELD, () -> Typing.set(label, "a", LATER));
        for (AccessibilityNodeInfo each : Arrays.asList(disabled, gone, own, number, label)) {
            Check.same(Collections.emptyList(), each.done);
        }
    }

    /** What is there already came from the app or from its keyboard. */
    private static void aNumberFieldMayHoldOtherLetters() throws Exception {
        for (String held : new String[] {"12/", "1 234", "€ "}) {
            AccessibilityNodeInfo field = field(NUMBER);
            field.text = held;
            Check.same(held + "5", Typing.set(field, held + "5", LATER));
            Check.fails(TreeError.NUMBERS_ONLY, () -> Typing.set(field, held + "5a", LATER));
            Check.same("7", Typing.set(field, "7", LATER));
            Check.fails(TreeError.NUMBERS_ONLY, () -> Typing.set(field, held, LATER));
            Check.same(Arrays.asList("set", "set"), field.done);
        }
    }

    private static void whereAPasteGoes() throws Exception {
        AccessibilityNodeInfo field = field(0);
        field.takesText = false;
        field.text = "你好 👋";
        Check.fails(TreeError.NO_FOCUS, () -> Typing.select(field, true, LATER));
        Check.same(Collections.emptyList(), field.done);
        field.focused = true;
        Typing.select(field, true, LATER);
        Typing.select(field, false, LATER);
        Check.same(Arrays.asList("select 0 5", "select 5 5"), field.done);
        // What asks for something is not content.
        field.text = "";
        field.hint = "Notes";
        Typing.select(field, true, LATER);
        Check.same("select 0 0", field.done.get(2));
        // An editor that does not tell its text may hold a draft. An empty selection would not be all of it.
        field.hint = null;
        for (String unknown : new String[] {null, ""}) {
            field.text = unknown;
            for (boolean all : new boolean[] {true, false}) {
                Check.fails(TreeError.REFUSED, () -> Typing.select(field, all, LATER));
            }
        }
        Check.same(3, field.done.size());
        field.text = "a";
        field.selects = false;
        Check.fails(TreeError.REFUSED, () -> Typing.select(field, true, LATER));
    }

    private static void submittingFocusesFirstAndPressesOnce() throws Exception {
        Services.injected.clear();
        Services.refuses = false;
        Input input = new Input();
        AccessibilityNodeInfo field = field(TEXT);
        Typing.submit(field, input, LATER);
        Check.same(Arrays.asList("focus", "enter"), field.done);
        Typing.submit(field, input, LATER);
        Check.same(Arrays.asList("focus", "enter", "enter"), field.done);
        Check.same(Collections.emptyList(), Services.injected);

        AccessibilityNodeInfo own = new AccessibilityNodeInfo();
        Typing.submit(own, input, LATER);
        Check.same(Collections.singletonList("focus"), own.done);
        Check.same(Arrays.asList("key 66 down", "key 66 up"), Services.injected);

        Services.injected.clear();
        Build.VERSION.SDK_INT = 29;
        Typing.submit(field, input, LATER);
        Build.VERSION.SDK_INT = 33;
        Check.same(Arrays.asList("key 66 down", "key 66 up"), Services.injected);

        Services.injected.clear();
        AccessibilityNodeInfo shy = field(TEXT);
        shy.canFocus = false;
        Check.fails(TreeError.NO_FOCUS, () -> Typing.submit(shy, input, LATER));
        Check.same(Collections.singletonList("focus"), shy.done);
        Check.same(Collections.emptyList(), Services.injected);
    }

    private static void phone(int width, int height, boolean locked, String user, boolean stubborn) {
        Services.width = width;
        Services.height = height;
        Services.rotation = 0;
        Services.locked = locked;
        Services.userRotation = user;
        Services.stubborn = stubborn;
    }

    private static void turningAndWhatStaysBehind() throws Exception {
        phone(1080, 2400, false, "0", false);
        Check.that(!Rotation.turn(false, LATER), "it shows portrait already");
        Check.that(!Services.locked, "so nothing was changed");
        Check.that(Rotation.turn(true, LATER), "landscape");
        Check.same("true 1", Services.locked + " " + Services.userRotation);
        Check.that(!Rotation.turn(false, LATER), "portrait again");

        // An app that only knows portrait. The settings of the user stay.
        for (boolean locked : new boolean[] {false, true}) {
            phone(1080, 2400, locked, "0", true);
            Check.that(!Rotation.turn(true, LATER), "it stays in portrait");
            Check.same(locked, Services.locked);
            if (locked) Check.same("0", Services.userRotation);
        }

        // A tablet lies in landscape when it is not turned.
        phone(2000, 1200, false, "0", false);
        Check.that(!Rotation.turn(false, LATER), "portrait");
        Check.same("1", Services.userRotation);

        // What is put back is the setting, not what the app in front shows.
        phone(1080, 2400, true, "0", true);
        Services.rotation = 1;
        Rotation before = Rotation.now();
        Services.userRotation = "1";
        before.restore();
        Check.same("true 0", Services.locked + " " + Services.userRotation);
    }

    private static void anAppThatStaysAsItIsHidesHowThePhoneIsTurned() throws Exception {
        phone(1080, 2400, true, "1", true);
        Check.that(!Rotation.turn(false, LATER), "it shows portrait, as before");
        Check.same("true 0", Services.locked + " " + Services.userRotation);
        // A game, on a phone that the user locked to portrait.
        phone(2400, 1080, true, "0", true);
        Services.rotation = 1;
        Check.that(Rotation.turn(true, LATER), "it shows landscape, as before");
        Check.same("true 1", Services.locked + " " + Services.userRotation);
        // Upside down is portrait too. And without a lock the phone lies as it lies.
        phone(1080, 2400, true, "2", true);
        Check.that(!Rotation.turn(false, LATER), "portrait");
        Check.same("2", Services.userRotation);
        phone(1080, 2400, false, "1", true);
        Check.that(!Rotation.turn(false, LATER), "portrait");
        Check.that(!Services.locked, "nothing was changed");
    }
}
