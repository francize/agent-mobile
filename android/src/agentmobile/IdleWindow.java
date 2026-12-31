package agentmobile;

/** One pending action. No input is injected while the phone is busy. */
final class IdleWindow {
    static final long AGENT_MS = 20_000;
    static final long QUIET_MS = 750;
    private final long deadline;
    private long since = -1;
    private boolean notified;

    IdleWindow(long start, long budget) { deadline = start + budget; }

    long since(long now) { return since < 0 ? now - 150 : since; }
    boolean expired(long now) { return now >= deadline; }
    boolean ready(long sampled, boolean idle) {
        if (expired(sampled)) return false;
        if (!idle) since = -1;
        else if (since < 0) since = sampled;
        return since >= 0 && sampled - since >= QUIET_MS;
    }

    boolean notifyBusy() {
        if (notified) return false;
        notified = true;
        return true;
    }
}
