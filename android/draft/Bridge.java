package run.agentmobile.draft;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.net.Uri;
import android.os.Binder;
import android.os.Bundle;
import android.os.IBinder;
import android.os.SystemClock;

/** A one-shot capability. Only the adb shell may bind it. No text travels in intents or argv. */
public final class Bridge extends ContentProvider {
    private static IBinder ticket;
    private static long deadline;
    private static int display;

    @Override public Bundle call(String method, String arg, Bundle extras) {
        if (Binder.getCallingUid() != 2000 || !"prepare".equals(method)) throw new SecurityException();
        synchronized (Bridge.class) {
            display = extras.getInt("display", -1);
            ticket = extras.getBinder("ticket");
            deadline = SystemClock.uptimeMillis() + 1200;
        }
        return new Bundle();
    }

    static synchronized IBinder take(int id) {
        if (id <= 0 || display != id || SystemClock.uptimeMillis() >= deadline) return null;
        IBinder result = ticket;
        ticket = null;
        return result;
    }

    public boolean onCreate() { return true; }
    public Cursor query(Uri u, String[] p, String s, String[] a, String o) { return null; }
    public Uri insert(Uri u, ContentValues v) { return null; }
    public int update(Uri u, ContentValues v, String s, String[] a) { return 0; }
    public int delete(Uri u, String s, String[] a) { return 0; }
    public String getType(Uri u) { return null; }
}
