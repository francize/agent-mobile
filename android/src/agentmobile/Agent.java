package agentmobile;

import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.util.Log;

/** Runs as the shell user under app_process, for one connection. args: socket name, ["stale"]. */
public final class Agent {
    static final String TAG = "agent-mobile";
    private static final long NOBODY_CAME_MS = 10_000;

    public static void main(String[] args) throws Exception {
        Thread.setDefaultUncaughtExceptionHandler((thread, e) -> quit("uncaught", e));
        Input input = new Input();
        // The last process died while it held a finger. The system still shows it as down.
        if (args.length > 1) input.cancelStale();
        LocalSocket host = accept(args[0]);
        int uid = host.getPeerCredentials().getUid();
        if (uid != 0 && uid != 2000) quit("refused uid " + uid, null);
        RecordClient client = new RecordClient(host, input, new Clipboard(input));
        client.run();
        quit("host left", null);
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
