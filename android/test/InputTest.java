package agentmobile;

import java.util.Arrays;

/** What reaches the phone, without a phone. test/fakes stands in for Android. */
public final class InputTest {
    public static void main(String[] args) throws Exception {
        aTapAndADrag();
        aTouchOnAnOldPictureIsRefused();
        turningEndsTheGestureWithoutATap();
        theSecondPictureLeavesTheFingerAlone();
        halfATurnCountsToo();
        aRefusedTouchLeavesNothingDown();
        aFingerOfADeadProcessIsCancelled();
        aKeyIsPressedOnce();
        sameSizeOnAnotherDisplayIsNotTheSameTarget();
        readOnlyDisplayNeverInjects();
        System.out.println("InputTest: 10 passed");
    }

    private static void sameSizeOnAnotherDisplayIsNotTheSameTarget() throws Exception {
        Input input = input();
        int main = input.show().turn;
        Desktop.state = new int[]{9, 1, 1, 0};
        check(!input.touchDown(main, 0.4f, 0.4f), "stale main");
        int desktop = input.show().turn;
        Desktop.acts = false;
        check(!input.touchDown(desktop, 0.4f, 0.4f, true), "locked phone");
        Desktop.acts = true;
        int taps = Desktop.taps;
        check(input.touchDown(desktop, 0.4f, 0.4f, true), "agent on the desktop");
        input.touchUp(0.4f, 0.4f);
        check(Desktop.taps == taps + 1, "an agent opens an app");
        check(input.touchDown(desktop, 0.4f, 0.4f), "desktop");
        input.touchUp(0.4f, 0.4f);
        saw();
        Desktop.state = new int[]{9, 2, 0, 0};
        int app = input.show().turn;
        check(!input.mainInput(-1) && !input.mainInput(main), "no paste");
        check(input.touchDown(app, 0.4f, 0.4f, true), "agent in any app");
        input.touchUp(0.4f, 0.4f);
        saw("down 432,960", "up 432,960");
        check(input.touchDown(app, 0.4f, 0.4f), "app");
        check(Services.injectedDisplay == 9, "nonzero target");
        Desktop.state = new int[]{0, 3, 0, 0x040000};
        int current = input.show().turn;
        check(Services.injectedDisplay == 9, "cancel on old target");
        check(!input.mainInput(-1) && !input.mainInput(main) && input.mainInput(current), "bound main");
        Desktop.state = new int[4];
    }

    private static void readOnlyDisplayNeverInjects() throws Exception {
        Input input = input();
        Desktop.state = new int[]{8, 1, 0, 0x840000};
        int turn = input.show().turn;
        check(turn == 0xc40001, "fallback display flags");
        check(!input.touchDown(turn, .5f, .5f), "read-only");
        check(!input.select(turn, "back"), "no global back");
        check(!input.mainInput(turn), "no global input");
        saw();
        Desktop.state = new int[4];
    }

    private static Input input() throws Exception {
        Services.injected.clear();
        Services.refuses = false;
        turn(1080, 2400, 0);
        return new Input();
    }

    private static void turn(int width, int height, int rotation) {
        Services.width = width;
        Services.height = height;
        Services.rotation = rotation;
    }

    private static void aTapAndADrag() throws Exception {
        Input input = input();
        check(!input.touchDown(0, 0.5f, 0.5f), "there is no picture yet");
        int turn = input.show().turn;
        check(input.touchDown(turn, 0, 0), "pressed");
        input.touchMove(0.5f, 0.5f);
        input.touchUp(2, -1);
        input.touchMove(0.1f, 0.1f);
        input.touchUp(0.1f, 0.1f);
        input.cancel();
        saw("down 0,0", "move 540,1200", "up 1079,0");
    }

    private static void aTouchOnAnOldPictureIsRefused() throws Exception {
        Input input = input();
        int old = input.show().turn;
        turn(2400, 1080, 1);
        check(!input.touchDown(old, 0.5f, 0.5f), "the encoder has not noticed the turn yet");
        int next = input.show().turn;
        check(!input.touchDown(old, 0.5f, 0.5f), "aimed at the old picture");
        input.touchMove(0.6f, 0.6f);
        input.touchUp(0.6f, 0.6f);
        saw();
        check(input.touchDown(next, 1, 1), "aimed at the new one");
        saw("down 2399,1079");
    }

    private static void turningEndsTheGestureWithoutATap() throws Exception {
        Input input = input();
        input.touchDown(input.show().turn, 0.5f, 0.5f);
        turn(2400, 1080, 1);
        input.show();
        input.touchUp(0.5f, 0.5f);
        saw("down 540,1200", "cancel 540,1200");
    }

    private static void theSecondPictureLeavesTheFingerAlone() throws Exception {
        Input input = input();
        int turn = input.show().turn;
        input.touchDown(turn, 0.5f, 0.5f);
        check(input.show().turn == turn, "both pictures have one turn");
        input.touchMove(0.5f, 1);
        saw("down 540,1200", "move 540,2399");
    }

    private static void halfATurnCountsToo() throws Exception {
        Input input = input();
        turn(2400, 1080, 1);
        int old = input.show().turn;
        turn(2400, 1080, 3);
        check(input.show().turn != old, "the size is the same, the screen is not");
        check(!input.touchDown(old, 0.5f, 0.5f), "aimed at the old picture");
    }

    private static void aRefusedTouchLeavesNothingDown() throws Exception {
        Input input = input();
        int turn = input.show().turn;
        Services.refuses = true;
        check(!input.touchDown(turn, 0.5f, 0.5f), "the system refused");
        Services.refuses = false;
        input.touchMove(0.6f, 0.6f);
        input.cancel();
        saw("down 540,1200");
    }

    private static void aFingerOfADeadProcessIsCancelled() throws Exception {
        Input input = input();
        input.cancelStale();
        input.cancel();
        saw("cancel 0,0");
    }

    private static void aKeyIsPressedOnce() throws Exception {
        Input input = input();
        check(input.key(4), "pressed");
        saw("key 4 down", "key 4 up");
        Services.refuses = true;
        check(!input.key(4), "the system refused");
    }

    private static void saw(String... expected) {
        check(Services.injected.equals(Arrays.asList(expected)),
                "expected " + Arrays.toString(expected) + ", saw " + Services.injected);
    }

    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }
}
