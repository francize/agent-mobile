package android.app;

import android.content.Context;

/** The way to a context for a program that is no app. */
public class ActivityThread {
    ActivityThread() {}

    public Context getSystemContext() {
        return new Context();
    }
}
