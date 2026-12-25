package agentmobile;

import android.os.IBinder;
import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.TimeUnit;

/** The system's own interfaces. They are not in the public SDK, so they are found by name. */
final class Services {
    static Object get(String service, String type) throws ReflectiveOperationException {
        IBinder binder = (IBinder) Class.forName("android.os.ServiceManager")
                .getMethod("getService", String.class).invoke(null, service);
        return Class.forName(type + "$Stub").getMethod("asInterface", IBinder.class).invoke(null, binder);
    }

    static Method method(Object service, String name) throws NoSuchMethodException {
        for (Method method : service.getClass().getMethods()) {
            if (method.getName().equals(name)) return method;
        }
        throw new NoSuchMethodException(name);
    }

    /** One of the system settings. The service behind them wants a context, the shell command does not. */
    static String setting(String name) throws IOException, InterruptedException {
        Process get = new ProcessBuilder("settings", "get", "system", name).start();
        try {
            if (!get.waitFor(1, TimeUnit.SECONDS)) throw new IOException("the settings do not answer");
            return new BufferedReader(new InputStreamReader(get.getInputStream(), StandardCharsets.UTF_8)).readLine();
        } finally {
            get.destroy();
        }
    }
}
