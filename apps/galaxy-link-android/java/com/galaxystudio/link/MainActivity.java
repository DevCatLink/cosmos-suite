package com.galaxystudio.link;

import android.Manifest;
import android.app.NativeActivity;
import android.content.ComponentName;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Bundle;
import android.os.PowerManager;
import android.os.Process;
import android.provider.Settings;
import android.util.Log;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;

import org.json.JSONObject;

/**
 * The UI: a NativeActivity running libgalaxylink (egui) in the separate ":ui" process, so the
 * always-on service never carries GPU/UI memory. Rust calls {@link #uiCall} for anything Android
 * (permissions, settings screens, picker, scanner, clipboard, insets).
 */
public class MainActivity extends NativeActivity {
    // NativeActivity dlopen()s the library itself, which JNI doesn't search for native methods:
    // load it through System.loadLibrary too, so nativeRefresh() resolves.
    static { System.loadLibrary("galaxylink"); }

    private volatile int insetTop, insetBottom, insetLeft, insetRight;

    /** Implemented in libgalaxylink: something changed outside egui (insets, permissions): redraw. */
    private static native void nativeRefresh();

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        // The UI talks to the core over a local socket; make sure the service (and core) runs.
        LinkService.start(this, null);
        View decor = getWindow().getDecorView();
        decor.setOnApplyWindowInsetsListener((v, ins) -> {
            Insets i = ins.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            insetTop = i.top; insetBottom = i.bottom; insetLeft = i.left; insetRight = i.right;
            refresh();
            return v.onApplyWindowInsets(ins);
        });
        WindowInsetsController wic = getWindow().getInsetsController();
        if (wic != null) wic.setSystemBarsAppearance(0, WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS);
    }

    @Override protected void onResume() { super.onResume(); refresh(); }

    @Override public void onRequestPermissionsResult(int req, String[] perms, int[] res) {
        super.onRequestPermissionsResult(req, perms, res);
        refresh();
    }

    @Override protected void onDestroy() {
        super.onDestroy();
        // winit allows one event loop per process: end the UI process with the activity.
        // (Only this ":ui" process; the link service lives on in the main process.)
        Process.killProcess(Process.myPid());
    }

    private void refresh() {
        try { nativeRefresh(); } catch (UnsatisfiedLinkError ignored) {}
    }

    private boolean has(String p) { return checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED; }

    /** Called from the Rust UI thread. Returns JSON or null; never throws into native code. */
    public String uiCall(String op, String json) {
        try {
            JSONObject a = new JSONObject(json);
            switch (op) {
                case "insets":
                    return new JSONObject().put("top", insetTop).put("bottom", insetBottom).put("left", insetLeft)
                            .put("right", insetRight).toString();
                case "perms": {
                    PowerManager pm = getSystemService(PowerManager.class);
                    return new JSONObject()
                            .put("notifications", has(Manifest.permission.POST_NOTIFICATIONS))
                            .put("nearby", has(Manifest.permission.NEARBY_WIFI_DEVICES))
                            .put("camera", has(Manifest.permission.CAMERA))
                            .put("calendar", has(Manifest.permission.READ_CALENDAR) && has(Manifest.permission.WRITE_CALENDAR))
                            .put("listener", NotifListener.permitted(this))
                            .put("doze_exempt", pm.isIgnoringBatteryOptimizations(getPackageName()))
                            .put("model", android.os.Build.MODEL).toString();
                }
                case "request": {
                    String which = a.optString("perm");
                    String[] p;
                    switch (which) {
                        case "notifications": p = new String[]{Manifest.permission.POST_NOTIFICATIONS}; break;
                        case "nearby": p = new String[]{Manifest.permission.NEARBY_WIFI_DEVICES}; break;
                        case "camera": p = new String[]{Manifest.permission.CAMERA}; break;
                        case "calendar": p = new String[]{Manifest.permission.READ_CALENDAR, Manifest.permission.WRITE_CALENDAR}; break;
                        default: return null;
                    }
                    runOnUiThread(() -> requestPermissions(p, 1));
                    return null;
                }
                case "listener_settings": {
                    Intent i = new Intent(Settings.ACTION_NOTIFICATION_LISTENER_DETAIL_SETTINGS)
                            .putExtra(Settings.EXTRA_NOTIFICATION_LISTENER_COMPONENT_NAME, new ComponentName(this, NotifListener.class).flattenToString());
                    start(i, new Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS));
                    return null;
                }
                case "app_settings":
                    start(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:" + getPackageName())), null);
                    return null;
                case "doze_request": // only when the user turns on "Keep connected in Doze"
                    start(new Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:" + getPackageName())), null);
                    return null;
                case "doze_settings":
                    start(new Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS), null);
                    return null;
                case "scan":
                    start(new Intent(this, ScanActivity.class), null);
                    return null;
                case "pick":
                    start(new Intent(this, ShareActivity.class).setAction(ShareActivity.ACTION_PICK), null);
                    return null;
                case "read_clip":
                    return new JSONObject().put("text", Clip.read(this)).toString();
                case "open": {
                    Intent v = new Intent(Intent.ACTION_VIEW).setDataAndType(Uri.parse(a.optString("uri")), a.optString("mime", "*/*"))
                            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                    start(Intent.createChooser(v, null), null);
                    return null;
                }
                case "share_text": {
                    Intent s = new Intent(Intent.ACTION_SEND).setType("text/plain")
                            .putExtra(Intent.EXTRA_SUBJECT, "Cosmos Link log").putExtra(Intent.EXTRA_TEXT, a.optString("text"));
                    start(Intent.createChooser(s, null), null);
                    return null;
                }
                case "finish": // Back on the home page
                    runOnUiThread(this::finish);
                    return null;
                case "downloads":
                    start(new Intent("android.intent.action.VIEW_DOWNLOADS"), null);
                    return null;
                default:
                    return null;
            }
        } catch (Throwable t) {
            Log.w(Bridge.TAG, "uiCall " + op, t);
            return null;
        }
    }

    private void start(Intent i, Intent fallback) {
        runOnUiThread(() -> {
            try { startActivity(i); } catch (Exception e) {
                if (fallback != null) try { startActivity(fallback); } catch (Exception ignored) {}
            }
        });
    }
}
