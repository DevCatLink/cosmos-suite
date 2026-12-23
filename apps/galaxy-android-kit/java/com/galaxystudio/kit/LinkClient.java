package com.galaxystudio.kit;

import android.app.Activity;
import android.content.ClipData;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.util.Log;
import android.widget.Toast;

import java.util.List;

/**
 * Client of the Cosmos Link app's API (see galaxy-link-android/API.md): explicit intents to its
 * ApiActivity, guarded by the signature permission com.galaxystudio.permission.LINK_API that only
 * apps signed with the Cosmos Suite key hold. Cosmos Link owns the laptop connection; we never
 * talk to the laptop ourselves.
 */
public final class LinkClient {
    public static final String PKG = "com.galaxystudio.link";
    static final ComponentName API = new ComponentName(PKG, PKG + ".ApiActivity");
    public static final String ACTION_SEND = PKG + ".api.SEND";
    public static final String ACTION_URL = PKG + ".api.URL";

    private LinkClient() {}

    public static boolean installed(Context c) {
        try { c.getPackageManager().getPackageInfo(PKG, 0); return true; } catch (PackageManager.NameNotFoundException e) { return false; }
    }

    /** Files to the laptop (Downloads\Galaxy Share). open: the laptop opens them when they arrive. */
    public static void send(Activity a, List<Uri> uris, boolean open, String urlAfter) {
        if (uris.isEmpty() || !check(a)) return;
        Intent i = new Intent(ACTION_SEND).setComponent(API).putExtra("open", open)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        if (urlAfter != null && !urlAfter.isEmpty()) i.putExtra("url_after", urlAfter);
        ClipData cd = ClipData.newRawUri("", uris.get(0));
        for (int k = 1; k < uris.size(); k++) cd.addItem(new ClipData.Item(uris.get(k)));
        i.setClipData(cd);
        start(a, i);
    }

    /** A link for the laptop (http(s), mailto: or galaxystudio:). */
    public static void url(Activity a, String href) {
        if (!check(a)) return;
        start(a, new Intent(ACTION_URL).setComponent(API).putExtra("href", href));
    }

    private static boolean check(Activity a) {
        if (installed(a)) return true;
        Toast.makeText(a, "Install Cosmos Link and pair your laptop first", Toast.LENGTH_LONG).show();
        return false;
    }

    private static void start(Activity a, Intent i) {
        try { a.startActivity(i); } catch (Exception e) {
            Log.w(KitActivity.TAG, "Cosmos Link API", e);
            Toast.makeText(a, "Update Cosmos Link to send to your laptop", Toast.LENGTH_LONG).show();
        }
    }
}
