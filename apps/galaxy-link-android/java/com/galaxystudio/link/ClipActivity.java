package com.galaxystudio.link;

import android.app.Activity;
import android.os.Bundle;

import org.json.JSONObject;

/**
 * Invisible activity behind "Send clipboard" (quick-settings tile, notification action).
 * Android 10+ only lets the focused app read the clipboard, so we read it once focus arrives.
 */
public class ClipActivity extends Activity {
    private boolean sent;

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        Bridge.ensureCore(this);
        LinkService.start(this, null);
    }

    @Override public void onWindowFocusChanged(boolean focus) {
        super.onWindowFocusChanged(focus);
        if (!focus || sent) return;
        sent = true;
        try { Bridge.cmd(new JSONObject().put("c", "send_clip").put("text", Clip.read(this))); } catch (Exception ignored) {}
        finish();
    }
}
