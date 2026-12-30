package agentmobile;
final class Desktop {
    static DraftFocus focus(Screen screen) { return null; }
    static void interrupt() {}
    static int[] state = {0, 0, 0, 0};
    static int[] target() { return state; }
    static boolean canTap(Screen screen, float x, float y) { return false; }
    static void tap(Screen screen, float x, float y, boolean hold) {}
    static boolean command(String command) { return false; }
}
