package com.galaxystudio.chat;

import android.app.ActivityManager;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.os.Bundle;
import android.os.Debug;
import android.os.Process;

import com.galaxystudio.kit.KitActivity;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

/**
 * Cosmos AI's home (libgalaxychat, egui, ":ui" process): the list of claude.ai accounts. Each
 * account opens in its own process (Acct0 … Acct4). Also the share-sheet entry ("Ask Claude": the
 * text is put on the clipboard and a new tab opens; nothing is typed into the page for you) and
 * claude.ai links (e.g. the sign-in link from the e-mail), after asking which account.
 */
public class ChatActivity extends KitActivity {
    static { System.loadLibrary("galaxychat"); }
    static final Class<?>[] SLOTS = { Acct0.class, Acct1.class, Acct2.class, Acct3.class, Acct4.class };
    private JSONObject pending;

    @Override protected String updateApp() { return "Chat"; }

    @Override protected void onCreate(Bundle b) {
        pending = incoming(getIntent());
        super.onCreate(b);
    }

    @Override protected void onNewIntent(Intent i) {
        super.onNewIntent(i);
        JSONObject o = incoming(i);
        if (o != null) try { post(o.put("ev", "incoming")); } catch (Exception ignored) {}
    }

    @Override protected void onResume() {
        super.onResume();
        endStale();
    }

    /** {text} from the share sheet or {url} for a claude.ai link. */
    private static JSONObject incoming(Intent i) {
        try {
            if (Intent.ACTION_SEND.equals(i.getAction()) && i.getCharSequenceExtra(Intent.EXTRA_TEXT) != null)
                return new JSONObject().put("text", i.getCharSequenceExtra(Intent.EXTRA_TEXT).toString());
            if (Intent.ACTION_VIEW.equals(i.getAction()) && i.getData() != null && AccountActivity.isClaude(i.getData()))
                return new JSONObject().put("url", i.getDataString());
        } catch (Exception ignored) {}
        return null;
    }

    @Override protected String appCall(String op, JSONObject a) throws Exception {
        switch (op) {
            case "launch": {
                JSONObject o = pending == null ? new JSONObject() : pending;
                pending = null;
                return o.toString();
            }
            case "open_account": {
                int slot = a.optInt("slot");
                if (slot < 0 || slot >= SLOTS.length) return null;
                if (a.has("clip")) {
                    ClipboardManager cm = getSystemService(ClipboardManager.class);
                    cm.setPrimaryClip(ClipData.newPlainText("Cosmos AI", a.optString("clip")));
                }
                Intent i = new Intent(this, SLOTS[slot]).putExtra("name", a.optString("name")).putExtra("color", (int) a.optLong("color", 0xFF3E91FFL))
                        .putExtra("new_tab", a.optBoolean("new_tab")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                if (a.has("url")) i.putExtra("url", a.optString("url"));
                start(i);
                return null;
            }
            case "clear_account": clear(a.optInt("slot")); return null;
            case "running": return running().toString();
            default: return null;
        }
    }

    private ActivityManager.RunningAppProcessInfo proc(int slot) {
        ActivityManager am = getSystemService(ActivityManager.class);
        if (am.getRunningAppProcesses() == null) return null;
        for (ActivityManager.RunningAppProcessInfo p : am.getRunningAppProcesses()) if (p.processName.endsWith(":a" + slot)) return p;
        return null;
    }

    /** Account processes hidden for more than 10 minutes end (if Android froze them before their own timer ran). */
    private void endStale() {
        for (int s = 0; s < SLOTS.length; s++) {
            File f = AccountActivity.hiddenFile(this, s);
            if (!f.isFile()) continue;
            try {
                long since = Long.parseLong(new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8).trim());
                if (System.currentTimeMillis() - since < AccountActivity.HIDDEN_LIMIT_MS) continue;
                ActivityManager.RunningAppProcessInfo p = proc(s);
                if (p != null) Process.killProcess(p.pid);
                f.delete();
            } catch (Exception ignored) {}
        }
    }

    /** Remove an account from this phone: end its process, delete its WebView data (cookies = sign-in). */
    private void clear(int slot) {
        ActivityManager.RunningAppProcessInfo p = proc(slot);
        if (p != null) Process.killProcess(p.pid);
        String suffix = "_a" + slot;
        for (File dir : new File[]{ getDataDir(), getCacheDir() }) {
            File[] fs = dir.listFiles();
            if (fs != null) for (File f : fs) {
                String n = f.getName().toLowerCase();
                if (n.contains("webview") && n.endsWith(suffix)) delete(f);
            }
        }
        new File(getFilesDir(), "tabs_a" + slot + ".json").delete();
        AccountActivity.hiddenFile(this, slot).delete();
    }

    private static void delete(File f) {
        File[] kids = f.listFiles();
        if (kids != null) for (File k : kids) delete(k);
        f.delete();
    }

    /** For "Battery & memory": which account processes run, their memory, hidden since. */
    private JSONArray running() throws Exception {
        JSONArray out = new JSONArray();
        ActivityManager am = getSystemService(ActivityManager.class);
        for (int s = 0; s < SLOTS.length; s++) {
            ActivityManager.RunningAppProcessInfo p = proc(s);
            if (p == null) continue;
            Debug.MemoryInfo[] mi = am.getProcessMemoryInfo(new int[]{ p.pid });
            File hf = AccountActivity.hiddenFile(this, s);
            long hidden = 0;
            if (hf.isFile()) try { hidden = System.currentTimeMillis() - Long.parseLong(new String(Files.readAllBytes(hf.toPath()), StandardCharsets.UTF_8).trim()); } catch (Exception ignored) {}
            out.put(new JSONObject().put("slot", s).put("pss_kb", mi.length > 0 ? mi[0].getTotalPss() : 0).put("hidden_ms", hidden));
        }
        return out;
    }
}
