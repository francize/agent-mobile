package run.agentmobile.draft;

import android.inputmethodservice.InputMethodService;
import android.os.Handler;
import android.os.IBinder;
import android.os.Parcel;
import android.os.RemoteException;
import android.os.SystemClock;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;

/** Deliberately no keyboard UI, key events, clipboard, editor actions or persistent storage. */
public final class DraftIme extends InputMethodService {
    @Override public boolean onEvaluateInputViewShown() { return false; }
    @Override public boolean onEvaluateFullscreenMode() { return false; }

    @Override public void onStartInput(EditorInfo field, boolean restarting) {
        super.onStartInput(field, restarting);
        int id = getDisplay().getDisplayId();
        IBinder ticket = Bridge.take(id);
        if (ticket == null) return;
        InputConnection connection = getCurrentInputConnection();
        new Handler(getMainLooper()).post(() -> {
            boolean verified = false;
            try {
                if ("com.tencent.mm".equals(field.packageName) && field.fieldId == 2131365772
                        && connection != null && getDisplay().getDisplayId() == id)
                    verified = insert(ticket, connection);
            } catch (RemoteException | RuntimeException ignored) {
                // No retry, even if the acknowledgement was lost.
            } finally {
                Parcel result = Parcel.obtain();
                try {
                    result.writeInt(verified ? 1 : 0);
                    ticket.transact(2, result, null, IBinder.FLAG_ONEWAY);
                } catch (RemoteException ignored) {
                } finally { result.recycle(); }
            }
        });
    }

    private boolean insert(IBinder ticket, InputConnection c) throws RemoteException {
        CharSequence left = c.getTextBeforeCursor(1, 0), right = c.getTextAfterCursor(1, 0);
        CharSequence selected = c.getSelectedText(0);
        if (left == null || right == null || left.length() != 0 || right.length() != 0
                || (selected != null && selected.length() != 0)) return false;
        Parcel request = Parcel.obtain(), reply = Parcel.obtain();
        try {
            if (!ticket.transact(1, request, reply, 0)) return false;
            String text = reply.readString();
            if (text == null || text.isEmpty() || text.length() > 256
                    || text.codePoints().anyMatch(Character::isISOControl)
                    || getCurrentInputConnection() != c || !getCurrentInputStarted()
                    || SystemClock.uptimeMillis() >= reply.readLong() || !c.commitText(text, 1)) return false;
            CharSequence actual = c.getTextBeforeCursor(text.length() + 1, 0);
            return actual != null && text.contentEquals(actual);
        } finally { request.recycle(); reply.recycle(); }
    }
}
