package android.os;

public class HandlerThread {
    public static int running;

    public HandlerThread(String name) {}

    public void start() {
        running++;
    }

    public Looper getLooper() {
        return new Looper();
    }

    public boolean quit() {
        running--;
        return true;
    }

    public boolean quitSafely() {
        return quit();
    }
}
