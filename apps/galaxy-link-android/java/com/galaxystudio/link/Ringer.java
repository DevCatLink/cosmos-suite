package com.galaxystudio.link;

import android.app.Notification;
import android.app.NotificationManager;
import android.content.Context;
import android.media.AudioAttributes;
import android.media.AudioManager;
import android.media.Ringtone;
import android.media.RingtoneManager;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.os.VibrationAttributes;
import android.os.VibrationEffect;
import android.os.Vibrator;

/**
 * "Find my phone": loops the alarm sound on the alarm stream at full volume (alarms play even when
 * the ringer is silent), vibrates, and shows a Stop button. Stops by itself after 60 s.
 */
final class Ringer {
    private Ringer() {}
    private static Ringtone tone;
    private static int savedVolume = -1;
    private static final Handler H = new Handler(Looper.getMainLooper());
    private static final Runnable AUTO_STOP = () -> Native.cmd("{\"c\":\"ring_stop\"}");

    static synchronized void start(Context c) {
        if (tone != null) return;
        AudioManager am = c.getSystemService(AudioManager.class);
        savedVolume = am.getStreamVolume(AudioManager.STREAM_ALARM);
        am.setStreamVolume(AudioManager.STREAM_ALARM, am.getStreamMaxVolume(AudioManager.STREAM_ALARM), 0);
        Uri u = RingtoneManager.getDefaultUri(RingtoneManager.TYPE_ALARM);
        if (u == null) u = RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE);
        tone = RingtoneManager.getRingtone(c, u);
        if (tone != null) {
            tone.setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ALARM)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build());
            tone.setLooping(true);
            tone.play();
        }
        Vibrator v = c.getSystemService(Vibrator.class);
        if (v != null) v.vibrate(VibrationEffect.createWaveform(new long[]{0, 600, 400}, 0),
                VibrationAttributes.createForUsage(VibrationAttributes.USAGE_ALARM));
        Notification n = new Notification.Builder(c, Notes.CH_ALERT).setSmallIcon(R.drawable.ic_stat_link)
                .setContentTitle(c.getString(R.string.ringing_title)).setContentText(c.getString(R.string.ringing_text))
                .setOngoing(true).setCategory(Notification.CATEGORY_ALARM)
                .setContentIntent(Notes.openApp(c))
                .addAction(new Notification.Action.Builder(null, c.getString(R.string.stop), Notes.serviceCmd(c, Notes.ID_RING, "{\"c\":\"ring_stop\"}")).build())
                .build();
        c.getSystemService(NotificationManager.class).notify(Notes.ID_RING, n);
        H.postDelayed(AUTO_STOP, 60_000);
    }

    static synchronized void stop(Context c) {
        H.removeCallbacks(AUTO_STOP);
        if (tone != null) { tone.stop(); tone = null; }
        Vibrator v = c.getSystemService(Vibrator.class);
        if (v != null) v.cancel();
        if (savedVolume >= 0) {
            c.getSystemService(AudioManager.class).setStreamVolume(AudioManager.STREAM_ALARM, savedVolume, 0);
            savedVolume = -1;
        }
        c.getSystemService(NotificationManager.class).cancel(Notes.ID_RING);
    }
}
