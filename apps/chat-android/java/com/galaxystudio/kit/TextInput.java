package com.galaxystudio.kit;

import android.content.Context;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.KeyEvent;
import android.view.ViewGroup;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;

import org.json.JSONObject;

/**
 * Soft-keyboard input for egui text fields.
 *
 * NativeActivity takes the window surface, so views in its hierarchy are never drawn, but they still
 * take focus and talk to the keyboard. One hidden EditText is the IME target: the keyboard edits it
 * (autocorrect, swipe typing, umlauts, emoji, clipboard all work), every change is sent to Rust, and
 * egui draws the field. Key events the keyboard sends as raw keys (Backspace, Enter) reach winit
 * instead of this view, so Rust forwards those back here ({@code edit_key}).
 */
final class TextInput {
    private final KitActivity act;
    private final EditText edit;
    private String id;
    private boolean quiet;     // true while we set text ourselves (no echo to Rust)
    private boolean multiline;

    TextInput(KitActivity a) {
        act = a;
        edit = new EditText(a) {
            @Override protected void onSelectionChanged(int s, int e) {
                super.onSelectionChanged(s, e);
                if (id != null && !quiet) report();
            }
        };
        edit.setAlpha(0f);
        edit.setBackground(null);
        edit.setOnEditorActionListener((v, action, ev) -> {
            if (id == null) return false;
            String name = action == EditorInfo.IME_ACTION_NEXT ? "next" : action == EditorInfo.IME_ACTION_SEND ? "send"
                    : action == EditorInfo.IME_ACTION_SEARCH ? "search" : "done";
            try { KitActivity.post(new JSONObject().put("ev", "text_action").put("id", id).put("action", name)); } catch (Exception ignored) {}
            return true;
        });
        edit.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int a1, int a2, int a3) {}
            @Override public void onTextChanged(CharSequence s, int a1, int a2, int a3) {}
            @Override public void afterTextChanged(Editable s) { if (id != null && !quiet) report(); }
        });
        a.addContentView(edit, new ViewGroup.LayoutParams(1, 1));
    }

    private void report() {
        try {
            KitActivity.post(new JSONObject().put("ev", "text").put("id", id).put("text", edit.getText().toString())
                    .put("sel_start", edit.getSelectionStart()).put("sel_end", edit.getSelectionEnd()));
        } catch (Exception ignored) {}
    }

    /** {id, text, kind: text|email|password|url|number|multiline|search, action: done|next|send|search, sel?} */
    void begin(JSONObject a) {
        id = a.optString("id");
        String kind = a.optString("kind", "text");
        multiline = kind.equals("multiline");
        int type;
        switch (kind) {
            case "email": type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS; break;
            case "password": type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD; break;
            case "url": type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI; break;
            case "number": type = InputType.TYPE_CLASS_NUMBER; break;
            case "multiline": type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT; break;
            case "search": type = InputType.TYPE_CLASS_TEXT; break;
            default: type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT;
        }
        int action;
        switch (a.optString("action", multiline ? "none" : "done")) {
            case "next": action = EditorInfo.IME_ACTION_NEXT; break;
            case "send": action = EditorInfo.IME_ACTION_SEND; break;
            case "search": action = EditorInfo.IME_ACTION_SEARCH; break;
            case "none": action = EditorInfo.IME_ACTION_NONE; break;
            default: action = EditorInfo.IME_ACTION_DONE;
        }
        quiet = true;
        edit.setInputType(type);
        edit.setImeOptions(action | EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN);
        edit.setSingleLine(!multiline);
        String t = a.optString("text");
        edit.setText(t);
        int len = edit.getText().length();
        edit.setSelection(clamp(a.optInt("sel_start", len), len), clamp(a.optInt("sel_end", len), len));
        quiet = false;
        edit.requestFocus();
        InputMethodManager imm = (InputMethodManager) act.getSystemService(Context.INPUT_METHOD_SERVICE);
        imm.restartInput(edit);
        edit.post(() -> imm.showSoftInput(edit, InputMethodManager.SHOW_IMPLICIT));
    }

    private static int clamp(int v, int len) { return Math.max(0, Math.min(v, len)); }

    /** Cursor placed by a tap in the egui field. */
    void select(JSONObject a) {
        if (id == null || !id.equals(a.optString("id"))) return;
        int len = edit.getText().length();
        quiet = true;
        edit.setSelection(clamp(a.optInt("start"), len), clamp(a.optInt("end", a.optInt("start")), len));
        quiet = false;
        InputMethodManager imm = (InputMethodManager) act.getSystemService(Context.INPUT_METHOD_SERVICE);
        imm.showSoftInput(edit, InputMethodManager.SHOW_IMPLICIT); // a tap re-opens a keyboard hidden with Back
    }

    /** Raw keys that winit received instead of this view: {key: del|enter|text, text?}. */
    void key(JSONObject a) {
        if (id == null) return;
        switch (a.optString("key")) {
            case "del":
                edit.onKeyDown(KeyEvent.KEYCODE_DEL, new KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DEL));
                edit.onKeyUp(KeyEvent.KEYCODE_DEL, new KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DEL));
                break;
            case "enter":
                if (multiline) insert("\n");
                else edit.onEditorAction(edit.getImeOptions() & EditorInfo.IME_MASK_ACTION);
                break;
            case "text": insert(a.optString("text")); break;
            default: break;
        }
    }

    private void insert(String s) {
        Editable e = edit.getText();
        int a = Math.max(0, Math.min(edit.getSelectionStart(), edit.getSelectionEnd()));
        int b = Math.max(0, Math.max(edit.getSelectionStart(), edit.getSelectionEnd()));
        e.replace(a, b, s);
    }

    void end() {
        if (id == null) return;
        id = null;
        InputMethodManager imm = (InputMethodManager) act.getSystemService(Context.INPUT_METHOD_SERVICE);
        imm.hideSoftInputFromWindow(edit.getWindowToken(), 0);
        edit.clearFocus();
        quiet = true;
        edit.setText(""); // passwords don't linger in the view
        quiet = false;
    }
}
