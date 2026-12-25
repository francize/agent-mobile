package android.view;

public class MotionEvent extends InputEvent {
    public static final int ACTION_DOWN = 0;
    public static final int ACTION_UP = 1;
    public static final int ACTION_MOVE = 2;
    public static final int ACTION_CANCEL = 3;
    public static final int TOOL_TYPE_FINGER = 1;
    private static final String[] NAMES = {"down", "up", "move", "cancel"};
    private String text;

    public static class PointerProperties {
        public int id = -1;
        public int toolType;
    }

    public static class PointerCoords {
        public float x;
        public float y;
        public float pressure;
        public float size;
    }

    public static MotionEvent obtain(long down, long at, int action, int count, PointerProperties[] fingers,
            PointerCoords[] points, int meta, int buttons, float xPrecision, float yPrecision, int device, int edges,
            int source, int flags) {
        if (fingers[0].id < 0) throw new IllegalArgumentException("a finger needs an id");
        MotionEvent event = new MotionEvent();
        event.text = NAMES[action] + " " + Math.round(points[0].x) + "," + Math.round(points[0].y);
        return event;
    }

    public void recycle() {}

    @Override
    public String toString() {
        return text;
    }
}
