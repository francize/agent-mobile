package agentmobile;

import android.os.IBinder;
import java.lang.reflect.Method;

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
}
