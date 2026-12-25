package android.os;

public class SystemClock {
    public static long now = 1_000;

    public static long uptimeMillis() {
        return now;
    }
}
