package agentmobile;

import android.os.SystemClock;

/**
 * Finds the moment to look at the screen after an action. The events of the system only say when to look. They are
 * not the answer: a control that an app draws itself sends none, and a clock sends them all the time.
 */
final class Calm {
    static final long FIRST_MS = 800;
    static final long QUIET_MS = 250;

    /** Of the last change that was heard. */
    private long last = Long.MIN_VALUE;

    synchronized void changed(long at) {
        last = at;
        notifyAll();
    }

    /** Waits for the first change after `mark`, and then until nothing changes. Ends at `limit` in any case. */
    synchronized void await(long mark, long limit) throws InterruptedException {
        long begin = SystemClock.uptimeMillis();
        while (true) {
            long left = until(mark, begin, limit) - SystemClock.uptimeMillis();
            if (left <= 0) return;
            wait(left);
        }
    }

    /**
     * When to look, unless something else happens before. At `begin` the action is over. What changed during a long
     * press or a drawing says nothing about what lifting the finger does, so the quiet starts then at the earliest.
     */
    long until(long mark, long begin, long limit) {
        return Math.min(limit, last >= mark ? Math.max(last, begin) + QUIET_MS : begin + FIRST_MS);
    }
}
