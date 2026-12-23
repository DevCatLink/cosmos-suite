package com.galaxystudio.update;

import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.BroadcastReceiver;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.URL;
import java.security.KeyStore;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;
import javax.net.ssl.HttpsURLConnection;

/**
 * Cosmos Update for the Android companion apps (phone + tablet).
 *
 * Java does what only Java can (HTTPS, JobScheduler, PackageInstaller, notifications); the Rust
 * library (galaxy_update::android, linked into the app's own .so) checks the Ed25519 signature,
 * picks the APK and verifies its SHA-256 — the same code and key as on the laptop.
 *
 * Flow: a daily job (unmetered network + charging) downloads manifest.json + .sig over HTTPS,
 * asks Rust whether a newer APK exists, downloads and verifies it, then shows a notification
 * "Update ready – tap to install". Tapping opens InstallActivity, which hands the APK to
 * PackageInstaller; Android asks the user to confirm. Nothing installs without that tap.
 */
public final class GalaxyUpdate {
    private GalaxyUpdate() {}

    static final String PREFS = "galaxy_update";
    static final String DEFAULT_BASE = "" /* your own server: "https://updates.example.com/galaxy-studio/" */;
    static final String CHANNEL_ID = "galaxy_update";
    static final int JOB_ID = 0x6A1A;

    // galaxy_update::android (feature "android-jni"); see ANDROID.md for the return format
    static native String nativeCheck(String manifestPath, String sigPath, String app, String currentVersion, String base, String channel);
    static native boolean nativeVerifyFile(String path, String sha256);

    /** Loads the app's Rust library (named by meta-data com.galaxystudio.update.lib). */
    static void ensureLoaded(Context c) throws Exception {
        ApplicationInfo ai = c.getPackageManager().getApplicationInfo(c.getPackageName(), PackageManager.GET_META_DATA);
        String lib = ai.metaData != null ? ai.metaData.getString("com.galaxystudio.update.lib") : null;
        System.loadLibrary(lib != null ? lib : "main"); // loading twice is a no-op
    }

    static String appId(Context c) throws Exception {
        ApplicationInfo ai = c.getPackageManager().getApplicationInfo(c.getPackageName(), PackageManager.GET_META_DATA);
        return ai.metaData.getString("com.galaxystudio.update.app"); // e.g. "Link"
    }

    static String version(Context c) throws Exception {
        PackageInfo pi = c.getPackageManager().getPackageInfo(c.getPackageName(), 0);
        return pi.versionName;
    }

    public static SharedPreferences prefs(Context c) { return c.getSharedPreferences(PREFS, Context.MODE_PRIVATE); }

    /** Call once from the app's start (idempotent): the daily background check. */
    public static void schedule(Context c) {
        JobScheduler js = c.getSystemService(JobScheduler.class);
        if (js.getPendingJob(JOB_ID) != null) return;
        js.schedule(new JobInfo.Builder(JOB_ID, new ComponentName(c, Job.class))
                .setPeriodic(24L * 3600 * 1000)
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_UNMETERED) // never on mobile data
                .setRequiresCharging(true)
                .setPersisted(true)
                .build());
    }

    /**
     * Check + download (blocking: call on a background thread). Returns a short plain-language
     * result for a "Check now" button. Shows the notification when an update is ready.
     */
    public static String checkNow(Context c) {
        if (base(c).equals("/")) return "No update server is set up.";
        try {
            ensureLoaded(c);
            SharedPreferences p = prefs(c);
            String base = base(c);
            String channel = p.getString("channel", "stable");
            File dir = new File(c.getCacheDir(), "galaxy-update");
            dir.mkdirs();
            File m = new File(dir, "manifest.json"), s = new File(dir, "manifest.json.sig");
            fetch(c, base + channel + "/manifest.json", m);
            fetch(c, base + channel + "/manifest.json.sig", s);
            String r = nativeCheck(m.getPath(), s.getPath(), appId(c), version(c), base, channel);
            p.edit().putLong("last_check", System.currentTimeMillis()).apply();
            if (r.isEmpty()) return "You have the latest version.";
            String[] f = r.split("\t", -1);
            if (f[0].equals("ERR")) return f.length > 1 ? f[1] : "Update check failed.";
            String ver = f[1], url = f[2], sha = f[3];
            File apk = new File(dir, appId(c) + "-" + ver + ".apk");
            if (!(apk.exists() && nativeVerifyFile(apk.getPath(), sha))) {
                File part = new File(dir, apk.getName() + ".part");
                fetch(c, url, part);
                if (!nativeVerifyFile(part.getPath(), sha)) { part.delete(); return "The download was damaged, so it was thrown away."; }
                part.renameTo(apk);
            }
            p.edit().putString("ready_apk", apk.getPath()).putString("ready_version", ver).apply();
            notifyReady(c, ver);
            return "Version " + ver + " is ready. Tap the notification to install it.";
        } catch (NeedsCode e) {
            return "The downloads are private. Enter the access code that Cosmos Update shows on your laptop.";
        } catch (Exception e) {
            return "Couldn't reach the update server. Try again later.";
        }
    }

    /** The server wants the access code for private downloads and has none, or a wrong one, from here. */
    static final class NeedsCode extends Exception {}

    static String base(Context c) {
        String b = prefs(c).getString("base", DEFAULT_BASE);
        return b.endsWith("/") ? b : b + "/";
    }

    static void fetch(Context c, String url, File out) throws Exception {
        HttpsURLConnection h = (HttpsURLConnection) new URL(url).openConnection(); // https only
        h.setConnectTimeout(15000);
        h.setReadTimeout(30000);
        h.setInstanceFollowRedirects(false); // the access code stays with this server
        String code = url.startsWith(base(c)) ? AccessCode.load(c) : null;
        if (code != null) h.setRequestProperty("Authorization", "Basic " + Base64.encodeToString(("galaxy:" + code).getBytes("US-ASCII"), Base64.NO_WRAP));
        int status = h.getResponseCode();
        if (status == 401) { h.disconnect(); throw new NeedsCode(); }
        if (status != 200) { h.disconnect(); throw new java.io.IOException("HTTP " + status); }
        try (InputStream in = h.getInputStream(); OutputStream o = new FileOutputStream(out)) {
            byte[] b = new byte[64 * 1024];
            for (int n; (n = in.read(b)) > 0; ) o.write(b, 0, n);
        } finally {
            h.disconnect();
        }
    }

    static void notifyReady(Context c, String ver) {
        NotificationManager nm = c.getSystemService(NotificationManager.class);
        if (!nm.areNotificationsEnabled()) return;
        nm.createNotificationChannel(new NotificationChannel(CHANNEL_ID, "Updates", NotificationManager.IMPORTANCE_LOW));
        PendingIntent pi = PendingIntent.getActivity(c, 1, new Intent(c, InstallActivity.class), PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        CharSequence label = c.getPackageManager().getApplicationLabel(c.getApplicationInfo());
        nm.notify(JOB_ID, new Notification.Builder(c, CHANNEL_ID)
                .setSmallIcon(android.R.drawable.stat_sys_download_done)
                .setContentTitle("Update ready")
                .setContentText(label + " " + ver + " – tap to install")
                .setContentIntent(pi)
                .setAutoCancel(true)
                .build());
    }

    /** Hand the verified APK to PackageInstaller (from a foreground activity: Android then asks to confirm). */
    public static void install(Activity a) throws Exception {
        String path = prefs(a).getString("ready_apk", null);
        if (path == null || !new File(path).exists()) return;
        PackageInstaller pi = a.getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams sp = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        sp.setAppPackageName(a.getPackageName());
        int id = pi.createSession(sp);
        try (PackageInstaller.Session s = pi.openSession(id)) {
            try (InputStream in = new FileInputStream(path); OutputStream o = s.openWrite("app.apk", 0, new File(path).length())) {
                byte[] b = new byte[256 * 1024];
                for (int n; (n = in.read(b)) > 0; ) o.write(b, 0, n);
                s.fsync(o);
            }
            Intent done = new Intent(a, InstallReceiver.class);
            s.commit(PendingIntent.getBroadcast(a, 2, done, PendingIntent.FLAG_MUTABLE | PendingIntent.FLAG_UPDATE_CURRENT).getIntentSender());
        }
    }

    /**
     * The access code for private downloads: stored encrypted with a key that never leaves the
     * phone's Keystore. Never log or show it.
     */
    public static final class AccessCode {
        private static final String LETTERS = "0123456789ABCDEFGHJKMNPQRSTVWXYZ", ALIAS = "galaxy_update_access";

        /** What the user typed, checked and stored. False = a typing mistake (same rules as access.rs). */
        public static boolean set(Context c, String typed) throws Exception {
            String s = typed.toUpperCase(java.util.Locale.ROOT).replaceAll("[\\s\\-\u2013\u2014]", "").replace('I', '1').replace('L', '1').replace('O', '0');
            if (s.length() != 25) return false;
            int sum = 0;
            for (int i = 0; i < 25; i++) {
                int v = LETTERS.indexOf(s.charAt(i));
                if (v < 0) return false;
                if (i < 24) sum += (2 * i + 1) * v; else if (sum % 32 != v) return false;
            }
            Cipher x = Cipher.getInstance("AES/GCM/NoPadding");
            x.init(Cipher.ENCRYPT_MODE, key());
            byte[] sealed = x.doFinal(s.getBytes("US-ASCII"));
            prefs(c).edit().putString("access", Base64.encodeToString(x.getIV(), Base64.NO_WRAP) + ":" + Base64.encodeToString(sealed, Base64.NO_WRAP)).apply();
            return true;
        }

        public static boolean stored(Context c) { return load(c) != null; }

        static String load(Context c) {
            try {
                String[] f = prefs(c).getString("access", "").split(":");
                if (f.length != 2) return null;
                Cipher x = Cipher.getInstance("AES/GCM/NoPadding");
                x.init(Cipher.DECRYPT_MODE, key(), new GCMParameterSpec(128, Base64.decode(f[0], Base64.NO_WRAP)));
                return new String(x.doFinal(Base64.decode(f[1], Base64.NO_WRAP)), "US-ASCII");
            } catch (Exception e) {
                return null; // e.g. restored from a backup of another phone: ask again
            }
        }

        private static SecretKey key() throws Exception {
            KeyStore ks = KeyStore.getInstance("AndroidKeyStore");
            ks.load(null);
            SecretKey k = (SecretKey) ks.getKey(ALIAS, null);
            if (k != null) return k;
            KeyGenerator g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
            g.init(new KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build());
            return g.generateKey();
        }
    }

    /** Daily background check (unmetered + charging). */
    public static final class Job extends JobService {
        @Override public boolean onStartJob(final JobParameters params) {
            new Thread(() -> { checkNow(getApplicationContext()); jobFinished(params, false); }).start();
            return true;
        }
        @Override public boolean onStopJob(JobParameters params) { return true; }
    }

    /** Opened from the notification: starts the install, then gets out of the way. */
    public static final class InstallActivity extends Activity {
        @Override protected void onCreate(Bundle b) {
            super.onCreate(b);
            try { install(this); } catch (Exception ignored) {}
            finish();
        }
    }

    /** PackageInstaller's answer: show Android's confirm screen, clean up after success. */
    public static final class InstallReceiver extends BroadcastReceiver {
        @Override public void onReceive(Context c, Intent i) {
            int st = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
            if (st == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                Intent confirm = i.getParcelableExtra(Intent.EXTRA_INTENT, Intent.class);
                if (confirm != null) { confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK); c.startActivity(confirm); }
            } else if (st == PackageInstaller.STATUS_SUCCESS) {
                String path = prefs(c).getString("ready_apk", null);
                if (path != null) new File(path).delete();
                prefs(c).edit().remove("ready_apk").remove("ready_version").apply();
            }
        }
    }
}
