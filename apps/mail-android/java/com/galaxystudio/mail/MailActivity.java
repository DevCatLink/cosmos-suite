package com.galaxystudio.mail;

import android.Manifest;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Intent;
import android.database.Cursor;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.Uri;
import android.os.Bundle;
import android.provider.MediaStore;
import android.provider.OpenableColumns;

import com.galaxystudio.kit.KitActivity;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.InputStream;
import java.io.OutputStream;

/**
 * Cosmos Mail UI (libgalaxymail, egui) in the ":ui" process. Java handles the Keystore secrets,
 * the background job schedule, file picking/saving, notifications permission and the HTML view.
 * IMAP IDLE runs in Rust only while this activity is in the foreground.
 */
public class MailActivity extends KitActivity {
    static { System.loadLibrary("galaxymail"); }
    private static final int REQ_PICK = 11;
    private JSONObject launch;

    @Override protected String updateApp() { return "Mail"; }

    @Override protected void onCreate(Bundle b) {
        // reopened from the recent apps: Android delivers the old intent again
        if ((getIntent().getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) setIntent(new Intent());
        launch = extras(getIntent());
        super.onCreate(b);
        getSystemService(ConnectivityManager.class).registerDefaultNetworkCallback(network);
    }

    @Override protected void onDestroy() {
        getSystemService(ConnectivityManager.class).unregisterNetworkCallback(network);
        super.onDestroy();
    }

    /** Wi-Fi to mobile data or back: the connections of the old network are dead. */
    private final ConnectivityManager.NetworkCallback network = new ConnectivityManager.NetworkCallback() {
        private Network last;
        @Override public void onAvailable(Network n) {
            if (last != null && !last.equals(n)) post("network");
            last = n;
        }
    };

    @Override protected void onNewIntent(Intent i) {
        super.onNewIntent(i);
        JSONObject o = extras(i);
        if (o != null) try { post(o.put("ev", "open_msg")); } catch (Exception ignored) {}
        String mailto = i.getDataString();
        if (mailto != null && mailto.startsWith("mailto:")) try { post(new JSONObject().put("ev", "mailto").put("url", mailto)); } catch (Exception ignored) {}
    }

    @Override protected void onResume() { super.onResume(); post("resumed"); }
    @Override protected void onPause() { post("paused"); super.onPause(); }

    private static JSONObject extras(Intent i) {
        if (i == null || !"com.galaxystudio.mail.OPEN".equals(i.getAction())) return null;
        try {
            return new JSONObject().put("acct", i.getStringExtra("acct")).put("folder", i.getStringExtra("folder")).put("uid", i.getLongExtra("uid", 0));
        } catch (Exception e) { return null; }
    }

    @Override protected String appCall(String op, JSONObject a) throws Exception {
        switch (op) {
            case "launch": {
                JSONObject o = new JSONObject();
                if (launch != null) o.put("open", launch);
                String d = getIntent().getDataString();
                if (d != null && d.startsWith("mailto:")) o.put("mailto", d);
                launch = null;
                return o.toString();
            }
            case "secret_get": return new JSONObject().put("value", Secrets.get(this, a.optString("id"))).toString();
            case "secret_set": Secrets.put(this, a.optString("id"), a.optString("value")); return null;
            case "secret_del": Secrets.remove(this, a.optString("id")); return null;
            case "schedule":
                MailJobService.schedule(this, a.optBoolean("enabled"), a.optInt("minutes", 30), a.optBoolean("unmetered", true));
                return null;
            case "job_stats": {
                android.content.SharedPreferences p = getSharedPreferences("jobstats", MODE_MULTI_PROCESS); // written by the job's process
                return new JSONObject().put("runs", p.getLong("runs", 0)).put("last", p.getLong("last", 0)).put("last_ms", p.getLong("last_ms", 0)).toString();
            }
            case "notif_perm": return new JSONObject().put("ok", has(Manifest.permission.POST_NOTIFICATIONS)).toString();
            case "notif_request": main.post(() -> requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, 3)); return null;
            case "pick_files": {
                Intent p = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                        .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                main.post(() -> startActivityForResult(p, REQ_PICK));
                return null;
            }
            case "save_download": return saveDownload(a);
            case "open_uri": {
                Intent v = new Intent(Intent.ACTION_VIEW).setDataAndType(Uri.parse(a.optString("uri")), a.optString("mime", "*/*"))
                        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                start(Intent.createChooser(v, null));
                return null;
            }
            case "html":
                start(new Intent(this, HtmlActivity.class).putExtra("path", a.optString("path")).putExtra("images", a.optBoolean("images")));
                return null;
            default: return null;
        }
    }

    @Override protected byte[] appBytes(String op, JSONObject a) throws Exception {
        if (!op.equals("read_uri")) return null;
        long max = a.optLong("max", 25L << 20);
        try (InputStream in = getContentResolver().openInputStream(Uri.parse(a.optString("uri")))) {
            if (in == null) return null;
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buf = new byte[64 * 1024];
            int n;
            while ((n = in.read(buf)) > 0) {
                out.write(buf, 0, n);
                if (out.size() > max) return null;
            }
            return out.toByteArray();
        }
    }

    @Override protected void onActivityResult(int req, int res, Intent data) {
        super.onActivityResult(req, res, data);
        if (req != REQ_PICK || res != RESULT_OK || data == null) return;
        try {
            JSONArray files = new JSONArray();
            if (data.getClipData() != null) for (int i = 0; i < data.getClipData().getItemCount(); i++) files.put(describe(data.getClipData().getItemAt(i).getUri()));
            else if (data.getData() != null) files.put(describe(data.getData()));
            post(new JSONObject().put("ev", "picked").put("files", files));
        } catch (Exception ignored) {}
    }

    private JSONObject describe(Uri u) throws Exception {
        String name = "file";
        long size = 0;
        try (Cursor c = getContentResolver().query(u, new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE}, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                if (!c.isNull(0)) name = c.getString(0);
                if (!c.isNull(1)) size = c.getLong(1);
            }
        }
        String mime = getContentResolver().getType(u);
        return new JSONObject().put("uri", u.toString()).put("name", name).put("size", size).put("mime", mime == null ? "application/octet-stream" : mime);
    }

    /** A file the UI wrote to its cache → Download/Galaxy Mail (MediaStore, no storage permission). */
    private String saveDownload(JSONObject a) throws Exception {
        ContentResolver cr = getContentResolver();
        ContentValues v = new ContentValues();
        v.put(MediaStore.MediaColumns.DISPLAY_NAME, a.optString("name", "attachment"));
        v.put(MediaStore.MediaColumns.MIME_TYPE, a.optString("mime", "application/octet-stream"));
        v.put(MediaStore.MediaColumns.RELATIVE_PATH, "Download/Galaxy Mail");
        Uri u = cr.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, v);
        if (u == null) return null;
        File src = new File(a.optString("path"));
        try (InputStream in = new FileInputStream(src); OutputStream out = cr.openOutputStream(u)) {
            byte[] buf = new byte[64 * 1024];
            int n;
            while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
        } catch (Exception e) {
            cr.delete(u, null, null); // no half file in Downloads
            throw e;
        } finally {
            src.delete();
        }
        return new JSONObject().put("uri", u.toString()).toString();
    }
}
