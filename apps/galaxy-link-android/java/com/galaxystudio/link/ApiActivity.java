package com.galaxystudio.link;

import android.app.Activity;
import android.content.ClipData;
import android.content.ContentResolver;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.util.Log;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;

/**
 * API for the other Cosmos Suite phone apps (Gallery, Mail, Chat …), documented in API.md.
 * Explicit intents only; callers must hold the signature permission com.galaxystudio.permission.LINK_API,
 * so only apps signed with the Cosmos Suite key get in. Invisible; finishes immediately.
 *
 *   com.galaxystudio.link.api.SEND  ClipData content URIs (+ FLAG_GRANT_READ_URI_PERMISSION),
 *                                   extras: open (boolean), url_after (String)
 *   com.galaxystudio.link.api.URL   extra: href (http, https, mailto or galaxystudio)
 */
public class ApiActivity extends Activity {
    static final String ACTION_SEND = "com.galaxystudio.link.api.SEND";
    static final String ACTION_URL = "com.galaxystudio.link.api.URL";

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        Bridge.ensureCore(this);
        LinkService.start(this, null); // we are visible, so the service may start
        Intent in = getIntent();
        try {
            if (ACTION_SEND.equals(in.getAction())) send(in);
            else if (ACTION_URL.equals(in.getAction())) url(in.getStringExtra("href"));
        } catch (Exception e) {
            Log.w(Bridge.TAG, "api", e);
        }
        finish();
    }

    /** Links the laptop is allowed to act on. */
    static boolean allowed(String href) {
        if (href == null) return false;
        String l = href.toLowerCase();
        return l.startsWith("https://") || l.startsWith("http://") || l.startsWith("mailto:") || l.startsWith("galaxystudio:");
    }

    private void url(String href) throws Exception {
        if (!allowed(href)) return;
        Bridge.cmd(new JSONObject().put("c", "send_url").put("href", href));
    }

    private void send(Intent in) throws Exception {
        List<Uri> uris = new ArrayList<>();
        ClipData cd = in.getClipData();
        if (cd != null) for (int i = 0; i < cd.getItemCount(); i++) if (cd.getItemAt(i).getUri() != null) uris.add(cd.getItemAt(i).getUri());
        ContentResolver cr = getContentResolver();
        JSONArray files = new JSONArray();
        List<String> names = new ArrayList<>();
        for (Uri u : uris) {
            try {
                String name = "file";
                long size = 0;
                try (Cursor c = cr.query(u, new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE}, null, null, null)) {
                    if (c != null && c.moveToFirst()) {
                        if (!c.isNull(0)) name = c.getString(0);
                        if (!c.isNull(1)) size = c.getLong(1);
                    }
                }
                ParcelFileDescriptor pfd = cr.openFileDescriptor(u, "r");
                if (pfd == null) continue;
                String mime = cr.getType(u);
                files.put(new JSONObject().put("fd", pfd.detachFd()).put("name", name).put("size", size).put("mime", mime == null ? "" : mime));
                names.add(name);
            } catch (Exception e) {
                Log.w(Bridge.TAG, "api send " + u + ": " + e);
            }
        }
        if (files.length() == 0) {
            Toast.makeText(this, R.string.share_failed, Toast.LENGTH_SHORT).show();
            return;
        }
        Bridge.cmd(new JSONObject().put("c", "send_files").put("files", files));
        // The laptop (Cosmos Share) opens each file once it has arrived (see API.md).
        if (in.getBooleanExtra("open", false)) {
            for (String n : names) url("galaxystudio:open?name=" + URLEncoder.encode(n, StandardCharsets.UTF_8.name()).replace("+", "%20"));
        }
        String after = in.getStringExtra("url_after");
        if (after != null) url(after);
        String msg = in.getBooleanExtra("open", false) ? getString(R.string.api_opening)
                : getResources().getQuantityString(R.plurals.sending_n, files.length(), files.length());
        Toast.makeText(this, msg, Toast.LENGTH_SHORT).show();
    }
}
