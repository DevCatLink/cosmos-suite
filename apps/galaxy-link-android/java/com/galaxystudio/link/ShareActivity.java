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
import android.util.Patterns;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;

/**
 * "Cosmos Share" in the share sheet (files, text, links) and the app's "Send files" picker.
 * Runs in the service process: it opens each URI here (where the read grant is) and hands the file
 * descriptors to the core, which streams them to the laptop and resumes after Wi-Fi drops.
 */
public class ShareActivity extends Activity {
    static final String ACTION_PICK = "com.galaxystudio.link.PICK";
    private static final int REQ_PICK = 1;

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        Bridge.ensureCore(this);
        LinkService.start(this, null); // we are visible, so the service may start
        Intent in = getIntent();
        String action = in.getAction();
        if (ACTION_PICK.equals(action)) {
            if (b == null) {
                Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                        .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                startActivityForResult(pick, REQ_PICK);
            }
            return;
        }
        List<Uri> uris = new ArrayList<>();
        if (Intent.ACTION_SEND.equals(action)) {
            Uri u = in.getParcelableExtra(Intent.EXTRA_STREAM, Uri.class);
            if (u != null) uris.add(u);
        } else if (Intent.ACTION_SEND_MULTIPLE.equals(action)) {
            ArrayList<Uri> l = in.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri.class);
            if (l != null) uris.addAll(l);
        }
        if (uris.isEmpty() && in.getClipData() != null) {
            ClipData cd = in.getClipData();
            for (int i = 0; i < cd.getItemCount(); i++) if (cd.getItemAt(i).getUri() != null) uris.add(cd.getItemAt(i).getUri());
        }
        if (!uris.isEmpty()) send(uris);
        else sendText(in.getCharSequenceExtra(Intent.EXTRA_TEXT));
        finish();
    }

    @Override protected void onActivityResult(int req, int res, Intent data) {
        if (req == REQ_PICK && res == RESULT_OK && data != null) {
            List<Uri> uris = new ArrayList<>();
            if (data.getClipData() != null) for (int i = 0; i < data.getClipData().getItemCount(); i++) uris.add(data.getClipData().getItemAt(i).getUri());
            else if (data.getData() != null) uris.add(data.getData());
            send(uris);
        }
        finish();
    }

    private void sendText(CharSequence cs) {
        if (cs == null) return;
        String t = cs.toString().trim();
        try {
            // A lone link opens on the laptop; any other text lands on its clipboard.
            if (Patterns.WEB_URL.matcher(t).matches() && (t.startsWith("http://") || t.startsWith("https://"))) {
                Bridge.cmd(new JSONObject().put("c", "send_url").put("href", t));
            } else {
                Bridge.cmd(new JSONObject().put("c", "send_clip").put("text", cs.toString()));
            }
        } catch (Exception ignored) {}
    }

    private void send(List<Uri> uris) {
        ContentResolver cr = getContentResolver();
        JSONArray files = new JSONArray();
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
                files.put(new JSONObject().put("fd", pfd.detachFd()).put("name", name).put("size", size)
                        .put("mime", mime == null ? "" : mime));
            } catch (Exception e) {
                Log.w(Bridge.TAG, "share " + u + ": " + e);
            }
        }
        if (files.length() == 0) {
            Toast.makeText(this, R.string.share_failed, Toast.LENGTH_SHORT).show();
            return;
        }
        try {
            Bridge.cmd(new JSONObject().put("c", "send_files").put("files", files));
            Toast.makeText(this, getResources().getQuantityString(R.plurals.sending_n, files.length(), files.length()), Toast.LENGTH_SHORT).show();
        } catch (Exception ignored) {}
    }
}
