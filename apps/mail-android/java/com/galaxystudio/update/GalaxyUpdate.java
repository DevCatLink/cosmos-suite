package com.galaxystudio.update;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInstaller;
import android.net.ConnectivityManager;
import android.net.Uri;
import android.os.PowerManager;
import android.provider.Settings;
import android.util.Log;
import android.widget.Toast;

import com.galaxystudio.kit.KitActivity;

import org.json.JSONObject;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Cosmos Update for the Android apps (Java side of galaxy-update's android.rs).
 *
 * >>> Interim module: galaxy-update has the shared Rust part (src/android.rs: signature + version
 * >>> checks, JNI nativeCheck/nativeVerifyFile) but no Java side / ANDROID.md yet. This class is
 * >>> that Java side; replace it with galaxy-update/android/ once it exists.
 *
 * Flow: GET <base>/<channel>/manifest.json + manifest.json.sig over HTTPS -> nativeCheck (Ed25519
 * with the key compiled into the app, channel, newer version) -> download the APK (unmetered only,
 * unless the user taps Install) -> SHA-256 via nativeVerifyFile -> PackageInstaller session; Android
 * shows its own confirmation. Automatic checks: at most once per 24 h, on unmetered networks, not in
 * power saving, and only while the app is open (no background job just for updates).
 */
public final class GalaxyUpdate {
    public static final String DEFAULT_BASE = "" /* your own server: "https://updates.example.com/galaxy-studio/" */;
    private static final String TAG = "GalaxyUpdate";
    private static final long DAY = 24L * 3600 * 1000;
    private static final ExecutorService IO = Executors.newSingleThreadExecutor();

    // state shown in the UI (the persistent part lives in SharedPreferences)
    private static volatile String status = "idle", message = "";
    private static volatile double progress;

    static native String nativeCheck(String manifestPath, String sigPath, String app, String currentVersion, String base, String channel);
    static native boolean nativeVerifyFile(String path, String sha256);

    private GalaxyUpdate() {}

    private static SharedPreferences prefs(Context c) { return c.getSharedPreferences("galaxy_update", Context.MODE_PRIVATE); }

    public static JSONObject state(Context c, String app) throws Exception {
        SharedPreferences p = prefs(c);
        String st = status;
        if (st.equals("idle")) st = p.getString("version", "").isEmpty() ? (p.getLong("last_check", 0) > 0 ? "uptodate" : "idle")
                : (apk(c, p).isFile() ? "ready" : "available");
        return new JSONObject().put("status", st).put("message", message).put("progress", progress)
                .put("version", p.getString("version", "")).put("notes", p.getString("notes", ""))
                .put("size", p.getLong("size", 0)).put("last_check", p.getLong("last_check", 0))
                .put("auto", p.getBoolean("auto", true)).put("channel", p.getString("channel", "stable"))
                .put("base", p.getString("base", DEFAULT_BASE)).put("current", current(c));
    }

    public static void set(Context c, JSONObject a) {
        SharedPreferences.Editor e = prefs(c).edit();
        if (a.has("auto")) e.putBoolean("auto", a.optBoolean("auto"));
        if (a.has("channel")) e.putString("channel", a.optString("channel").equals("beta") ? "beta" : "stable").remove("version");
        if (a.has("base")) {
            String b = a.optString("base").trim();
            e.putString("base", b.startsWith("https://") ? b : DEFAULT_BASE).remove("version");
        }
        e.apply();
        KitActivity.post("update");
    }

    /** On app start/resume: check if it's due and the conditions are right. */
    public static void autoCheck(Context c, String app) {
        SharedPreferences p = prefs(c);
        if (p.getString("base", DEFAULT_BASE).isEmpty() || !p.getBoolean("auto", true) || System.currentTimeMillis() - p.getLong("last_check", 0) < DAY) return;
        if (metered(c) || c.getSystemService(PowerManager.class).isPowerSaveMode()) return;
        check(c, app, false);
    }

    public static void check(Context c, String app, boolean forced) {
        if (status.equals("checking") || status.equals("downloading")) return;
        if (prefs(c).getString("base", DEFAULT_BASE).isEmpty()) {
            status = "error"; message = "No update server is set up."; KitActivity.post("update"); return;
        }
        Context ctx = c.getApplicationContext();
        status = "checking"; message = ""; KitActivity.post("update");
        IO.execute(() -> {
            try {
                SharedPreferences p = prefs(ctx);
                String base = p.getString("base", DEFAULT_BASE), channel = p.getString("channel", "stable");
                String root = (base.endsWith("/") ? base : base + "/") + channel + "/";
                File dir = new File(ctx.getCacheDir(), "updates");
                dir.mkdirs();
                File m = new File(dir, "manifest.json"), s = new File(dir, "manifest.json.sig");
                get(root + "manifest.json", m, 1 << 20, null);
                get(root + "manifest.json.sig", s, 1024, null);
                String r = nativeCheck(m.getPath(), s.getPath(), app, current(ctx), base, channel);
                p.edit().putLong("last_check", System.currentTimeMillis()).apply();
                if (r == null || r.isEmpty()) {
                    p.edit().remove("version").apply();
                    status = "idle"; message = "";
                } else if (r.startsWith("ERR\t")) {
                    status = "error"; message = r.substring(4);
                } else {
                    String[] f = r.split("\t", 6);
                    if (!f[1].equals(p.getString("version", ""))) deleteApks(dir);
                    p.edit().putString("version", f[1]).putString("url", f[2]).putString("sha", f[3])
                            .putLong("size", Long.parseLong(f[4])).putString("notes", f.length > 5 ? f[5] : "").apply();
                    status = "idle";
                    if (!metered(ctx)) download(ctx); // never on mobile data unless the user taps Install
                }
            } catch (Exception e) {
                Log.i(TAG, "check failed: " + e);
                status = "error"; message = friendly(e);
                if (!forced) message = ""; // automatic checks fail silently
                if (!forced) status = "idle";
            }
            KitActivity.post("update");
        });
    }

    private static void download(Context ctx) throws IOException {
        SharedPreferences p = prefs(ctx);
        File apk = apk(ctx, p);
        if (apk.isFile() && nativeVerifyFile(apk.getPath(), p.getString("sha", ""))) { status = "idle"; return; }
        status = "downloading"; progress = 0; KitActivity.post("update");
        File part = new File(apk.getPath() + ".part");
        long size = p.getLong("size", 0);
        get(p.getString("url", ""), part, Math.max(size, 1) + 1, n -> {
            double np = size > 0 ? (double) n / size : 0;
            if (np - progress >= 0.02 || np >= 1) { progress = np; KitActivity.post("update"); } // ≤ 50 UI updates
        });
        if (!nativeVerifyFile(part.getPath(), p.getString("sha", ""))) {
            part.delete();
            throw new IOException("The download was damaged (checksum mismatch)");
        }
        if (!part.renameTo(apk)) throw new IOException("Couldn't save the update");
        status = "idle";
    }

    /** "Install" in the Updates card: download if needed, then hand the APK to Android's installer. */
    public static void install(Activity a, String app) {
        Context ctx = a.getApplicationContext();
        if (!a.getPackageManager().canRequestPackageInstalls()) {
            Toast.makeText(a, "Allow installing updates for this app, then tap Install again", Toast.LENGTH_LONG).show();
            try { a.startActivity(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + a.getPackageName()))); } catch (Exception ignored) {}
            return;
        }
        SharedPreferences p = prefs(ctx);
        if (p.getString("version", "").isEmpty() || status.equals("downloading") || status.equals("checking")) return;
        IO.execute(() -> {
            try {
                download(ctx);
                commit(ctx, apk(ctx, p));
                status = "installing"; message = "";
            } catch (Exception e) {
                status = "error"; message = friendly(e);
            }
            KitActivity.post("update");
        });
    }

    private static void commit(Context ctx, File apk) throws IOException {
        PackageInstaller pi = ctx.getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams sp = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        sp.setAppPackageName(ctx.getPackageName());
        sp.setSize(apk.length());
        int id = pi.createSession(sp);
        try (PackageInstaller.Session s = pi.openSession(id)) {
            try (InputStream in = new FileInputStream(apk); OutputStream out = s.openWrite("base.apk", 0, apk.length())) {
                byte[] buf = new byte[256 * 1024];
                int n;
                while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
                s.fsync(out);
            }
            Intent cb = new Intent(ctx, InstallReceiver.class);
            PendingIntent pend = PendingIntent.getBroadcast(ctx, id, cb, PendingIntent.FLAG_MUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
            s.commit(pend.getIntentSender());
        }
    }

    private static File apk(Context c, SharedPreferences p) {
        return new File(new File(c.getCacheDir(), "updates"), "update-" + p.getString("version", "x").replaceAll("[^0-9A-Za-z.+-]", "_") + ".apk");
    }

    private static void deleteApks(File dir) {
        File[] fs = dir.listFiles();
        if (fs != null) for (File f : fs) if (f.getName().endsWith(".apk") || f.getName().endsWith(".part")) f.delete();
    }

    static String current(Context c) {
        try { return c.getPackageManager().getPackageInfo(c.getPackageName(), 0).versionName; } catch (Exception e) { return "0"; }
    }

    static boolean metered(Context c) {
        ConnectivityManager cm = c.getSystemService(ConnectivityManager.class);
        return cm == null || cm.isActiveNetworkMetered();
    }

    interface Progress { void at(long bytes); }

    /** HTTPS GET into a file, at most `max` bytes. */
    private static void get(String url, File out, long max, Progress prog) throws IOException {
        if (!url.startsWith("https://")) throw new IOException("Updates need an https:// address");
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        c.setConnectTimeout(15000);
        c.setReadTimeout(30000);
        c.setInstanceFollowRedirects(true);
        try {
            int code = c.getResponseCode();
            if (code == 404) throw new IOException("Nothing published on this channel yet");
            if (code != 200) throw new IOException("The update server answered " + code);
            try (InputStream in = c.getInputStream(); OutputStream o = new FileOutputStream(out)) {
                byte[] buf = new byte[64 * 1024];
                long total = 0;
                int n;
                while ((n = in.read(buf)) > 0) {
                    total += n;
                    if (total > max) throw new IOException("The server sent more data than expected");
                    o.write(buf, 0, n);
                    if (prog != null) prog.at(total);
                }
            }
        } finally { c.disconnect(); }
    }

    private static String friendly(Exception e) {
        if (e instanceof java.net.UnknownHostException) return "No connection to the update server";
        if (e instanceof java.net.SocketTimeoutException) return "The update server didn't answer";
        if (e instanceof javax.net.ssl.SSLException) return "The update server's certificate isn't trusted";
        String m = e.getMessage();
        return m == null ? e.getClass().getSimpleName() : m;
    }
}
