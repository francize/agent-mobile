package agentmobile;

import java.nio.charset.StandardCharsets;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Questions about the controls on the screen, and text for its fields. Bodies are JSON. An answer has the event and
 * the seq of its question, or the event ERROR. A question that waited longer than the host does gets none.
 */
final class TreeMessage extends BaseMessage {
    /** {"error": see TreeError, "detail"} */
    static final byte ERROR = 0;
    /** {} gives the controls, see TreeReader.write. */
    static final byte READ = 1;
    /** {} gives {"now"}, a moment on the clock of the phone. */
    static final byte MARK = 2;
    /** {"since"} waits until the screen came to rest after that moment, then answers like READ. */
    static final byte SETTLED = 3;
    /** {"reading", "index", "text"} gives {"held"}, what the field holds then. Without it: nobody can read that. */
    static final byte SET_TEXT = 4;
    /** {"reading", "index"}, or {} for the field that has the focus. Gives {}. */
    static final byte SUBMIT = 5;
    /** {"landscape"} gives the same, as it really is then. */
    static final byte TURN = 6;
    /** {} gives {}. Other programs can read the screen then. */
    static final byte REST = 7;
    /** {"reading", "index", "all"} gives {}. Before a paste: all of the text, or the cursor behind it. */
    static final byte SELECT = 8;
    /** With the seq of a question that nobody waits for any more. Gets no answer. */
    static final byte CANCEL = 9;

    private TreeMessage(byte event, int seq, String json) {
        super(TREE, event, seq, json.getBytes(StandardCharsets.UTF_8));
    }

    static TreeMessage answer(BaseMessage question, String json) {
        return new TreeMessage(question.event, question.seq, json);
    }

    static TreeMessage error(BaseMessage question, String code, String detail) {
        String json = "{\"error\":" + JSONObject.quote(code) + ",\"detail\":" + JSONObject.quote(detail) + "}";
        return new TreeMessage(ERROR, question.seq, json);
    }

    static JSONObject json(BaseMessage message) throws JSONException {
        return new JSONObject(new String(message.body, StandardCharsets.UTF_8));
    }
}
