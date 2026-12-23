package com.galaxystudio.link;

import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.os.Handler;
import android.os.Looper;

/** Clipboard writes (laptop -> phone). Reading is only possible from a focused activity (ClipActivity / MainActivity). */
final class Clip {
    private Clip() {}

    static void set(Context c, String text) {
        new Handler(Looper.getMainLooper()).post(() -> {
            ClipboardManager cm = c.getSystemService(ClipboardManager.class);
            if (cm != null) cm.setPrimaryClip(ClipData.newPlainText("Cosmos Link", text));
        });
    }

    /** Current clipboard text, or "" (works only while one of our activities has focus). */
    static String read(Context c) {
        ClipboardManager cm = c.getSystemService(ClipboardManager.class);
        if (cm == null || !cm.hasPrimaryClip()) return "";
        ClipData d = cm.getPrimaryClip();
        if (d == null || d.getItemCount() == 0) return "";
        CharSequence t = d.getItemAt(0).coerceToText(c);
        return t == null ? "" : t.toString();
    }
}
