package agentmobile;

import java.nio.ByteBuffer;

public final class IdleWindowTest {
    private static void check(boolean ok) {
        if (!ok) throw new AssertionError();
    }

    public static void main(String[] args) {
        IdleWindow wait = new IdleWindow(0, IdleWindow.AGENT_MS);
        check(wait.notifyBusy() && !wait.notifyBusy());
        check(!wait.ready(10000, false));
        check(!wait.ready(11000, true));
        check(!wait.ready(11749, true));
        check(!wait.ready(11750, false));
        check(!wait.ready(13000, true));
        check(wait.since(13500) == 13000 && wait.ready(13750, true));
        check(wait.expired(20000) && !wait.ready(20000, true));

        int stride = 928 * 4;
        ByteBuffer screen = ByteBuffer.allocate(stride * 1600);
        DraftView blank = new DraftView(screen, stride);
        check(!blank.sameTarget(blank, .5f));
        screen.putInt(24 * stride + 130 * 4, -1);
        DraftView list = new DraftView(screen, stride);
        screen.putInt(800 * stride + 212 * 4, -1);
        DraftView moved = new DraftView(screen, stride);
        check(!list.sameTarget(moved, .5f) && list.sameTarget(moved, .25f));
        screen.putInt(24 * stride + 130 * 4, -2);
        check(!moved.sameTarget(new DraftView(screen, stride), .25f));
        screen.put(1524 * stride + 767 * 4 + 1, (byte) 176);
        DraftView draft = new DraftView(screen, stride);
        check(draft.send && !moved.send);
        screen.put(1524 * stride + 302 * 4 + 1, (byte) 185);
        check(draft.sameTarget(new DraftView(screen, stride), .95f));
        screen.putInt(1524 * stride + 200 * 4, -1);
        check(!draft.sameTarget(new DraftView(screen, stride), .95f));
        System.out.println("IdleWindowTest: passed");
    }
}
