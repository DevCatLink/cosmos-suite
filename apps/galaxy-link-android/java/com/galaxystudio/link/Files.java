package com.galaxystudio.link;

import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.MediaStore;
import android.util.Log;

import org.json.JSONObject;

/**
 * Incoming files go to Download/Galaxy Share through MediaStore (no storage permission needed),
 * so the gallery and My Files see them. Items stay IS_PENDING (hidden) until the checksum matched;
 * an interrupted item is reopened to resume.
 */
final class Files {
    private Files() {}

    static String open(Context c, JSONObject a) throws Exception {
        ContentResolver cr = c.getContentResolver();
        String old = a.isNull("uri") ? null : a.optString("uri", null);
        if (old != null) {
            try {
                ParcelFileDescriptor pfd = cr.openFileDescriptor(Uri.parse(old), "rw");
                if (pfd != null) {
                    long len = pfd.getStatSize();
                    return new JSONObject().put("fd", pfd.detachFd()).put("uri", old).put("len", Math.max(len, 0)).toString();
                }
            } catch (Exception e) {
                Log.i(Bridge.TAG, "partial file gone, starting over: " + e);
            }
        }
        ContentValues v = new ContentValues();
        v.put(MediaStore.MediaColumns.DISPLAY_NAME, a.optString("name", "file"));
        String mime = a.optString("mime", "");
        if (!mime.isEmpty()) v.put(MediaStore.MediaColumns.MIME_TYPE, mime);
        v.put(MediaStore.MediaColumns.RELATIVE_PATH, "Download/Galaxy Share");
        v.put(MediaStore.MediaColumns.IS_PENDING, 1);
        Uri uri = cr.insert(MediaStore.Downloads.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY), v);
        if (uri == null) return null;
        ParcelFileDescriptor pfd = cr.openFileDescriptor(uri, "rw");
        if (pfd == null) return null;
        return new JSONObject().put("fd", pfd.detachFd()).put("uri", uri.toString()).put("len", 0).toString();
    }

    static void finish(Context c, String uri, boolean ok) {
        ContentResolver cr = c.getContentResolver();
        Uri u = Uri.parse(uri);
        try {
            if (ok) {
                ContentValues v = new ContentValues();
                v.put(MediaStore.MediaColumns.IS_PENDING, 0);
                cr.update(u, v, null, null);
            } else {
                cr.delete(u, null, null);
            }
        } catch (Exception e) {
            Log.w(Bridge.TAG, "finish " + uri + ": " + e);
        }
    }
}
