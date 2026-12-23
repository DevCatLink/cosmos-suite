package com.galaxystudio.link;

import android.content.Context;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.os.Build;
import android.os.Debug;
import android.provider.Settings;
import android.util.Log;

import org.json.JSONObject;

import java.util.concurrent.atomic.AtomicLong;

/**
 * Rust -> Java: liblinkcore calls {@link #call(String, String)} for every Android side effect.
 * One static method keeps the JNI surface tiny; this class dispatches by op name.
 */
public final class Bridge {
    static final String TAG = "GalaxyLink";
    private Bridge() {}

    /** Application context, set before the core starts. */
    static volatile Context app;

    // Settings mirrored from the core ("settings" op) so receivers can skip work cheaply.
    static volatile boolean paired, clipSync, notifFwd, calSync, media = true, battery = true, keepDoze;
    static volatile String calIds = "[]";

    /** Broadcasts/callbacks handled by the Java side (shown on the Battery & memory screen). */
    static final AtomicLong javaEvents = new AtomicLong();

    /** Start the core in this process if it isn't running yet (service, share sheet, tile). */
    static void ensureCore(Context c) {
        app = c.getApplicationContext();
        if (Native.running()) return;
        String version = "1.0";
        try { version = app.getPackageManager().getPackageInfo(app.getPackageName(), 0).versionName; } catch (Exception ignored) {}
        Native.init(app.getFilesDir().getAbsolutePath(), deviceName(app), Build.MODEL, version);
    }

    static String deviceName(Context c) {
        String n = Settings.Global.getString(c.getContentResolver(), Settings.Global.DEVICE_NAME);
        return n != null && !n.isEmpty() ? n : Build.MODEL;
    }

    static void cmd(JSONObject o) { Native.cmd(o.toString()); }

    /** Called from Rust (core thread). Returns JSON or null. Never throws into native code. */
    public static String call(String op, String json) {
        try {
            JSONObject a = new JSONObject(json);
            Context c = app;
            if (c == null) return null;
            switch (op) {
                case "settings": applySettings(a); return null;
                case "status": Notes.status(c, a.optString("text"), a.optBoolean("connected")); return null;
                case "progress": Notes.progress(c, a); return null;
                case "incoming_open": return Files.open(c, a);
                case "incoming_finish": Files.finish(c, a.optString("uri"), a.optBoolean("ok")); return null;
                case "clip_set": Clip.set(c, a.optString("text")); return null;
                case "open_url": Notes.url(c, a.optString("href")); return null;
                case "ring": if (a.optBoolean("on")) Ringer.start(c); else Ringer.stop(c); return null;
                case "media_cmd": Media.command(c, a.optString("cmd")); return null;
                case "media_custom": Media.custom(a.optString("action")); return null;
                case "media_seek": Media.seek(a.optLong("pos_ms")); return null;
                case "notif_action": NotifListener.act(a.optString("key"), a.optString("action"), a.isNull("reply_text") ? null : a.optString("reply_text")); return null;
                case "notif_dismiss": NotifListener.dismiss(a.optString("key")); return null;
                case "cal_query": return Cal.query(c, a.optJSONArray("ids"));
                case "cal_write": return Cal.write(c, a);
                case "wake": LinkService.transferLocks(c, a.optBoolean("on")); return null;
                case "discover": Disco.start(c, a.optLong("ms", 10000)); return null;
                case "stop_self": LinkService.stopSelfAndWait(c, a.optBoolean("paired")); return null;
                case "battery": return LinkService.batteryJson(c);
                case "relay_net": return relayNet(c);
                case "relay_schedule": RelayJob.schedule(c, a.optBoolean("on"), a.optBoolean("any_network")); return null;
                case "relay_job_done": RelayJob.done(); return null;
                case "mem": {
                    Debug.MemoryInfo mi = new Debug.MemoryInfo();
                    Debug.getMemoryInfo(mi);
                    return new JSONObject().put("pss_kb", mi.getTotalPss()).put("java_events", javaEvents.get()).toString();
                }
                default: Log.w(TAG, "unknown bridge op " + op); return null;
            }
        } catch (Throwable t) {
            Log.w(TAG, "bridge " + op + " failed", t);
            return null;
        }
    }

    /** Cosmos Relay: is there internet right now, and is it free (Wi-Fi / unmetered)? */
    private static String relayNet(Context c) throws Exception {
        ConnectivityManager cm = c.getSystemService(ConnectivityManager.class);
        Network n = cm == null ? null : cm.getActiveNetwork();
        NetworkCapabilities nc = n == null ? null : cm.getNetworkCapabilities(n);
        boolean internet = nc != null && nc.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                && nc.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED);
        boolean unmetered = nc != null && (nc.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
                || nc.hasCapability(NetworkCapabilities.NET_CAPABILITY_TEMPORARILY_NOT_METERED));
        return new JSONObject().put("internet", internet).put("unmetered", unmetered).toString();
    }

    private static void applySettings(JSONObject a) {
        JSONObject s = a.optJSONObject("settings");
        paired = a.optBoolean("paired");
        if (s == null) return;
        clipSync = s.optBoolean("clip_sync");
        notifFwd = s.optBoolean("notif_fwd");
        calSync = s.optBoolean("cal_sync");
        media = s.optBoolean("media", true);
        battery = s.optBoolean("battery", true);
        keepDoze = s.optBoolean("keep_doze");
        calIds = String.valueOf(s.optJSONArray("cal_ids"));
        LinkService svc = LinkService.inst;
        if (svc != null) svc.main.post(svc::applySettings);
    }
}
