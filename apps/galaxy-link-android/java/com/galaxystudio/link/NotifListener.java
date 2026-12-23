package com.galaxystudio.link;

import android.app.Notification;
import android.app.PendingIntent;
import android.app.RemoteInput;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Path;
import android.graphics.drawable.AdaptiveIconDrawable;
import android.graphics.drawable.Drawable;
import android.os.Bundle;
import android.provider.Settings;
import android.service.notification.NotificationListenerService;
import android.service.notification.StatusBarNotification;
import android.util.Log;
import android.util.LruCache;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;

/**
 * Forwards phone notifications to the laptop (opt-in). The core filters per app (banking/2FA
 * excluded by default), hides verification codes, diffs and batches. When forwarding is off we ask
 * Android to unbind us, so the listener costs nothing.
 */
public class NotifListener extends NotificationListenerService {
    static volatile NotifListener inst;
    private static final LruCache<String, byte[]> ICONS = new LruCache<>(64);
    private static final LruCache<String, String> LABELS = new LruCache<>(128);

    static boolean permitted(Context c) {
        String flat = Settings.Secure.getString(c.getContentResolver(), "enabled_notification_listeners");
        return flat != null && flat.contains(new ComponentName(c, NotifListener.class).flattenToString());
    }

    /** Bind only while forwarding or media control needs us. */
    static void applySettings(Context c) {
        boolean want = Bridge.paired && (Bridge.notifFwd || Bridge.media) && permitted(c);
        NotifListener l = inst;
        if (want && l == null) requestRebind(new ComponentName(c, NotifListener.class));
        else if (!want && l != null) l.requestUnbind();
    }

    @Override public void onListenerConnected() {
        inst = this;
        if (!(Bridge.paired && (Bridge.notifFwd || Bridge.media))) requestUnbind();
    }

    @Override public void onListenerDisconnected() { inst = null; }

    @Override public void onNotificationPosted(StatusBarNotification sbn) {
        if (!Bridge.notifFwd || !Native.running()) return;
        Bridge.javaEvents.incrementAndGet();
        Notification n = sbn.getNotification();
        if (sbn.getPackageName().equals(getPackageName())) return;
        // Ongoing (music, navigation, downloads), group summaries and secret ones stay on the phone.
        if ((n.flags & (Notification.FLAG_ONGOING_EVENT | Notification.FLAG_FOREGROUND_SERVICE | Notification.FLAG_GROUP_SUMMARY)) != 0) return;
        if (n.visibility == Notification.VISIBILITY_SECRET) return;
        Bundle x = n.extras;
        CharSequence title = x.getCharSequence(Notification.EXTRA_TITLE);
        CharSequence text = x.getCharSequence(Notification.EXTRA_BIG_TEXT);
        if (text == null) text = x.getCharSequence(Notification.EXTRA_TEXT);
        if (title == null && text == null) return;
        try {
            JSONArray actions = new JSONArray();
            if (n.actions != null) {
                for (int i = 0; i < n.actions.length; i++) {
                    Notification.Action a = n.actions[i];
                    if (a.title == null) continue;
                    boolean reply = false;
                    if (a.getRemoteInputs() != null) for (RemoteInput r : a.getRemoteInputs()) reply |= r.getAllowFreeFormInput();
                    actions.put(new JSONObject().put("id", String.valueOf(i)).put("title", a.title.toString()).put("reply", reply));
                }
            }
            JSONObject o = new JSONObject().put("key", sbn.getKey()).put("pkg", sbn.getPackageName())
                    .put("app", label(sbn.getPackageName())).put("title", title == null ? "" : title.toString())
                    .put("text", text == null ? "" : text.toString()).put("actions", actions).put("when_ms", n.when);
            if (n.category != null) o.put("category", n.category);
            if (n.color != 0) o.put("color", n.color & 0xFFFFFFFFL);
            byte[] ic = icon(this, sbn.getPackageName());
            if (ic != null) o.put("icon_key", iconKey(this, sbn.getPackageName(), ic));
            Native.notif(o.toString(), ic);
        } catch (Exception e) {
            Log.w(Bridge.TAG, "notif: " + e);
        }
    }

    @Override public void onNotificationRemoved(StatusBarNotification sbn) {
        if (!Bridge.notifFwd || !Native.running()) return;
        Bridge.javaEvents.incrementAndGet();
        try { Bridge.cmd(new JSONObject().put("c", "notif_removed").put("key", sbn.getKey())); } catch (Exception ignored) {}
    }

    static String label(Context c, String pkg) {
        String l = LABELS.get(pkg);
        if (l != null) return l;
        try {
            PackageManager pm = c.getPackageManager();
            ApplicationInfo ai = pm.getApplicationInfo(pkg, 0);
            l = pm.getApplicationLabel(ai).toString();
        } catch (Exception e) {
            l = pkg;
        }
        LABELS.put(pkg, l);
        return l;
    }

    private String label(String pkg) { return label(this, pkg); }

    /**
     * 96 px PNG of the app's launcher icon, cached. Adaptive icons are drawn as One UI does:
     * background and foreground layers inside a squircle. The core sends it once per app and
     * connection; Cosmos Link 1.4 laptops cache it by {@link #iconKey}.
     */
    static byte[] icon(Context c, String pkg) {
        byte[] b = ICONS.get(pkg);
        if (b != null) return b;
        try {
            final int n = 96;
            Drawable d = c.getPackageManager().getApplicationIcon(pkg);
            Bitmap bmp = Bitmap.createBitmap(n, n, Bitmap.Config.ARGB_8888);
            Canvas cv = new Canvas(bmp);
            if (d instanceof AdaptiveIconDrawable) {
                AdaptiveIconDrawable a = (AdaptiveIconDrawable) d;
                // squircle (superellipse-like rounded square, ~28 % corners) as the mask
                Path p = new Path();
                float r = n * 0.30f;
                p.addRoundRect(0, 0, n, n, r, r, Path.Direction.CW);
                cv.clipPath(p);
                // the layers are 108 dp with 18 dp of safe zone on each side: scale so the
                // middle 72 dp fill the icon
                int pad = Math.round(n * 18f / 72f);
                if (a.getBackground() != null) { a.getBackground().setBounds(-pad, -pad, n + pad, n + pad); a.getBackground().draw(cv); }
                if (a.getForeground() != null) { a.getForeground().setBounds(-pad, -pad, n + pad, n + pad); a.getForeground().draw(cv); }
            } else {
                d.setBounds(0, 0, n, n);
                d.draw(cv);
            }
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            bmp.compress(Bitmap.CompressFormat.PNG, 100, out);
            bmp.recycle();
            b = out.toByteArray();
            ICONS.put(pkg, b);
            return b;
        } catch (Exception e) {
            return null;
        }
    }

    /** package:versionCode:hash, so an app update brings a new icon to the laptop. */
    static String iconKey(Context c, String pkg, byte[] png) {
        long v = 0;
        try { v = c.getPackageManager().getPackageInfo(pkg, 0).getLongVersionCode(); } catch (Exception ignored) {}
        return pkg + ":" + v + ":" + Integer.toHexString(java.util.Arrays.hashCode(png));
    }

    /** notif_action from the laptop: press a button, or send a typed reply through RemoteInput. */
    static void act(String key, String action, String replyText) {
        NotifListener l = inst;
        if (l == null) return;
        try {
            StatusBarNotification[] list = l.getActiveNotifications(new String[]{key});
            if (list == null || list.length == 0) return;
            Notification.Action[] acts = list[0].getNotification().actions;
            int idx = Integer.parseInt(action);
            if (acts == null || idx < 0 || idx >= acts.length) return;
            Notification.Action a = acts[idx];
            RemoteInput[] inputs = a.getRemoteInputs();
            if (replyText != null && inputs != null && inputs.length > 0) {
                Intent fill = new Intent();
                Bundle results = new Bundle();
                for (RemoteInput r : inputs) results.putCharSequence(r.getResultKey(), replyText);
                RemoteInput.addResultsToIntent(inputs, fill, results);
                a.actionIntent.send(l, 0, fill);
            } else {
                a.actionIntent.send();
            }
        } catch (NumberFormatException | PendingIntent.CanceledException e) {
            Log.w(Bridge.TAG, "notif action: " + e);
        }
    }

    static void dismiss(String key) {
        NotifListener l = inst;
        if (l != null) l.cancelNotification(key);
    }
}
