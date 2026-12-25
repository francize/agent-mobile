package android.os;

public class SystemClock {
    public static volatile long now = 1_000;

    public static long uptimeMillis() {
        return now;
    }

    public static void sleep(long ms) {
        now += ms;
    }
}
