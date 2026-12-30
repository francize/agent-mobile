package agentmobile;

import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.os.Looper;
import android.util.Log;

/** Runs as the shell user under app_process, for one connection. args: socket name, ["stale" or "virtual"]. */
public final class Agent {
    static final String TAG = "agent-mobile";
    private static final long NOBODY_CAME_MS = 10_000;

    @SuppressWarnings("deprecation") // The system prepares it only for apps.
    public static void main(String[] args) throws Exception {
        Thread.setDefaultUncaughtExceptionHandler((thread, e) -> quit("uncaught", e));
        // From Android 15 on, reading the controls of the screen needs a main looper.
        Looper.prepareMainLooper();
        Input input = new Input();
        // The last process died while it held a finger. The system still shows it as down.
        if (args.length > 1 && args[1].equals("stale")) input.cancelStale();
        LocalSocket host = accept(args[0]);
        int uid = host.getPeerCredentials().getUid();
        if (uid != 0 && uid != 2000) quit("refused uid " + uid, null);
        if (args.length > 1 && args[1].equals("virtual")) Desktop.command("virtual");
        RecordClient client = new RecordClient(host, input, new Clipboard(input));
        new Thread(() -> {
            client.run();
            quit("host left", null);
        }, "reader").start();
        Looper.loop();
    }

    /** Only one client ever: the name is free again as soon as it is there. */
    private static LocalSocket accept(String name) throws Exception {
        LocalServerSocket server = new LocalServerSocket(name);
        Thread timer = new Thread(() -> {
            try {
                Thread.sleep(NOBODY_CAME_MS);
            } catch (InterruptedException connected) {
                return;
            }
            quit("nobody came", null);
        });
        timer.start();
        LocalSocket host = server.accept();
        timer.interrupt();
        server.close();
        return host;
    }

    static void quit(String why, Throwable e) {
        Log.i(TAG, "exit: " + why, e);
        Runtime.getRuntime().halt(0);
    }
}
