package com.galaxystudio.link;

import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.util.Log;

/**
 * Cosmos Relay pick-up: Android's periodic job (15 min minimum; Doze stretches it) on an unmetered
 * network by default. It starts the core in this process (no foreground service), asks for one
 * relay-server pass and finishes when the core reports "relay_job_done". No other background
 * polling exists: otherwise the relay only runs when the app opens or a file is sent.
 */
public class RelayJob extends JobService {
    static final int JOB_ID = 4711;
    private static volatile JobParameters current;
    private static volatile RelayJob inst;

    @Override public boolean onStartJob(JobParameters params) {
        current = params;
        inst = this;
        Bridge.javaEvents.incrementAndGet();
        Bridge.ensureCore(this);
        Native.cmd("{\"c\":\"relay_sync\",\"job\":true}");
        return true; // finished asynchronously (done())
    }

    @Override public boolean onStopJob(JobParameters params) {
        try { Native.cmd("{\"c\":\"relay_stop\"}"); } catch (Throwable ignored) {}
        current = null;
        return true; // try again later; uploads and downloads resume where they stopped
    }

    /** Core: the pass is over. */
    static void done() {
        RelayJob j = inst;
        JobParameters p = current;
        current = null;
        if (j != null && p != null) j.jobFinished(p, false);
    }

    /** Core: (un)schedule to match the settings. */
    static void schedule(Context c, boolean on, boolean anyNetwork) {
        JobScheduler js = c.getSystemService(JobScheduler.class);
        if (js == null) return;
        if (!on) { js.cancel(JOB_ID); return; }
        int net = anyNetwork ? JobInfo.NETWORK_TYPE_ANY : JobInfo.NETWORK_TYPE_UNMETERED;
        JobInfo old = js.getPendingJob(JOB_ID);
        if (old != null && old.getNetworkType() == net) return; // already scheduled like this
        JobInfo ji = new JobInfo.Builder(JOB_ID, new ComponentName(c, RelayJob.class))
                .setRequiredNetworkType(net)
                .setPeriodic(15 * 60_000L, 5 * 60_000L)
                .setPersisted(true)
                .setRequiresBatteryNotLow(true)
                .build();
        int r = js.schedule(ji);
        if (r != JobScheduler.RESULT_SUCCESS) Log.w(Bridge.TAG, "relay job not scheduled");
    }
}
