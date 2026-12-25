package android.app;

import agentmobile.RotationOfThePhone;

/** The side of the system. It takes one program at a time. */
public class UiAutomationConnection implements IUiAutomationConnection {
    /** Another program has it. */
    public static boolean taken;
    /** The next ones are taken, but nobody hears of it in time. */
    public static boolean late;
    public static UiAutomationConnection current;
    public static int connects;
    public static int flags;
    /** Happens while a program lets go. */
    public static Runnable disconnects = () -> {};
    private Runnable rotation;

    void connect(int flags) {
        if (taken || current != null) throw new IllegalStateException("UiAutomationService X already registered!");
        current = this;
        connects++;
        UiAutomationConnection.flags = flags;
        rotation = RotationOfThePhone.keep();
        if (late) throw new IllegalStateException("Error while connecting");
    }

    public void disconnect() {
        if (current != this) throw new IllegalStateException("Already disconnected.");
        current = null;
        rotation.run();
        disconnects.run();
    }
}
