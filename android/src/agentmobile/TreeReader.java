package agentmobile;

import android.os.Handler;
import android.os.HandlerThread;
import android.os.SystemClock;
import android.util.Log;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.io.IOException;
import java.lang.reflect.InvocationTargetException;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import org.json.JSONException;
import org.json.JSONObject;

/** Answers what an agent asks about the screen, on a thread of its own: touches and pictures never wait for it. */
final class TreeReader {
    /** For one answer, connecting included. The host gives up half a second later. */
    private static final long LIMIT_MS = 2_000;
    /** What `settled` leaves for the reading, on a screen that never stops changing. */
    private static final long READING_MS = 500;
    private static final long AGAIN_MS = 50;
    /** At most, for a screen where no window will ever fill it. */
    private static final long TURNING_MS = 1_000;

    private final RecordClient client;
    private final Input input;
    private final Handler worker;
    private final Calm calm = new Calm();
    private final Automation automation = new Automation(calm);
    private final AppNames names = new AppNames();
    /** At the last reading. null: there was none. */
    private Screen shown;
    private long turningUntil;
    /** Of the questions that have no answer yet, by their seq. */
    private final Map<Integer, Patience> open = new ConcurrentHashMap<>();
    /** Of the last reading, so that the host can name one of them. */
    private List<AccessibilityNodeInfo> nodes = Collections.emptyList();
    /** Counts on from a number that no earlier process on this phone has used. */
    private long reading = SystemClock.uptimeMillis();

    TreeReader(RecordClient client, Input input) {
        this.client = client;
        this.input = input;
        HandlerThread thread = new HandlerThread("tree");
        thread.start();
        worker = new Handler(thread.getLooper());
    }

    /** Never waits: a cancel has to overtake what an app holds up. */
    void ask(BaseMessage question) {
        if (question.event == TreeMessage.CANCEL) {
            Patience host = open.get(question.seq);
            if (host != null) host.takeBack();
            return;
        }
        Patience host = new Patience(SystemClock.uptimeMillis() + LIMIT_MS);
        open.put(question.seq, host);
        worker.post(() -> {
            // An app that hangs can hold this thread for seconds. Nobody waits for a late answer, and nobody
            // expects late text in a field.
            boolean wanted = !host.isOver() || question.event == TreeMessage.REST;
            if (wanted) client.write(answer(question, host));
            open.remove(question.seq);
        });
    }

    /** Any failure ends here. The picture must not end because this version of Android lacks a method. */
    private TreeMessage answer(BaseMessage question, Patience host) {
        try {
            return TreeMessage.answer(question, handle(question, host));
        } catch (TreeError e) {
            return TreeMessage.error(question, e.code, "");
        } catch (Throwable e) {
            Throwable cause = e instanceof InvocationTargetException ? e.getCause() : e;
            // Without its message, which may repeat the text for a field.
            String name = cause.getClass().getName();
            Log.w(Agent.TAG, "tree question " + question.event + ": " + name);
            return TreeMessage.error(question, TreeError.FAILED, name);
        }
    }

    private String handle(BaseMessage question, Patience host) throws Exception {
        long limit = host.end;
        JSONObject with = TreeMessage.json(question);
        if (with.has("virtualTurn")) {
            int turn = with.getInt("virtualTurn");
            Screen target = input.virtualScreen(turn);
            if (target == null) throw new TreeError(TreeError.GONE);
            if (question.event == TreeMessage.MARK)
                return new JSONObject().put("now", SystemClock.uptimeMillis()).toString();
            if (question.event == TreeMessage.SETTLED) {
                SystemClock.sleep(120);
                calm.await(with.getLong("since"), limit - READING_MS);
            }
            if (question.event == TreeMessage.READ || question.event == TreeMessage.SETTLED) {
                nodes = Collections.emptyList();
                String result = VirtualTree.read(target, automation, names, ++reading, limit);
                if (result == null || input.virtualScreen(turn) == null) throw new TreeError(TreeError.GONE);
                return result;
            }
            if (question.event == TreeMessage.SET_TEXT) {
                if (!Desktop.mayAct(target) || target.home || Desktop.focus(target) != null)
                    throw new TreeError(TreeError.REFUSED);
                boolean ok = VirtualTree.fill(target, automation, with.getString("text"), host, input);
                if (!ok) throw new TreeError(TreeError.REFUSED);
                return "{}";
            }
            throw new TreeError(TreeError.REFUSED);
        }
        if (question.event != TreeMessage.REST && !input.physical()) throw new TreeError(TreeError.GONE);
        JSONObject answer = new JSONObject();
        switch (question.event) {
            case TreeMessage.READ:
                return read(limit);
            case TreeMessage.MARK:
                automation.open(limit);
                answer.put("now", SystemClock.uptimeMillis());
                break;
            case TreeMessage.SETTLED:
                automation.open(limit);
                calm.await(with.getLong("since"), limit - READING_MS);
                return read(limit);
            case TreeMessage.SET_TEXT:
                answer.put("held", Typing.set(node(with), with.getString("text"), host));
                break;
            case TreeMessage.SELECT:
                Typing.select(node(with), with.getBoolean("all"), host);
                break;
            case TreeMessage.SUBMIT:
                Typing.submit(with.has("index") ? node(with) : focused(limit), input, host);
                break;
            case TreeMessage.TURN:
                // Letting go of the system would turn the phone back, so that comes first.
                rest();
                answer.put("landscape", Rotation.turn(with.getBoolean("landscape"), host));
                break;
            case TreeMessage.REST:
                rest();
                break;
            default:
                throw new IllegalArgumentException("unknown event");
        }
        return answer.toString();
    }

    private void rest() {
        nodes = Collections.emptyList();
        automation.close();
    }

    private AccessibilityNodeInfo node(JSONObject with) throws JSONException, TreeError {
        int index = with.getInt("index");
        if (with.getLong("reading") != reading || index >= nodes.size()) throw new TreeError(TreeError.GONE);
        return nodes.get(index);
    }

    private AccessibilityNodeInfo focused(long limit) throws Exception {
        AccessibilityNodeInfo field = automation.focused(limit);
        if (field == null) throw new TreeError(TreeError.NO_FOCUS);
        return field;
    }

    /** Looks again while the phone turns, and while the window in front is just opening or closing. */
    private String read(long limit) throws Exception {
        while (true) {
            Screen screen = Screen.now();
            if (screen.displayId != 0) throw new TreeError(TreeError.GONE);
            List<AccessibilityWindowInfo> windows = automation.windows(limit);
            Scene scene = Scene.look(windows, screen, limit);
            boolean turned = isTurning(windows, screen) || !screen.same(Screen.now());
            boolean late = SystemClock.uptimeMillis() > limit;
            if (scene != null && turned && late) scene.walk.miss();
            if (!input.physical()) throw new TreeError(TreeError.GONE);
            if (scene != null && (!turned || late)) return write(scene);
            if (late) throw new TreeError(TreeError.STUCK);
            SystemClock.sleep(AGAIN_MS);
        }
    }

    /** The display changes at once, but the windows move there. Until then all places in them are wrong. */
    private boolean isTurning(List<AccessibilityWindowInfo> windows, Screen screen) {
        long now = SystemClock.uptimeMillis();
        if (!screen.same(shown)) turningUntil = shown == null ? now : now + TURNING_MS;
        shown = screen;
        if (now < turningUntil && Scene.fills(windows, screen)) turningUntil = now;
        return now < turningUntil;
    }

    private String write(Scene scene) throws IOException {
        nodes = scene.walk.nodes;
        reading++;
        return new SceneWriter(scene, names).write(reading);
    }
}
