package com.galaxystudio.gallery;

import android.app.Activity;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.Insets;
import android.graphics.drawable.GradientDrawable;
import android.media.AudioAttributes;
import android.media.MediaPlayer;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.WindowInsets;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.SeekBar;
import android.widget.TextView;

/**
 * Video player: android.media.MediaPlayer on a SurfaceView (hardware decoding, no extra libraries).
 * TRUE BLACK; controls fade after 3 s; tap toggles them. Lives in the ":ui" process with the gallery.
 */
public class PlayerActivity extends Activity implements SurfaceHolder.Callback {
    private static final int ACCENT = 0xFF3E91FF, TEXT = 0xFFF2F2F5, MUTED = 0xFF9A9BA3;
    private MediaPlayer mp;
    private SurfaceView surface;
    private FrameLayout root;
    private LinearLayout top, bottom;
    private TextView playBtn, time, back;
    private SeekBar seek;
    private final Handler h = new Handler(Looper.getMainLooper());
    /** `playing`: what the user wants; kept while the player is gone (another app in front, screen off). */
    private boolean prepared, controls = true, playing = true, inFront;
    private int videoW, videoH, position;

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        if (b != null) { position = b.getInt("pos"); playing = b.getBoolean("playing", true); }
        root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);
        surface = new SurfaceView(this);
        root.addView(surface, new FrameLayout.LayoutParams(-1, -1, Gravity.CENTER));
        surface.getHolder().addCallback(this);

        top = new LinearLayout(this);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.setBackgroundColor(0x99000000);
        back = button("‹", 30);
        back.setOnClickListener(v -> finish());
        TextView title = text(getIntent().getStringExtra("title"), 17, TEXT);
        title.setSingleLine(true);
        title.setEllipsize(android.text.TextUtils.TruncateAt.END);
        top.addView(back, new LinearLayout.LayoutParams(dp(52), dp(52)));
        top.addView(title, new LinearLayout.LayoutParams(0, -2, 1));
        root.addView(top, new FrameLayout.LayoutParams(-1, -2, Gravity.TOP));

        bottom = new LinearLayout(this);
        bottom.setGravity(Gravity.CENTER_VERTICAL);
        bottom.setPadding(dp(12), dp(8), dp(16), dp(8));
        bottom.setBackgroundColor(0x99000000);
        playBtn = button("❚❚", 18);
        GradientDrawable pill = new GradientDrawable();
        pill.setColor(ACCENT);
        pill.setCornerRadius(dp(24));
        playBtn.setBackground(pill);
        playBtn.setOnClickListener(v -> toggle());
        seek = new SeekBar(this);
        seek.setProgressTintList(ColorStateList.valueOf(ACCENT));
        seek.setThumbTintList(ColorStateList.valueOf(Color.WHITE));
        seek.setProgressBackgroundTintList(ColorStateList.valueOf(0xFF242428));
        seek.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onProgressChanged(SeekBar s, int p, boolean user) { if (user && prepared) { mp.seekTo(p, MediaPlayer.SEEK_CLOSEST); tick(); } }
            @Override public void onStartTrackingTouch(SeekBar s) { h.removeCallbacks(hide); }
            @Override public void onStopTrackingTouch(SeekBar s) { scheduleHide(); }
        });
        time = text("0:00", 14, MUTED);
        bottom.addView(playBtn, new LinearLayout.LayoutParams(dp(48), dp(48)));
        bottom.addView(seek, new LinearLayout.LayoutParams(0, -2, 1));
        bottom.addView(time);
        root.addView(bottom, new FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM));

        root.setOnClickListener(v -> show(!controls));
        root.setOnApplyWindowInsetsListener((v, ins) -> {
            Insets i = ins.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            top.setPadding(i.left + dp(4), i.top, i.right + dp(12), 0);
            bottom.setPadding(i.left + dp(12), dp(8), i.right + dp(16), i.bottom + dp(8));
            return ins;
        });
        root.addOnLayoutChangeListener((v, l, t, r, bt, ol, ot, or, ob) -> fit());
        setContentView(root);
    }

    private TextView text(String s, int sp, int color) {
        TextView t = new TextView(this);
        t.setText(s == null ? "" : s);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        t.setTextColor(color);
        return t;
    }

    private TextView button(String s, int sp) {
        TextView t = text(s, sp, TEXT);
        t.setGravity(Gravity.CENTER);
        return t;
    }

    private int dp(int v) { return Math.round(v * getResources().getDisplayMetrics().density); }

    @Override public void surfaceCreated(SurfaceHolder holder) {
        mp = new MediaPlayer();
        mp.setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MOVIE).build());
        try {
            mp.setDataSource(this, getIntent().getData());
            mp.setDisplay(holder);
            mp.setScreenOnWhilePlaying(true);
            mp.setOnPreparedListener(p -> {
                prepared = true;
                seek.setMax(p.getDuration());
                if (position > 0) p.seekTo(position, MediaPlayer.SEEK_CLOSEST);
                if (playing && inFront) p.start();
                tick();
                scheduleHide();
            });
            mp.setOnVideoSizeChangedListener((p, w, hh) -> { videoW = w; videoH = hh; fit(); });
            mp.setOnCompletionListener(p -> { show(true); tick(); });
            // after an error most calls throw, so treat it as not prepared
            mp.setOnErrorListener((p, what, extra) -> { prepared = false; time.setText("Can't play this video"); return true; });
            mp.prepareAsync();
        } catch (Exception e) {
            time.setText("Can't play this video");
        }
    }

    @Override public void surfaceChanged(SurfaceHolder holder, int f, int w, int hh) {}

    @Override public void surfaceDestroyed(SurfaceHolder holder) {
        if (mp != null) {
            if (prepared) {
                position = mp.getCurrentPosition();
                if (position >= mp.getDuration() - 200) position = 0; // was over: Play starts from the beginning
            }
            mp.release();
            mp = null;
            prepared = false;
        }
        h.removeCallbacksAndMessages(null);
    }

    @Override protected void onPause() {
        super.onPause();
        inFront = false;
        if (mp == null || !prepared) return;
        playing = mp.isPlaying();
        if (playing) mp.pause();
    }

    @Override protected void onResume() {
        super.onResume();
        inFront = true;
        if (mp != null && prepared && playing) { mp.start(); tick(); scheduleHide(); }
    }

    @Override protected void onSaveInstanceState(Bundle b) {
        super.onSaveInstanceState(b);
        b.putInt("pos", mp != null && prepared ? mp.getCurrentPosition() : position);
        b.putBoolean("playing", playing);
    }

    private void toggle() {
        if (mp == null || !prepared) return;
        if (mp.isPlaying()) mp.pause(); else mp.start();
        tick();
        scheduleHide();
    }

    /** Fit the video into the screen, keeping its aspect ratio. */
    private void fit() {
        if (videoW <= 0 || videoH <= 0 || root.getWidth() == 0) return;
        float k = Math.min((float) root.getWidth() / videoW, (float) root.getHeight() / videoH);
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(Math.round(videoW * k), Math.round(videoH * k), Gravity.CENTER);
        surface.setLayoutParams(lp);
    }

    /** Time + seek position; ticks twice a second only while playing and the controls show. */
    private final Runnable ticker = this::tick;

    private void tick() {
        h.removeCallbacks(ticker);
        if (mp == null || !prepared) return;
        int p = mp.getCurrentPosition(), d = mp.getDuration();
        seek.setProgress(p);
        time.setText(fmt(p) + " / " + fmt(d));
        playBtn.setText(mp.isPlaying() ? "❚❚" : "▶");
        if (mp.isPlaying() && controls) h.postDelayed(ticker, 500);
    }

    private static String fmt(int ms) {
        int s = ms / 1000;
        return s >= 3600 ? String.format("%d:%02d:%02d", s / 3600, s / 60 % 60, s % 60) : String.format("%d:%02d", s / 60, s % 60);
    }

    private final Runnable hide = () -> show(false);

    private void scheduleHide() {
        h.removeCallbacks(hide);
        if (mp != null && prepared && mp.isPlaying()) h.postDelayed(hide, 3000);
    }

    private void show(boolean on) {
        controls = on;
        top.animate().alpha(on ? 1f : 0f).setDuration(150).start();
        bottom.animate().alpha(on ? 1f : 0f).setDuration(150).start();
        top.setVisibility(View.VISIBLE);
        bottom.setVisibility(View.VISIBLE);
        playBtn.setEnabled(on);
        back.setEnabled(on);
        seek.setEnabled(on);
        if (on) { tick(); scheduleHide(); }
    }
}
