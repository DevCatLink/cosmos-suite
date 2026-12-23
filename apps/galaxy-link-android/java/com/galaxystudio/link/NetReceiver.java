package com.galaxystudio.link;

import android.app.Notification;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.net.ConnectivityManager;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.os.PowerManager;
import android.util.Log;

import org.json.JSONObject;

import java.io.File;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

/**
 * Waits for Wi-Fi while no service runs: ConnectivityManager delivers a PendingIntent when a
 * Wi-Fi network appears (the process may be dead meanwhile; nothing polls). Also restarts the
 * link after boot/update.
 *
 * Android 12+ only lets background apps start a foreground service in exempt cases (boot, battery
 * optimisation off = "Keep connected in Doze"). Otherwise we probe the laptop's last address once
 * and, if it answers, post a quiet "tap to connect" notification (a tap is allowed to start it).
 */
public class NetReceiver extends BroadcastReceiver {
    static final String ACTION_WIFI = "com.galaxystudio.link.WIFI";

    private static PendingIntent pi(Context c) {
        Intent i = new Intent(c, NetReceiver.class).setAction(ACTION_WIFI);
        // Mutable: the system adds the Network to the intent.
        return PendingIntent.getBroadcast(c, 0, i, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_MUTABLE);
    }

    static void arm(Context c) {
        ConnectivityManager cm = c.getSystemService(ConnectivityManager.class);
        cm.registerNetworkCallback(new NetworkRequest.Builder().addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET).build(), pi(c));
    }

    static void disarm(Context c) {
        try { c.getSystemService(ConnectivityManager.class).unregisterNetworkCallback(pi(c)); } catch (Exception ignored) {}
    }

    static boolean paired(Context c) {
        try {
            String s = new String(Files.readAllBytes(new File(c.getFilesDir(), "trust.json").toPath()), StandardCharsets.UTF_8);
            return new JSONObject(s).optJSONArray("peers") != null && new JSONObject(s).optJSONArray("peers").length() > 0;
        } catch (Exception e) {
            return false;
        }
    }

    @Override public void onReceive(Context c, Intent intent) {
        String a = intent.getAction();
        if (!paired(c)) return;
        if (Intent.ACTION_BOOT_COMPLETED.equals(a) || Intent.ACTION_MY_PACKAGE_REPLACED.equals(a)) {
            LinkService.start(c, null); // exempt from the background-start restriction
            return;
        }
        if (!ACTION_WIFI.equals(a) || LinkService.inst != null) return;
        PowerManager pm = c.getSystemService(PowerManager.class);
        if (pm.isIgnoringBatteryOptimizations(c.getPackageName())) { LinkService.start(c, null); return; }
        PendingResult pr = goAsync();
        Context app = c.getApplicationContext();
        new Thread(() -> {
            try { if (laptopAnswers(app)) offerConnect(app); } finally { pr.finish(); }
        }, "link-probe").start();
    }

    /** One TCP connect to the last known address (3 s), no TLS: just "is the laptop on this network?". */
    private static boolean laptopAnswers(Context c) {
        try {
            String s = new String(Files.readAllBytes(new File(c.getFilesDir(), "peer.json").toPath()), StandardCharsets.UTF_8);
            String addr = new JSONObject(s).optString("last_addr", "");
            int colon = addr.lastIndexOf(':');
            if (colon <= 0) return false;
            String host = addr.substring(0, colon).replace("[", "").replace("]", "");
            int port = Integer.parseInt(addr.substring(colon + 1));
            try (Socket so = new Socket()) { so.connect(new InetSocketAddress(host, port), 3000); return true; }
        } catch (Exception e) {
            Log.i(Bridge.TAG, "laptop probe: " + e);
            return false;
        }
    }

    private static void offerConnect(Context c) {
        Notes.channels(c);
        Notification n = new Notification.Builder(c, Notes.CH_LINK).setSmallIcon(R.drawable.ic_stat_link)
                .setContentTitle(c.getString(R.string.nearby_title)).setContentText(c.getString(R.string.nearby_text))
                .setAutoCancel(true).setTimeoutAfter(30 * 60_000L)
                .setContentIntent(Notes.serviceCmd(c, Notes.ID_NEARBY, "{\"c\":\"discover\"}")).build();
        c.getSystemService(NotificationManager.class).notify(Notes.ID_NEARBY, n);
    }
}
