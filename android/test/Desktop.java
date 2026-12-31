package agentmobile;
final class Desktop {
    static DraftFocus focus(Screen screen) { return null; }
    static boolean acts = true;
    static int taps;
    static boolean mayAct(Screen screen) { return acts && screen.displayId > 0; }
    static boolean navigate(Screen screen, String action) { return false; }
    static String desktopTree(Screen screen, long reading) { return null; }
    static void interrupt() {}
    static int[] state = {0, 0, 0, 0};
    static int[] target() { return state; }
    static void tap(Screen screen, float x, float y, boolean hold) { taps++; }
    static boolean command(String command) { return false; }
}
