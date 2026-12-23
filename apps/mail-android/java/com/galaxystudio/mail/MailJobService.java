package com.galaxystudio.mail;

import android.app.ActivityManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.os.SystemClock;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.nio.file.Files;

/**
 * Periodic background check (JobScheduler, ≥ 30 min, unmetered networks by default): new inbox
 * mail → notifications. Runs in the main process with the small libmailjob (no UI, no GPU); never
 * while the app is on screen (the app's own IDLE connection is live then).
 */
public class MailJobService extends JobService {
    static final int JOB = 1;
    static final String TAG = "GalaxyMail";
    static final String CH = "mail";
    private volatile Thread worker;

    /** {enabled, minutes, unmetered} from the app's settings. */
    static void schedule(Context c, boolean enabled, int minutes, boolean unmetered) {
        JobScheduler js = c.getSystemService(JobScheduler.class);
        if (!enabled) { js.cancel(JOB); return; }
        long ms = Math.max(30, minutes) * 60_000L;
        JobInfo ji = new JobInfo.Builder(JOB, new ComponentName(c, MailJobService.class))
                .setPeriodic(ms, ms / 4)
                .setRequiredNetworkType(unmetered ? JobInfo.NETWORK_TYPE_UNMETERED : JobInfo.NETWORK_TYPE_ANY)
                .setRequiresBatteryNotLow(true)
                .setPersisted(true)
                .build();
        js.schedule(ji);
    }

    @Override public boolean onStartJob(JobParameters p) {
        if (uiVisible()) return false;
        worker = new Thread(() -> {
            long t0 = SystemClock.elapsedRealtime();
            try { run(); } catch (Throwable t) { Log.w(TAG, "job", t); }
            stats(SystemClock.elapsedRealtime() - t0);
            jobFinished(p, false);
        }, "mailjob");
        worker.start();
        return true;
    }

    @Override public boolean onStopJob(JobParameters p) { return false; }

    /** The UI process stays around long after the app was left; only a visible one looks for mail itself. */
    private boolean uiVisible() {
        ActivityManager am = getSystemService(ActivityManager.class);
        if (am.getRunningAppProcesses() == null) return false;
        for (ActivityManager.RunningAppProcessInfo i : am.getRunningAppProcesses())
            if (i.processName.endsWith(":ui") && i.importance <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_VISIBLE) return true;
        return false;
    }

    private void run() throws Exception {
        File acc = new File(getFilesDir(), "mail/accounts.json");
        if (!acc.isFile()) return;
        JSONArray accounts = new JSONArray(new String(Files.readAllBytes(acc.toPath()), "UTF-8"));
        JSONObject secrets = new JSONObject();
        for (int i = 0; i < accounts.length(); i++) {
            String id = accounts.getJSONObject(i).optString("id");
            String pw = Secrets.get(this, id);
            if (pw != null) secrets.put(id, pw);
        }
        String out = MailJob.nativeCheck(getFilesDir().getAbsolutePath(), secrets.toString());
        notify(this, new JSONArray(out));
    }

    /** One notification per new message, grouped per account; tap opens it. */
    static void notify(Context c, JSONArray msgs) throws Exception {
        if (msgs.length() == 0) return;
        NotificationManager nm = c.getSystemService(NotificationManager.class);
        nm.createNotificationChannel(new NotificationChannel(CH, "New mail", NotificationManager.IMPORTANCE_DEFAULT));
        for (int i = 0; i < msgs.length(); i++) {
            JSONObject m = msgs.getJSONObject(i);
            Intent open = new Intent(c, MailActivity.class).setAction("com.galaxystudio.mail.OPEN")
                    .putExtra("acct", m.optString("acct")).putExtra("folder", m.optString("folder")).putExtra("uid", m.optLong("uid"))
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            int id = (m.optString("acct") + m.optLong("uid")).hashCode();
            PendingIntent pi = PendingIntent.getActivity(c, id, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
            Notification n = new Notification.Builder(c, CH)
                    .setSmallIcon(R.drawable.ic_stat_mail)
                    .setContentTitle(m.optString("from"))
                    .setContentText(m.optString("subject"))
                    .setSubText(m.optString("email"))
                    .setGroup("mail:" + m.optString("acct"))
                    .setColor(0xFF3E91FF)
                    .setAutoCancel(true)
                    .setContentIntent(pi)
                    .setWhen(m.optLong("date") * 1000)
                    .setShowWhen(true)
                    .build();
            nm.notify(id, n);
        }
    }

    /** Counters for the "Battery & memory" screen. */
    private void stats(long ms) {
        getSharedPreferences("jobstats", MODE_PRIVATE).edit()
                .putLong("runs", getSharedPreferences("jobstats", MODE_PRIVATE).getLong("runs", 0) + 1)
                .putLong("last", System.currentTimeMillis()).putLong("last_ms", ms).apply();
    }
}
