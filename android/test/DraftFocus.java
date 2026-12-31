package agentmobile;
final class DraftFocus {
    boolean back(java.util.function.BooleanSupplier action) { return action.getAsBoolean(); }
    boolean down(float x, float y, java.util.function.BooleanSupplier permission) { return false; }
    void up(float x, float y) {}
    void interrupt() {}
}
