package agentmobile;

import java.util.Objects;

final class Check {
    interface Step {
        void run() throws Exception;
    }

    static void that(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    static void same(Object expected, Object seen) {
        that(Objects.equals(expected, seen), "expected " + expected + ", saw " + seen);
    }

    static void fails(String code, Step step) throws Exception {
        try {
            step.run();
        } catch (TreeError e) {
            same(code, e.code);
            return;
        }
        throw new AssertionError("expected the error " + code);
    }
}
