package com.galaxystudio.display;

import android.app.NativeActivity;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;
import android.os.Bundle;
import android.view.KeyEvent;
import android.view.View;

/**
 * Thin glue around NativeActivity (all logic is Rust, libgalaxydisplay.so):
 * immersive full screen, orientation requests, the pairing deep link from the camera's QR
 * scanner, text the soft keyboard delivers without a key code, PSS for the debug screen, and
 * exiting the process when the activity goes away (one GL/egui instance per process).
 */
public class DisplayActivity extends NativeActivity {
    static { System.loadLibrary("galaxydisplay"); }

    private static DisplayActivity sInstance;
    private static volatile String sPendingUri;

    /** Text without a key code (umlauts, emoji, IME commits) -> Rust. */
    private static native void nativeText(String text);

    @Override protected void onCreate(Bundle saved) {
        sInstance = this;
        takeUri(getIntent());
        super.onCreate(saved);
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        takeUri(intent); // Rust reads it on the following Resume
    }

    private static void takeUri(Intent i) {
        if (i != null && i.getData() != null) sPendingUri = i.getDataString();
    }

    @Override public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) immersive();
    }

    @SuppressWarnings("deprecation")
    private void immersive() {
        getWindow().getDecorView().setSystemUiVisibility(
            View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
            | View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
    }

    @SuppressWarnings("deprecation")
    @Override public boolean dispatchKeyEvent(KeyEvent e) {
        if (e.getAction() == KeyEvent.ACTION_MULTIPLE && e.getCharacters() != null) {
            nativeText(e.getCharacters());
            return true;
        }
        return super.dispatchKeyEvent(e);
    }

    @Override protected void onDestroy() {
        super.onDestroy();
        sInstance = null;
        android.os.Process.killProcess(android.os.Process.myPid());
    }

    // ---- called from Rust (any thread)

    /** 0 = follow the sensor, 1 = landscape, 2 = portrait. */
    public static void setOrientation(final int mode) {
        final DisplayActivity a = sInstance;
        if (a == null) return;
        a.runOnUiThread(() -> a.setRequestedOrientation(
            mode == 1 ? ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
            : mode == 2 ? ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
            : ActivityInfo.SCREEN_ORIENTATION_FULL_USER));
    }

    /** The pairing link the activity was opened with (once), or null. */
    public static String takeIntentUri() {
        String u = sPendingUri;
        sPendingUri = null;
        return u;
    }

    private static NsdManager.RegistrationListener sAnnounced;

    /** Announce this tablet to Windows as a wireless display: "name|port|guid", or "" to stop. */
    public static synchronized void announce(String what) {
        final DisplayActivity a = sInstance;
        if (a == null) return;
        NsdManager nsd = a.getSystemService(NsdManager.class);
        if (nsd == null) return;
        if (sAnnounced != null) {
            try { nsd.unregisterService(sAnnounced); } catch (IllegalArgumentException e) { /* never got registered */ }
            sAnnounced = null;
        }
        String[] p = what.split("\\|");
        if (p.length != 3) return;
        NsdServiceInfo i = new NsdServiceInfo();
        i.setServiceName(p[0]);
        i.setServiceType("_display._tcp");
        i.setPort(Integer.parseInt(p[1]));
        i.setAttribute("container_id", "{" + p[2] + "}");
        NsdManager.RegistrationListener l = new NsdManager.RegistrationListener() {
            @Override public void onServiceRegistered(NsdServiceInfo s) { android.util.Log.i("GalaxyDisplay", "announced as " + s.getServiceName()); }
            @Override public void onRegistrationFailed(NsdServiceInfo s, int e) { android.util.Log.w("GalaxyDisplay", "announcing failed: " + e); }
            @Override public void onServiceUnregistered(NsdServiceInfo s) { }
            @Override public void onUnregistrationFailed(NsdServiceInfo s, int e) { }
        };
        try { nsd.registerService(i, NsdManager.PROTOCOL_DNS_SD, l); sAnnounced = l; }
        catch (RuntimeException e) { android.util.Log.w("GalaxyDisplay", "announcing failed", e); }
    }

    /** Proportional set size of this process in KB (debug "Battery & memory" screen). */
    public static int pssKb() { return (int) android.os.Debug.getPss(); }

    public static String model() { return android.os.Build.MODEL; }
}
