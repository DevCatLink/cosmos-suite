package com.galaxystudio.link;

import android.content.Context;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;
import android.net.wifi.WifiManager;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;

import org.json.JSONObject;

import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.Map;

/** mDNS discovery of `_galaxylink._tcp` for at most a few seconds; MulticastLock only meanwhile. */
final class Disco {
    private Disco() {}
    private static NsdManager nsd;
    private static NsdManager.DiscoveryListener listener;
    private static WifiManager.MulticastLock lock;
    private static final Handler H = new Handler(Looper.getMainLooper());
    private static final ArrayDeque<NsdServiceInfo> toResolve = new ArrayDeque<>();
    private static boolean resolving;
    private static final Runnable STOP = Disco::stop;

    static void start(Context c, long ms) {
        H.post(() -> {
            if (listener != null) return;
            nsd = c.getSystemService(NsdManager.class);
            WifiManager wm = c.getSystemService(WifiManager.class);
            lock = wm.createMulticastLock("GalaxyLink:discovery");
            lock.setReferenceCounted(false);
            lock.acquire();
            listener = new NsdManager.DiscoveryListener() {
                @Override public void onDiscoveryStarted(String t) {}
                @Override public void onDiscoveryStopped(String t) {}
                @Override public void onStartDiscoveryFailed(String t, int e) { Log.w(Bridge.TAG, "nsd start failed " + e); H.post(STOP); }
                @Override public void onStopDiscoveryFailed(String t, int e) {}
                @Override public void onServiceFound(NsdServiceInfo s) { H.post(() -> { toResolve.add(s); resolveNext(); }); }
                @Override public void onServiceLost(NsdServiceInfo s) {}
            };
            nsd.discoverServices("_galaxylink._tcp", NsdManager.PROTOCOL_DNS_SD, listener);
            H.postDelayed(STOP, ms);
        });
    }

    @SuppressWarnings("deprecation") // resolveService still works on 14+; one resolve at a time
    private static void resolveNext() {
        if (resolving || toResolve.isEmpty() || nsd == null) return;
        resolving = true;
        nsd.resolveService(toResolve.poll(), new NsdManager.ResolveListener() {
            @Override public void onResolveFailed(NsdServiceInfo s, int e) { H.post(() -> { resolving = false; resolveNext(); }); }
            @Override public void onServiceResolved(NsdServiceInfo s) {
                H.post(() -> { resolving = false; resolveNext(); });
                try {
                    Map<String, byte[]> txt = s.getAttributes();
                    String id = txt.containsKey("id") ? new String(txt.get("id"), StandardCharsets.UTF_8) : s.getServiceName();
                    String name = txt.containsKey("name") ? new String(txt.get("name"), StandardCharsets.UTF_8) : s.getServiceName();
                    if (s.getHost() == null) return;
                    Bridge.cmd(new JSONObject().put("c", "found").put("host", s.getHost().getHostAddress())
                            .put("port", s.getPort()).put("id", id).put("name", name));
                } catch (Exception e) {
                    Log.w(Bridge.TAG, "resolved: " + e);
                }
            }
        });
    }

    static void stop() {
        H.removeCallbacks(STOP);
        if (listener != null) {
            try { nsd.stopServiceDiscovery(listener); } catch (Exception ignored) {}
            listener = null;
            toResolve.clear();
            resolving = false;
            if (lock != null && lock.isHeld()) lock.release();
            Native.cmd("{\"c\":\"discovery_done\"}");
        }
    }
}
