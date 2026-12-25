package agentmobile;

/** What the system does with it on its own. */
public final class RotationOfThePhone {
    /** Remembers what the display shows, and later puts that into the settings. */
    public static Runnable keep() {
        boolean locked = Services.locked;
        int shown = Services.rotation;
        return () -> {
            if (locked) new Services.WindowManager().freezeRotation(shown, "system");
            else new Services.WindowManager().thawRotation("system");
        };
    }
}
