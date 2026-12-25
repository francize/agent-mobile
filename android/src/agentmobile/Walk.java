package agentmobile;

import android.os.SystemClock;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;

/**
 * Puts trees into one list, parents before their children. It never recurses, and it asks for one child at a time:
 * an app without an end to its tree costs the budget and not the stack, and what was read by then stays.
 */
final class Walk<N> {
    interface Source<N> {
        int children(N of);

        /** null: it is not there, or nobody can see it. */
        N child(N of, int index);
    }

    static final int NODES = 5_000;

    final List<N> nodes = new ArrayList<>();
    /** For each node the place of its parent in `nodes`. A root has -1. */
    final List<Integer> parents = new ArrayList<>();
    private final Source<N> source;
    private final long limit;
    private boolean complete = true;

    /** limit: a time of SystemClock.uptimeMillis. */
    Walk(Source<N> source, long limit) {
        this.source = source;
        this.limit = limit;
    }

    /** False: something is missing. */
    boolean isComplete() {
        return complete;
    }

    void miss() {
        complete = false;
    }

    /** The first root is always taken, so that a slow app still shows something. */
    void add(N root) {
        if (!nodes.isEmpty() && isFull()) return;
        ArrayDeque<int[]> open = new ArrayDeque<>();
        open.push(put(root, -1));
        while (!open.isEmpty()) {
            int[] top = open.peek();
            N from = nodes.get(top[0]);
            if (top[1] >= source.children(from)) {
                open.pop();
                continue;
            }
            if (isFull()) return;
            N child = source.child(from, top[1]++);
            if (child != null) open.push(put(child, top[0]));
        }
    }

    /** Puts the last tree first. Each one stays as it is. */
    void reverse() {
        List<N> of = new ArrayList<>(nodes);
        List<Integer> places = new ArrayList<>(parents);
        nodes.clear();
        parents.clear();
        for (int end = of.size(), begin; end > 0; end = begin) {
            begin = places.subList(0, end).lastIndexOf(-1);
            int moved = nodes.size() - begin;
            nodes.addAll(of.subList(begin, end));
            for (int parent : places.subList(begin, end)) parents.add(parent < 0 ? -1 : parent + moved);
        }
    }

    private boolean isFull() {
        if (nodes.size() < NODES && SystemClock.uptimeMillis() <= limit) return false;
        miss();
        return true;
    }

    /** Its place, and the child to ask for next. */
    private int[] put(N node, int parent) {
        nodes.add(node);
        parents.add(parent);
        return new int[] {nodes.size() - 1, 0};
    }
}
