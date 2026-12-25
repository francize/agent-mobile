package agentmobile;

import android.os.SystemClock;

/** How long the host waits for one answer. After that, nothing may be done to the phone for it any more. */
final class Patience {
    /** On SystemClock.uptimeMillis. */
    final long end;
    /** Comes from another thread, while an app that hangs holds up ours. */
    private volatile boolean isTakenBack;

    Patience(long end) {
        this.end = end;
    }

    void takeBack() {
        isTakenBack = true;
    }

    boolean isOver() {
        return isTakenBack || SystemClock.uptimeMillis() > end;
    }
}
