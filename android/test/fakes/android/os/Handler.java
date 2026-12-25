package android.os;

import java.util.ArrayDeque;

/** Does nothing by itself, so that a test can let time pass before it. */
public class Handler {
    private static final ArrayDeque<Runnable> waiting = new ArrayDeque<>();

    public Handler(Looper looper) {}

    public boolean post(Runnable next) {
        return waiting.add(next);
    }

    public static void runAll() {
        while (!waiting.isEmpty()) waiting.remove().run();
    }
}
