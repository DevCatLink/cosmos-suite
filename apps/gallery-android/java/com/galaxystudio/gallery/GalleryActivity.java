package com.galaxystudio.gallery;

import android.Manifest;
import android.app.PendingIntent;
import android.content.ContentResolver;
import android.content.ContentUris;
import android.content.Intent;
import android.database.ContentObserver;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.ImageDecoder;
import android.net.Uri;
import android.os.Bundle;
import android.provider.MediaStore;
import android.util.Size;

import com.galaxystudio.kit.KitActivity;

import org.json.JSONObject;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.TimeZone;

/**
 * Cosmos Gallery UI (libgalaxygallery, egui) in the ":ui" process. Java does what only Android can:
 * MediaStore queries, its cached thumbnails, decoding (ImageDecoder applies EXIF rotation), the
 * system delete confirmation, and the video player activity.
 */
public class GalleryActivity extends KitActivity {
    static { System.loadLibrary("galaxygallery"); }

    private static final int REQ_DELETE = 7;
    private ContentObserver observer;

    @Override protected String updateApp() { return "Gallery"; }

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        // Only while the UI is open (this process ends with the activity): no background work.
        observer = new ContentObserver(main) {
            @Override public void onChange(boolean self) {
                main.removeCallbacks(changed);
                main.postDelayed(changed, 1500); // camera bursts / imports: one reload
            }
        };
        getContentResolver().registerContentObserver(MediaStore.Files.getContentUri("external"), true, observer);
    }

    private final Runnable changed = () -> post("media_changed");

    /** Access may have been allowed in Android's settings meanwhile. */
    @Override protected void onResume() {
        super.onResume();
        post("resumed");
    }

    @Override protected void onDestroy() {
        getContentResolver().unregisterContentObserver(observer);
        super.onDestroy();
    }

    private static final String[] PERMS = { Manifest.permission.READ_MEDIA_IMAGES, Manifest.permission.READ_MEDIA_VIDEO,
            Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED };

    @Override protected String appCall(String op, JSONObject a) throws Exception {
        switch (op) {
            case "media_perms": {
                boolean full = has(PERMS[0]) && has(PERMS[1]);
                return new JSONObject().put("full", full).put("partial", !full && has(PERMS[2])).toString();
            }
            case "tz": return new JSONObject().put("offset_ms", TimeZone.getDefault().getOffset(System.currentTimeMillis())).toString();
            case "media_request": main.post(() -> requestPermissions(PERMS, 2)); return null;
            case "play": {
                Intent i = new Intent(this, PlayerActivity.class).setData(Uri.parse(a.optString("uri")))
                        .putExtra("title", a.optString("title"));
                start(i);
                return null;
            }
            case "delete": {
                ArrayList<Uri> u = uris(a.optJSONArray("uris"));
                if (u.isEmpty()) return null;
                PendingIntent pi;
                try { pi = MediaStore.createDeleteRequest(getContentResolver(), u); }
                catch (RuntimeException e) { deleteFailed(); return null; } // too many at once for Android
                main.post(() -> {
                    try { startIntentSenderForResult(pi.getIntentSender(), REQ_DELETE, null, 0, 0, 0); }
                    catch (Exception e) { deleteFailed(); }
                });
                return null;
            }
            case "open_with": {
                Intent v = new Intent(Intent.ACTION_VIEW).setDataAndType(Uri.parse(a.optString("uri")), a.optString("mime", "image/*"))
                        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                start(Intent.createChooser(v, null));
                return null;
            }
            default: return null;
        }
    }

    @Override protected void onActivityResult(int req, int res, Intent data) {
        super.onActivityResult(req, res, data);
        if (req == REQ_DELETE) postDeleted(res == RESULT_OK, false);
    }

    private static void deleteFailed() { postDeleted(false, true); }

    private static void postDeleted(boolean ok, boolean failed) {
        try { post(new JSONObject().put("ev", "deleted").put("ok", ok).put("failed", failed)); } catch (Exception ignored) {}
    }

    @Override protected byte[] appBytes(String op, JSONObject a) throws Exception {
        switch (op) {
            case "media_query": return query();
            case "thumb": {
                int s = Math.max(64, Math.min(a.optInt("size", 256), 1024));
                Bitmap bm = getContentResolver().loadThumbnail(uri(a), new Size(s, s), null);
                return pixels(bm);
            }
            case "decode": {
                final int max = Math.max(256, Math.min(a.optInt("max", 2560), 8192));
                ImageDecoder.Source src = ImageDecoder.createSource(getContentResolver(), uri(a));
                Bitmap bm = ImageDecoder.decodeBitmap(src, (d, info, s) -> {
                    d.setAllocator(ImageDecoder.ALLOCATOR_SOFTWARE); // readable pixels
                    int w = info.getSize().getWidth(), h = info.getSize().getHeight();
                    float k = Math.min(1f, (float) max / Math.max(w, h));
                    if (k < 1f) d.setTargetSize(Math.max(1, Math.round(w * k)), Math.max(1, Math.round(h * k)));
                });
                return pixels(bm);
            }
            default: return null;
        }
    }

    private static Uri uri(JSONObject a) {
        Uri base = a.optBoolean("video") ? MediaStore.Video.Media.EXTERNAL_CONTENT_URI : MediaStore.Images.Media.EXTERNAL_CONTENT_URI;
        return ContentUris.withAppendedId(base, a.optLong("id"));
    }

    /** [w u32 LE][h u32 LE][RGBA8888 premultiplied]. */
    private static byte[] pixels(Bitmap bm) {
        if (bm.getConfig() != Bitmap.Config.ARGB_8888) {
            Bitmap c = bm.copy(Bitmap.Config.ARGB_8888, false);
            bm.recycle();
            bm = c;
        }
        int w = bm.getWidth(), h = bm.getHeight();
        ByteBuffer buf = ByteBuffer.allocate(8 + w * h * 4).order(ByteOrder.LITTLE_ENDIAN);
        buf.putInt(w).putInt(h);
        bm.copyPixelsToBuffer(buf);
        bm.recycle();
        return buf.array();
    }

    /**
     * Every photo and video, newest first, as UTF-8 TSV (one row per item):
     * id, type (1 image / 3 video), taken ms, local day, w, h, duration ms, size, relative path, name, mime, UTC offset ms.
     */
    private byte[] query() {
        if (!has(PERMS[0]) && !has(PERMS[1]) && !has(PERMS[2])) return new byte[0];
        ContentResolver cr = getContentResolver();
        String[] cols = { MediaStore.Files.FileColumns._ID, MediaStore.Files.FileColumns.MEDIA_TYPE, MediaStore.MediaColumns.DATE_TAKEN,
                MediaStore.MediaColumns.DATE_MODIFIED, MediaStore.MediaColumns.WIDTH, MediaStore.MediaColumns.HEIGHT,
                MediaStore.MediaColumns.DURATION, MediaStore.MediaColumns.SIZE, MediaStore.MediaColumns.RELATIVE_PATH,
                MediaStore.MediaColumns.DISPLAY_NAME, MediaStore.MediaColumns.MIME_TYPE, MediaStore.MediaColumns.ORIENTATION };
        String sel = MediaStore.Files.FileColumns.MEDIA_TYPE + " IN (1,3)";
        String order = "COALESCE(" + MediaStore.MediaColumns.DATE_TAKEN + ", " + MediaStore.MediaColumns.DATE_MODIFIED + " * 1000) DESC, _id DESC";
        StringBuilder sb = new StringBuilder(1 << 16);
        TimeZone tz = TimeZone.getDefault();
        try (Cursor c = cr.query(MediaStore.Files.getContentUri("external"), cols, sel, null, order)) {
            if (c == null) return null; // failed, not empty
            while (c.moveToNext()) {
                long taken = c.isNull(2) ? c.getLong(3) * 1000 : c.getLong(2);
                long day = Math.floorDiv(taken + tz.getOffset(taken), 86400000L);
                int w = c.getInt(4), h = c.getInt(5);
                if (c.getInt(11) % 180 == 90) { int t = w; w = h; h = t; } // shown upright
                sb.append(c.getLong(0)).append('\t').append(c.getInt(1)).append('\t').append(taken).append('\t').append(day).append('\t')
                        .append(w).append('\t').append(h).append('\t').append(c.getLong(6)).append('\t').append(c.getLong(7)).append('\t')
                        .append(clean(c.getString(8))).append('\t').append(clean(c.getString(9))).append('\t').append(clean(c.getString(10))).append('\t').append(tz.getOffset(taken)).append('\n');
            }
        }
        return sb.toString().getBytes(StandardCharsets.UTF_8);
    }

    private static String clean(String s) { return s == null ? "" : s.replace('\t', ' ').replace('\n', ' '); }
}
