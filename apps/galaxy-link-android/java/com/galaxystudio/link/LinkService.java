package com.galaxystudio.link;

import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ServiceInfo;
import android.database.ContentObserver;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.net.wifi.WifiManager;
import android.os.BatteryManager;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.provider.CalendarContract;
import android.util.Log;

import org.json.JSONObject;

import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.util.Collections;
import java.util.HashSet;
import java.util.Set;

/**
 * The always-on part: a connectedDevice foreground service hosting liblinkcore. Everything here is
 * event-driven (network callback, a few broadcasts, one ContentObserver); there are no timers.
 * When the core decides there is nothing to connect to, the service stops itself and
 * {@link NetReceiver} waits for the next Wi-Fi network without any running service.
 */
public class LinkService extends Service {
    static volatile LinkService inst;
    static final String ACTION_CMD = "com.galaxystudio.link.CMD";

    final Handler main = new Handler(Looper.getMainLooper());
    private ConnectivityManager cm;
    private final Set<Network> wifiNets = Collections.synchronizedSet(new HashSet<>());
    private ConnectivityManager.NetworkCallback wifiCb;
    private boolean apOn;
    private int lastPct = -1;
    private boolean lastCharging;
    private ContentObserver calObserver;
    private boolean receiversOn;

    private static PowerManager.WakeLock wakeLock;
    private static WifiManager.WifiLock wifiLock;

    /** Start (or poke) the service from a foreground context (activity, tile, notification). */
    static void start(Context c, String cmdJson) {
        Intent i = new Intent(c, LinkService.class);
        if (cmdJson != null) i.setAction(ACTION_CMD).putExtra("json", cmdJson);
        try {
            c.startForegroundService(i);
        } catch (RuntimeException e) { // ForegroundServiceStartNotAllowedException from the background
            Log.w(Bridge.TAG, "service start refused: " + e);
            if (cmdJson != null && Bridge.app != null && Native.running()) Native.cmd(cmdJson); // core process only
        }
    }

    @Override public IBinder onBind(Intent intent) { return null; }

    @Override public void onCreate() {
        super.onCreate();
        inst = this;
        Notes.channels(this);
        startForeground(Notes.ID_STATUS, Notes.statusNotification(this, getString(R.string.status_starting), false),
                ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE);
        NetReceiver.disarm(this); // we are running: the no-service watcher is not needed
        Bridge.ensureCore(this);
        cm = getSystemService(ConnectivityManager.class);
        wifiCb = new ConnectivityManager.NetworkCallback() {
            @Override public void onAvailable(Network n) { wifiNets.add(n); Bridge.javaEvents.incrementAndGet(); main.post(LinkService.this::pushNet); }
            @Override public void onLost(Network n) { wifiNets.remove(n); Bridge.javaEvents.incrementAndGet(); main.post(LinkService.this::pushNet); }
        };
        // Wi-Fi with or without internet: a home network without internet still reaches the laptop.
        cm.registerNetworkCallback(new NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .build(), wifiCb);
        IntentFilter f = new IntentFilter();
        f.addAction("android.net.wifi.WIFI_AP_STATE_CHANGED"); // hotspot on/off (hidden constant, public broadcast)
        f.addAction(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED);
        registerReceiver(events, f, Context.RECEIVER_EXPORTED);
        receiversOn = true;
        applySettings();
        pushPowerSave();
        pushNet();
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && ACTION_CMD.equals(intent.getAction())) {
            String json = intent.getStringExtra("json");
            if (json != null) Native.cmd(json);
        }
        return START_STICKY;
    }

    @Override public void onDestroy() {
        inst = null;
        try { Native.cmd("{\"c\":\"shutdown\"}"); } catch (Throwable ignored) {}
        if (wifiCb != null) try { cm.unregisterNetworkCallback(wifiCb); } catch (Exception ignored) {}
        if (receiversOn) { unregisterReceiver(events); receiversOn = false; }
        setBatteryReceiver(false);
        setCalObserver(false);
        Media.stop(this);
        Disco.stop();
        Ringer.stop(this);
        transferLocks(this, false);
        super.onDestroy();
    }

    // ------------------------------------------------------------------ settings -> receivers

    /** Only listen for what an enabled feature needs. */
    void applySettings() {
        setBatteryReceiver(Bridge.battery && Bridge.paired);
        setCalObserver(Bridge.calSync && Bridge.paired && Cal.permitted(this));
        if (Bridge.media && Bridge.paired) Media.start(this); else Media.stop(this);
        NotifListener.applySettings(this);
    }

    private BroadcastReceiver batteryRx;

    private void setBatteryReceiver(boolean on) {
        if (on && batteryRx == null) {
            batteryRx = new BroadcastReceiver() {
                @Override public void onReceive(Context c, Intent i) {
                    Bridge.javaEvents.incrementAndGet();
                    // ACTION_BATTERY_CHANGED fires for temperature/voltage too: forward only real changes.
                    int pct = pct(i);
                    boolean ch = i.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) != 0;
                    if (pct == lastPct && ch == lastCharging) return;
                    lastPct = pct; lastCharging = ch;
                    try { Bridge.cmd(new JSONObject().put("c", "battery").put("percent", pct).put("charging", ch)); } catch (Exception ignored) {}
                }
            };
            registerReceiver(batteryRx, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        } else if (!on && batteryRx != null) {
            unregisterReceiver(batteryRx);
            batteryRx = null;
        }
    }

    private void setCalObserver(boolean on) {
        if (on && calObserver == null) {
            calObserver = new ContentObserver(main) {
                @Override public void onChange(boolean self) {
                    Bridge.javaEvents.incrementAndGet();
                    Native.cmd("{\"c\":\"cal_dirty\"}"); // the core debounces (5 s)
                }
            };
            getContentResolver().registerContentObserver(CalendarContract.Events.CONTENT_URI, true, calObserver);
        } else if (!on && calObserver != null) {
            getContentResolver().unregisterContentObserver(calObserver);
            calObserver = null;
        }
    }

    // ------------------------------------------------------------------ network + hotspot

    private final BroadcastReceiver events = new BroadcastReceiver() {
        @Override public void onReceive(Context c, Intent i) {
            Bridge.javaEvents.incrementAndGet();
            String a = i.getAction();
            if ("android.net.wifi.WIFI_AP_STATE_CHANGED".equals(a)) {
                int st = i.getIntExtra("wifi_state", 0);
                apOn = st == 13; // WIFI_AP_STATE_ENABLED
                // The softAP interface gets its address a moment after the broadcast.
                main.postDelayed(LinkService.this::pushNet, apOn ? 1500 : 0);
            } else if (PowerManager.ACTION_POWER_SAVE_MODE_CHANGED.equals(a)) {
                pushPowerSave();
            }
        }
    };

    private void pushPowerSave() {
        PowerManager pm = getSystemService(PowerManager.class);
        try { Bridge.cmd(new JSONObject().put("c", "power_save").put("on", pm != null && pm.isPowerSaveMode())); } catch (Exception ignored) {}
    }

    private void pushNet() {
        boolean wifi = !wifiNets.isEmpty();
        String hotspot = hotspotAddress();
        try {
            JSONObject o = new JSONObject().put("c", "net").put("wifi", wifi);
            o.put("hotspot_ip", hotspot == null ? JSONObject.NULL : hotspot);
            Bridge.cmd(o);
        } catch (Exception ignored) {}
    }

    /** IPv4 of the phone's own hotspot interface (Samsung: swlan0), or null. */
    private String hotspotAddress() {
        Set<String> clientIfaces = new HashSet<>();
        synchronized (wifiNets) {
            for (Network n : wifiNets) {
                LinkProperties lp = cm.getLinkProperties(n);
                if (lp != null && lp.getInterfaceName() != null) clientIfaces.add(lp.getInterfaceName());
            }
        }
        try {
            for (NetworkInterface ni : Collections.list(NetworkInterface.getNetworkInterfaces())) {
                String name = ni.getName();
                if (!ni.isUp() || ni.isLoopback() || clientIfaces.contains(name)) continue;
                boolean apName = name.startsWith("swlan") || name.startsWith("ap") || name.startsWith("softap")
                        || (apOn && name.startsWith("wlan"));
                if (!apName) continue;
                for (InetAddress addr : Collections.list(ni.getInetAddresses())) {
                    if (addr instanceof Inet4Address && addr.isSiteLocalAddress()) return addr.getHostAddress();
                }
            }
        } catch (Exception e) {
            Log.w(Bridge.TAG, "interfaces: " + e);
        }
        return null;
    }

    // ------------------------------------------------------------------ helpers used by Bridge

    static int pct(Intent i) {
        int level = i.getIntExtra(BatteryManager.EXTRA_LEVEL, -1), scale = i.getIntExtra(BatteryManager.EXTRA_SCALE, 100);
        return level < 0 ? 0 : Math.round(level * 100f / Math.max(scale, 1));
    }

    static String batteryJson(Context c) throws Exception {
        Intent i = c.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        if (i == null) return null;
        return new JSONObject().put("percent", pct(i)).put("charging", i.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) != 0).toString();
    }

    /** Wakelock + WifiLock only while a transfer runs (the core turns them on and off). */
    static synchronized void transferLocks(Context c, boolean on) {
        if (on) {
            if (wakeLock == null) {
                PowerManager pm = c.getSystemService(PowerManager.class);
                wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "GalaxyLink:transfer");
                wakeLock.setReferenceCounted(false);
                WifiManager wm = c.getSystemService(WifiManager.class);
                wifiLock = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "GalaxyLink:transfer");
                wifiLock.setReferenceCounted(false);
            }
            wakeLock.acquire(60 * 60 * 1000L); // safety cap: 1 h
            wifiLock.acquire();
        } else if (wakeLock != null) {
            if (wakeLock.isHeld()) wakeLock.release();
            if (wifiLock.isHeld()) wifiLock.release();
        }
    }

    /** The laptop is gone: stop the service; NetReceiver wakes us on the next Wi-Fi network. */
    static void stopSelfAndWait(Context c, boolean paired) {
        LinkService s = inst;
        if (paired) NetReceiver.arm(c);
        if (s != null) s.main.post(() -> { s.stopForeground(STOP_FOREGROUND_REMOVE); s.stopSelf(); });
        else Native.cmd("{\"c\":\"shutdown\"}"); // core started by the share sheet without the service
    }
}
