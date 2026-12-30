package agentmobile;

final class VirtualTree {
    static String read(Screen screen, Automation automation, AppNames names, long reading, long limit) {
        return "{\"virtual\":true}";
    }
    static boolean fill(Screen screen, Automation automation, String text, Patience host, Input input) { return false; }
}
