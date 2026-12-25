package android.graphics;

public class Rect {
    public int left;
    public int top;
    public int right;
    public int bottom;

    public Rect() {}

    public Rect(int left, int top, int right, int bottom) {
        this.left = left;
        this.top = top;
        this.right = right;
        this.bottom = bottom;
    }

    public void set(Rect from) {
        left = from.left;
        top = from.top;
        right = from.right;
        bottom = from.bottom;
    }

    public boolean contains(Rect other) {
        return left < right && top < bottom && left <= other.left && top <= other.top && right >= other.right
                && bottom >= other.bottom;
    }

    @Override
    public boolean equals(Object other) {
        if (!(other instanceof Rect)) return false;
        Rect to = (Rect) other;
        return left == to.left && top == to.top && right == to.right && bottom == to.bottom;
    }

    @Override
    public int hashCode() {
        return left ^ top ^ right ^ bottom;
    }
}
