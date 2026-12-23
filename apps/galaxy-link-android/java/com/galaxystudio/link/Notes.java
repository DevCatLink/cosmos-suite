package com.galaxystudio.link;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;

import org.json.JSONObject;

/** Our own notifications: the quiet link status, transfer progress, links and alerts from the laptop. */
final class Notes {
    private Notes() {}
    static final int ID_STATUS = 1, ID_URL = 2, ID_RING = 3, ID_NEARBY = 4;
    static final String CH_LINK = "link", CH_XFER = "transfers", CH_ALERT = "alerts";
    private static String lastStatus;
    private static final int ACCENT = 0xFF3E91FF;

    static void channels(Context c) {
        NotificationManager nm = c.getSystemService(NotificationManager.class);
        NotificationChannel link = new NotificationChannel(CH_LINK, c.getString(R.string.ch_link), NotificationManager.IMPORTANCE_LOW);
        link.setShowBadge(false);
        NotificationChannel xfer = new NotificationChannel(CH_XFER, c.getString(R.string.ch_transfers), NotificationManager.IMPORTANCE_LOW);
        NotificationChannel alert = new NotificationChannel(CH_ALERT, c.getString(R.string.ch_alerts), NotificationManager.IMPORTANCE_HIGH);
        nm.createNotificationChannel(link);
        nm.createNotificationChannel(xfer);
        nm.createNotificationChannel(alert);
    }

    static PendingIntent openApp(Context c) {
        return PendingIntent.getActivity(c, 0, new Intent(c, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    static PendingIntent serviceCmd(Context c, int req, String json) {
        Intent i = new Intent(c, LinkService.class).setAction(LinkService.ACTION_CMD).putExtra("json", json);
        return PendingIntent.getForegroundService(c, req, i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    static Notification statusNotification(Context c, String text, boolean connected) {
        Notification.Builder b = new Notification.Builder(c, CH_LINK)
                .setSmallIcon(R.drawable.ic_stat_link)
                .setContentTitle(c.getString(R.string.app_name))
                .setContentText(text)
                .setColor(ACCENT)
                .setOngoing(true)
                .setShowWhen(false)
                .setContentIntent(openApp(c))
                .setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE);
        if (connected) {
            PendingIntent clip = PendingIntent.getActivity(c, 1, new Intent(c, ClipActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                    PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
            b.addAction(new Notification.Action.Builder(null, c.getString(R.string.send_clipboard), clip).build());
        }
        return b.build();
    }

    static synchronized void status(Context c, String text, boolean connected) {
        String key = text + connected;
        if (key.equals(lastStatus) || LinkService.inst == null) return; // no redundant notification updates
        lastStatus = key;
        c.getSystemService(NotificationManager.class).notify(ID_STATUS, statusNotification(c, text, connected));
    }

    static void progress(Context c, JSONObject a) {
        String id = a.optString("id");
        int nid = 1000 + (id.hashCode() & 0xffff);
        String state = a.optString("state");
        boolean incoming = a.optBoolean("incoming");
        String name = a.optString("name");
        NotificationManager nm = c.getSystemService(NotificationManager.class);
        Notification.Builder b = new Notification.Builder(c, CH_XFER).setSmallIcon(R.drawable.ic_stat_link).setColor(ACCENT)
                .setContentTitle(name).setOnlyAlertOnce(true).setShowWhen(false);
        switch (state) {
            case "active":
            case "waiting":
                b.setContentText(c.getString(incoming ? R.string.receiving : R.string.sending))
                 .setProgress(100, a.optInt("pct"), "waiting".equals(state)).setOngoing(true)
                 .addAction(new Notification.Action.Builder(null, c.getString(android.R.string.cancel),
                         serviceCmd(c, nid, "{\"c\":\"cancel\",\"id\":" + JSONObject.quote(id) + "}")).build());
                break;
            case "done":
                b.setContentText(c.getString(incoming ? R.string.received : R.string.sent)).setAutoCancel(true);
                String uri = a.optString("uri", "");
                if (incoming && !uri.isEmpty() && !"null".equals(uri)) {
                    Intent v = new Intent(Intent.ACTION_VIEW).setDataAndType(Uri.parse(uri), a.optString("mime", "*/*"))
                            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
                    b.setContentIntent(PendingIntent.getActivity(c, nid, v, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
                }
                break;
            case "cancelled":
                nm.cancel(nid);
                return;
            default:
                String err = a.optString("error", "");
                b.setContentText(err.isEmpty() || "null".equals(err) ? c.getString(R.string.failed) : err).setAutoCancel(true);
        }
        nm.notify(nid, b.build());
    }

    /** Android blocks background activity starts, so a link from the laptop is a tap-to-open notification. */
    static void url(Context c, String href) {
        Intent v = new Intent(Intent.ACTION_VIEW, Uri.parse(href)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        Notification n = new Notification.Builder(c, CH_ALERT).setSmallIcon(R.drawable.ic_stat_link).setColor(ACCENT)
                .setContentTitle(c.getString(R.string.link_from_laptop)).setContentText(href).setAutoCancel(true)
                .setContentIntent(PendingIntent.getActivity(c, ID_URL, v, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT))
                .build();
        c.getSystemService(NotificationManager.class).notify(ID_URL, n);
    }
}
