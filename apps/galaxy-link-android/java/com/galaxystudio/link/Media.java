package com.galaxystudio.link;

import android.content.ComponentName;
import android.content.Context;
import android.graphics.Bitmap;
import android.media.MediaMetadata;
import android.media.session.MediaController;
import android.media.session.MediaSessionManager;
import android.media.session.PlaybackState;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.List;

/**
 * Phone media <-> laptop: reports the top media session (title/artist/playing) and executes
 * media_cmd from the laptop. Needs notification-listener access (Android's rule for reading sessions).
 */
final class Media {
    private Media() {}
    private static MediaSessionManager msm;
    private static MediaController top;
    private static final Handler H = new Handler(Looper.getMainLooper());

    private static final MediaSessionManager.OnActiveSessionsChangedListener SESSIONS = Media::onSessions;
    private static final MediaController.Callback CB = new MediaController.Callback() {
        @Override public void onMetadataChanged(MediaMetadata m) { Bridge.javaEvents.incrementAndGet(); report(); }
        @Override public void onPlaybackStateChanged(PlaybackState s) { Bridge.javaEvents.incrementAndGet(); report(); }
    };

    static void start(Context c) {
        if (msm != null || !NotifListener.permitted(c)) return;
        ctx = c.getApplicationContext();
        try {
            msm = c.getSystemService(MediaSessionManager.class);
            ComponentName cn = new ComponentName(c, NotifListener.class);
            msm.addOnActiveSessionsChangedListener(SESSIONS, cn, H);
            onSessions(msm.getActiveSessions(cn));
        } catch (SecurityException e) {
            msm = null;
            Log.i(Bridge.TAG, "media sessions need notification access");
        }
    }

    static void stop(Context c) {
        if (msm == null) return;
        msm.removeOnActiveSessionsChangedListener(SESSIONS);
        if (top != null) top.unregisterCallback(CB);
        top = null;
        msm = null;
    }

    private static void onSessions(List<MediaController> list) {
        Bridge.javaEvents.incrementAndGet();
        MediaController next = list == null || list.isEmpty() ? null : list.get(0);
        if (top != null && next != null && top.getSessionToken().equals(next.getSessionToken())) return;
        if (top != null) top.unregisterCallback(CB);
        top = next;
        if (top != null) top.registerCallback(CB, H);
        report();
    }

    /** Last cover sent to the core (its id), so the JPEG is encoded and sent only on change. */
    private static String lastArtId;
    private static Context ctx;

    private static void report() {
        try {
            String title = "", artist = "", album = "", app = "";
            boolean playing = false;
            long pos = -1, dur = -1;
            JSONArray actions = new JSONArray();
            String artB64 = null, artId = null;
            if (top != null) {
                MediaMetadata m = top.getMetadata();
                if (m != null) {
                    CharSequence t = m.getText(MediaMetadata.METADATA_KEY_TITLE);
                    CharSequence a = m.getText(MediaMetadata.METADATA_KEY_ARTIST);
                    CharSequence al = m.getText(MediaMetadata.METADATA_KEY_ALBUM);
                    title = t == null ? "" : t.toString();
                    artist = a == null ? "" : a.toString();
                    album = al == null ? "" : al.toString();
                    dur = m.getLong(MediaMetadata.METADATA_KEY_DURATION);
                    Bitmap art = m.getBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART);
                    if (art == null) art = m.getBitmap(MediaMetadata.METADATA_KEY_ART);
                    if (art == null) art = m.getBitmap(MediaMetadata.METADATA_KEY_DISPLAY_ICON);
                    if (art != null) {
                        artId = Integer.toHexString(System.identityHashCode(art) ^ art.getGenerationId() ^ (title + album).hashCode());
                        if (!artId.equals(lastArtId)) artB64 = jpeg(art);
                    }
                }
                PlaybackState s = top.getPlaybackState();
                playing = s != null && s.getState() == PlaybackState.STATE_PLAYING;
                if (s != null) {
                    // position now (the laptop advances it while playing)
                    long p = s.getPosition();
                    if (playing && s.getLastPositionUpdateTime() > 0) p += (long) ((android.os.SystemClock.elapsedRealtime() - s.getLastPositionUpdateTime()) * s.getPlaybackSpeed());
                    pos = Math.max(0, p);
                    for (PlaybackState.CustomAction ca : s.getCustomActions()) {
                        actions.put(new JSONObject().put("id", ca.getAction()).put("title", ca.getName() == null ? "" : ca.getName().toString()));
                    }
                }
                app = top.getPackageName();
            }
            JSONObject o = new JSONObject().put("c", "media").put("title", title).put("artist", artist).put("playing", playing).put("app", app)
                    .put("album", album).put("actions", actions);
            if (pos >= 0) o.put("pos_ms", pos);
            if (dur > 0) o.put("dur_ms", dur);
            if (artId != null) o.put("art_id", artId);
            if (artB64 != null) { o.put("art_b64", artB64); lastArtId = artId; }
            if (!app.isEmpty() && ctx != null) {
                o.put("label", NotifListener.label(ctx, app));
                byte[] ic = NotifListener.icon(ctx, app);
                if (ic != null) {
                    String key = NotifListener.iconKey(ctx, app, ic);
                    o.put("icon_key", key);
                    // the core keeps it for the laptop's app_icon_req
                    Bridge.cmd(new JSONObject().put("c", "app_icon").put("key", key).put("pkg", app).put("label", NotifListener.label(ctx, app))
                            .put("b64", android.util.Base64.encodeToString(ic, android.util.Base64.NO_WRAP)));
                }
            }
            Bridge.cmd(o);
        } catch (Exception ignored) {}
    }

    /** The cover as a JPEG of at most 256 px (base64), or null. */
    private static String jpeg(Bitmap art) {
        try {
            int w = art.getWidth(), h = art.getHeight();
            float k = Math.min(1f, 256f / Math.max(w, h));
            Bitmap b = k < 1f ? Bitmap.createScaledBitmap(art, Math.max(1, Math.round(w * k)), Math.max(1, Math.round(h * k)), true) : art;
            java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
            b.compress(Bitmap.CompressFormat.JPEG, 82, out);
            if (b != art) b.recycle();
            return android.util.Base64.encodeToString(out.toByteArray(), android.util.Base64.NO_WRAP);
        } catch (Exception e) {
            return null;
        }
    }

    /** media_action from the laptop: one of the player's own buttons (Spotify's heart …). */
    static void custom(String action) {
        H.post(() -> {
            MediaController m = top;
            if (m == null || action == null || action.isEmpty()) return;
            m.getTransportControls().sendCustomAction(action, null);
        });
    }

    /** media_seek from the laptop. */
    static void seek(long posMs) {
        H.post(() -> { MediaController m = top; if (m != null) m.getTransportControls().seekTo(Math.max(0, posMs)); });
    }

    /** media_cmd from the laptop: play | pause | next | prev. */
    static void command(Context c, String cmd) {
        H.post(() -> {
            MediaController m = top;
            if (m == null) {
                try {
                    List<MediaController> l = c.getSystemService(MediaSessionManager.class).getActiveSessions(new ComponentName(c, NotifListener.class));
                    if (!l.isEmpty()) m = l.get(0);
                } catch (SecurityException ignored) {}
            }
            if (m == null) return;
            MediaController.TransportControls t = m.getTransportControls();
            switch (cmd) {
                case "play": t.play(); break;
                case "pause": t.pause(); break;
                case "next": t.skipToNext(); break;
                case "prev": t.skipToPrevious(); break;
                default: break;
            }
        });
    }
}
