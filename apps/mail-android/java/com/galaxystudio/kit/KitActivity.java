package com.galaxystudio.kit;

import android.app.NativeActivity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Debug;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;
import android.os.SystemClock;
import android.provider.Settings;
import android.util.Log;
import android.view.HapticFeedbackConstants;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.widget.Toast;

import com.galaxystudio.update.GalaxyUpdate;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;

/**
 * Shared base of every Cosmos Suite phone app's UI: a NativeActivity running the app's egui library
 * in the separate ":ui" process. Rust calls {@link #uiCall} / {@link #uiBytes} for anything Android;
 * Java reports asynchronous things (text typed, picker results, media changes) with {@link #post}.
 *
 * Subclasses load their library in a static initializer ({@code System.loadLibrary}) so the JNI
 * methods below resolve (NativeActivity's own loader does not register the library with JNI).
 */
public abstract class KitActivity extends NativeActivity {
    public static final String TAG = "GalaxyKit";
    private static final long START = SystemClock.elapsedRealtime();

    private volatile int insetTop, insetBottom, insetLeft, insetRight, insetIme;
    protected final Handler main = new Handler(Looper.getMainLooper());
    private TextInput text;
    private static volatile boolean nativeReady;

    /** Implemented by the kit crate: something changed outside egui (insets, permissions): redraw. */
    private static native void nativeRefresh();
    /** Implemented by the kit crate: an event object for the Rust UI (`{"ev":...}`). */
    private static native void nativeEvent(String json);

    /** The app's name in the update manifest ("Gallery", "Mail", "Chat"). */
    protected abstract String updateApp();
    /** App-specific ops; return JSON or null. Runs on the Rust UI thread or a Rust worker thread. */
    protected abstract String appCall(String op, JSONObject a) throws Exception;
    /** App-specific binary ops (thumbnails, decoded images). */
    protected byte[] appBytes(String op, JSONObject a) throws Exception { return null; }

    /** Send an event to the Rust UI. Safe from any thread; dropped if the library isn't up. */
    public static void post(JSONObject o) {
        try { nativeEvent(o.toString()); nativeReady = true; } catch (UnsatisfiedLinkError e) { if (!nativeReady) Log.w(TAG, "event dropped: " + e); }
    }

    public static void post(String ev) {
        try { post(new JSONObject().put("ev", ev)); } catch (Exception ignored) {}
    }

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        text = new TextInput(this);
        View decor = getWindow().getDecorView();
        decor.setOnApplyWindowInsetsListener((v, ins) -> {
            Insets i = ins.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            Insets k = ins.getInsets(WindowInsets.Type.ime());
            insetTop = i.top; insetBottom = i.bottom; insetLeft = i.left; insetRight = i.right; insetIme = k.bottom;
            refresh();
            return v.onApplyWindowInsets(ins);
        });
        WindowInsetsController wic = getWindow().getInsetsController();
        if (wic != null) wic.setSystemBarsAppearance(0, WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS);
    }

    @Override protected void onResume() {
        super.onResume();
        refresh();
        GalaxyUpdate.autoCheck(this, updateApp());
    }

    @Override protected void onPause() {
        text.end();
        super.onPause();
    }

    @Override public void onRequestPermissionsResult(int req, String[] perms, int[] res) {
        super.onRequestPermissionsResult(req, perms, res);
        refresh();
        post("perms");
    }

    @Override protected void onDestroy() {
        text.end();
        super.onDestroy();
        // winit allows one event loop per process: end the UI process with the activity.
        Process.killProcess(Process.myPid());
    }

    protected void refresh() {
        try { nativeRefresh(); } catch (UnsatisfiedLinkError ignored) {}
    }

    protected boolean has(String p) { return checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED; }

    /** Called from Rust. Returns JSON or null; never throws into native code. */
    public String uiCall(String op, String json) {
        try {
            JSONObject a = new JSONObject(json);
            switch (op) {
                case "insets":
                    return new JSONObject().put("top", insetTop).put("bottom", insetBottom).put("left", insetLeft)
                            .put("right", insetRight).put("ime", insetIme).toString();
                case "finish": main.post(this::finish); return null;
                case "toast": {
                    String t = a.optString("text");
                    main.post(() -> Toast.makeText(this, t, Toast.LENGTH_SHORT).show());
                    return null;
                }
                case "haptic":
                    main.post(() -> getWindow().getDecorView().performHapticFeedback(HapticFeedbackConstants.LONG_PRESS));
                    return null;
                case "open_url": { // always the default browser (or the app that owns the link), never inside the app
                    Intent v = new Intent(Intent.ACTION_VIEW, Uri.parse(a.optString("href"))).addCategory(Intent.CATEGORY_BROWSABLE);
                    start(v);
                    return null;
                }
                case "share": share(a); return null;
                case "app_settings":
                    start(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:" + getPackageName())));
                    return null;
                case "perm_state": {
                    JSONArray p = a.optJSONArray("perms");
                    JSONObject o = new JSONObject();
                    for (int i = 0; p != null && i < p.length(); i++) o.put(p.getString(i), has(p.getString(i)));
                    return o.toString();
                }
                case "request": {
                    JSONArray p = a.optJSONArray("perms");
                    if (p == null) return null;
                    String[] arr = new String[p.length()];
                    for (int i = 0; i < arr.length; i++) arr[i] = p.getString(i);
                    main.post(() -> requestPermissions(arr, 1));
                    return null;
                }
                case "mem": return mem().toString();
                case "metered": {
                    android.net.ConnectivityManager cm = getSystemService(android.net.ConnectivityManager.class);
                    return new JSONObject().put("metered", cm == null || cm.isActiveNetworkMetered()).toString();
                }
                case "version": {
                    PackageInfo pi = getPackageManager().getPackageInfo(getPackageName(), 0);
                    return new JSONObject().put("name", pi.versionName).put("code", pi.getLongVersionCode())
                            .put("package", getPackageName()).put("model", Build.MODEL).put("sdk", Build.VERSION.SDK_INT).toString();
                }
                case "edit_begin": main.post(() -> text.begin(a)); return null;
                case "edit_select": main.post(() -> text.select(a)); return null;
                case "edit_key": main.post(() -> text.key(a)); return null;
                case "edit_end": main.post(text::end); return null;
                case "update_state": return GalaxyUpdate.state(this, updateApp()).toString();
                case "update_check": GalaxyUpdate.check(this, updateApp(), true); return null;
                case "update_install": main.post(() -> GalaxyUpdate.install(this, updateApp())); return null;
                case "update_set": GalaxyUpdate.set(this, a); return null;
                case "link_installed": return new JSONObject().put("ok", LinkClient.installed(this)).toString();
                case "link_send": main.post(() -> LinkClient.send(this, uris(a.optJSONArray("uris")), a.optBoolean("open"), a.optString("url_after", null))); return null;
                case "link_url": main.post(() -> LinkClient.url(this, a.optString("href"))); return null;
                default: return appCall(op, a);
            }
        } catch (Throwable t) {
            Log.w(TAG, "uiCall " + op, t);
            return null;
        }
    }

    public byte[] uiBytes(String op, String json) {
        try { return appBytes(op, new JSONObject(json)); } catch (Throwable t) { Log.w(TAG, "uiBytes " + op, t); return null; }
    }

    protected JSONObject mem() throws Exception {
        Debug.MemoryInfo mi = new Debug.MemoryInfo();
        Debug.getMemoryInfo(mi);
        Runtime rt = Runtime.getRuntime();
        return new JSONObject().put("pss_kb", mi.getTotalPss())
                .put("java_kb", (rt.totalMemory() - rt.freeMemory()) / 1024)
                .put("native_kb", Debug.getNativeHeapAllocatedSize() / 1024)
                .put("graphics_kb", parseKb(mi.getMemoryStat("summary.graphics")))
                .put("uptime_ms", SystemClock.elapsedRealtime() - START)
                .put("process", getApplicationInfo().processName + ":ui");
    }

    private static long parseKb(String s) { try { return Long.parseLong(s); } catch (Exception e) { return 0; } }

    protected static ArrayList<Uri> uris(JSONArray a) {
        ArrayList<Uri> out = new ArrayList<>();
        for (int i = 0; a != null && i < a.length(); i++) out.add(Uri.parse(a.optString(i)));
        return out;
    }

    /** The Android share sheet for content URIs (and/or text). */
    private void share(JSONObject a) {
        ArrayList<Uri> u = uris(a.optJSONArray("uris"));
        String mime = a.optString("mime", "*/*");
        Intent s;
        if (u.size() > 1) {
            s = new Intent(Intent.ACTION_SEND_MULTIPLE).setType(mime).putParcelableArrayListExtra(Intent.EXTRA_STREAM, u);
        } else {
            s = new Intent(Intent.ACTION_SEND).setType(u.isEmpty() ? "text/plain" : mime);
            if (!u.isEmpty()) s.putExtra(Intent.EXTRA_STREAM, u.get(0));
        }
        if (!u.isEmpty()) {
            ClipData cd = ClipData.newRawUri("", u.get(0));
            for (int i = 1; i < u.size(); i++) cd.addItem(new ClipData.Item(u.get(i)));
            s.setClipData(cd);
            s.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        }
        if (a.has("text")) s.putExtra(Intent.EXTRA_TEXT, a.optString("text"));
        start(Intent.createChooser(s, null));
    }

    protected void start(Intent i) {
        main.post(() -> {
            try { startActivity(i); } catch (ActivityNotFoundException e) {
                Toast.makeText(this, "No app can open this", Toast.LENGTH_SHORT).show();
            } catch (Exception e) { Log.w(TAG, "start", e); }
        });
    }
}
