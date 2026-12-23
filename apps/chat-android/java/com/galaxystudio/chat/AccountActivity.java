package com.galaxystudio.chat;

import android.Manifest;
import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Insets;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Message;
import android.os.Process;
import android.os.SystemClock;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.webkit.CookieManager;
import android.webkit.PermissionRequest;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.PopupMenu;
import android.widget.TextView;
import android.widget.Toast;

import com.galaxystudio.kit.LinkClient;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * One claude.ai account = one process (":a0" … ":a4", subclasses Acct0 … Acct4). Each process calls
 * WebView.setDataDirectorySuffix() before its first WebView, so cookies, storage and sign-in are
 * fully separate per account (the platform android.webkit has no Profile API; androidx.webkit isn't
 * available without Maven). Several claude.ai tabs per account share that account's cookies.
 *
 * We never read, store or inject anything into claude.ai pages: no JavaScript interfaces, no
 * evaluateJavascript, no request interception. Links to other sites open in the default browser.
 * A hidden account process ends itself after 10 minutes (the launcher also ends stale ones, in case
 * Android froze this process before the timer ran).
 */
public abstract class AccountActivity extends Activity {
    static final long HIDDEN_LIMIT_MS = 10 * 60 * 1000;
    static final int ACCENT = 0xFF3E91FF, CARD = 0xFF17171A, INNER = 0xFF242428, TEXT = 0xFFF2F2F5, MUTED = 0xFF9A9BA3;
    private static final int REQ_FILE = 21, REQ_MIC = 22;
    private static final String HOME = "https://claude.ai/new";

    private final Handler h = new Handler(Looper.getMainLooper());
    /** The open tabs. Each one's tag is its last claude.ai address (a String), which is what gets saved. */
    private final List<WebView> tabs = new ArrayList<>();
    /** Tabs whose page was lost (Android ended its renderer); they load again when shown. */
    private final Set<WebView> unloaded = new HashSet<>();
    /** Pop-up tab → the tab that opened it. */
    private final Map<WebView, WebView> openers = new HashMap<>();
    /** A new window whose address isn't known yet. It becomes a tab or goes to the browser. */
    private WebView popup;
    private int active;
    private boolean visible;
    private long lastGone;
    private FrameLayout content;
    private LinearLayout strip;
    private TextView acctChip;
    private ValueCallback<Uri[]> fileCb;
    private PermissionRequest pendingMic;
    private static boolean dataDirSet;

    protected abstract int slot();

    static File hiddenFile(Context c, int slot) { return new File(c.getFilesDir(), "hidden_a" + slot); }

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        if (!dataDirSet) {
            // must happen before any WebView in this process: separate cookies/storage per account
            WebView.setDataDirectorySuffix("a" + slot());
            dataDirSet = true;
        }
        hiddenFile(this, slot()).delete();
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.BLACK);

        LinearLayout bar = new LinearLayout(this);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(dp(6), dp(4), dp(6), dp(4));
        acctChip = pill(getIntent().getStringExtra("name"), getIntent().getIntExtra("color", ACCENT));
        acctChip.setOnClickListener(v -> startActivity(new Intent(this, ChatActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)));
        bar.addView(acctChip);
        HorizontalScrollView hs = new HorizontalScrollView(this);
        hs.setHorizontalScrollBarEnabled(false);
        strip = new LinearLayout(this);
        strip.setGravity(Gravity.CENTER_VERTICAL);
        hs.addView(strip);
        bar.addView(hs, new LinearLayout.LayoutParams(0, -2, 1));
        TextView plus = icon("+");
        plus.setOnClickListener(v -> { addTab(HOME); select(tabs.size() - 1); });
        bar.addView(plus, new LinearLayout.LayoutParams(dp(44), dp(44)));
        TextView more = icon("⋮");
        more.setOnClickListener(this::menu);
        bar.addView(more, new LinearLayout.LayoutParams(dp(40), dp(44)));
        root.addView(bar, new LinearLayout.LayoutParams(-1, -2));

        content = new FrameLayout(this);
        root.addView(content, new LinearLayout.LayoutParams(-1, 0, 1));
        root.setOnApplyWindowInsetsListener((v, ins) -> {
            Insets i = ins.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
            v.setPadding(i.left, i.top, i.right, i.bottom);
            return WindowInsets.CONSUMED;
        });
        setContentView(root);

        CookieManager.getInstance().setAcceptCookie(true);
        restoreTabs();
        if (b == null) handle(getIntent()); // not again when Android rebuilds the window (e.g. new font size)
    }

    @Override protected void onNewIntent(Intent i) { super.onNewIntent(i); setIntent(i); handle(i); }

    private void handle(Intent i) {
        String url = i.getStringExtra("url");
        if (i.getBooleanExtra("new_tab", false) || url != null) {
            addTab(url != null && isClaude(Uri.parse(url)) ? url : HOME);
            select(tabs.size() - 1);
        }
        if (i.getStringExtra("name") != null) acctChip.setText(i.getStringExtra("name"));
    }

    // ---------------------------------------------------------------- tabs

    private void addTab(String url) {
        WebView w = newWebView();
        w.setTag(url);
        w.loadUrl(url);
        tabs.add(w);
        renderStrip();
    }

    private WebView newWebView() {
        WebView w = new WebView(this);
        w.setBackgroundColor(Color.BLACK);
        WebSettings s = w.getSettings();
        s.setJavaScriptEnabled(true);          // claude.ai is a web app
        s.setDomStorageEnabled(true);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(false);
        s.setGeolocationEnabled(false);
        s.setSupportMultipleWindows(true);     // target=_blank → onCreateWindow
        s.setSafeBrowsingEnabled(true);
        s.setMediaPlaybackRequiresUserGesture(true);
        w.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) {
                if (v == popup) return !adopt(r.getUrl());
                if (isClaude(r.getUrl()) || isSignIn(r.getUrl())) return false;
                external(r.getUrl());
                return true;
            }
            @Override public void onPageStarted(WebView v, String u, Bitmap icon) {
                // a new window that starts with a form post never asks shouldOverrideUrlLoading
                if (v == popup && !u.startsWith("about:") && !adopt(Uri.parse(u))) v.stopLoading();
            }
            @Override public void doUpdateVisitedHistory(WebView v, String u, boolean reload) {
                if (isClaude(Uri.parse(u))) v.setTag(u);
            }
            @Override public void onPageFinished(WebView v, String u) { renderStrip(); saveTabs(); }
            @Override public boolean onRenderProcessGone(WebView v, RenderProcessGoneDetail d) { replaceLost(v); return true; }
        });
        w.setWebChromeClient(new WebChromeClient() {
            @Override public void onReceivedTitle(WebView v, String t) { renderStrip(); }
            @Override public boolean onCreateWindow(WebView v, boolean dialog, boolean gesture, Message msg) {
                // its address comes later (adopt): sign-in and claude.ai become a tab, the rest opens outside
                if (popup != null) popup.destroy();
                popup = newWebView();
                openers.put(popup, v);
                ((WebView.WebViewTransport) msg.obj).setWebView(popup);
                msg.sendToTarget();
                return true;
            }
            @Override public void onCloseWindow(WebView v) {
                // a sign-in window closes itself when it is done: back to the tab that opened it
                h.post(() -> {
                    int i = tabs.indexOf(v);
                    if (i < 0) return;
                    WebView opener = openers.get(v);
                    close(i);
                    if (tabs.contains(opener)) select(tabs.indexOf(opener));
                });
            }
            @Override public boolean onShowFileChooser(WebView v, ValueCallback<Uri[]> cb, FileChooserParams p) {
                if (fileCb != null) fileCb.onReceiveValue(null);
                fileCb = cb;
                try { startActivityForResult(p.createIntent().putExtra(Intent.EXTRA_ALLOW_MULTIPLE, p.getMode() == FileChooserParams.MODE_OPEN_MULTIPLE), REQ_FILE); }
                catch (Exception e) { fileCb = null; return false; }
                return true;
            }
            @Override public void onPermissionRequest(PermissionRequest r) {
                // voice input: microphone only, only for claude.ai, only with the Android permission
                boolean audioOnly = r.getResources().length == 1 && PermissionRequest.RESOURCE_AUDIO_CAPTURE.equals(r.getResources()[0]);
                if (!audioOnly || !isClaude(r.getOrigin())) { r.deny(); return; }
                if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) r.grant(r.getResources());
                else { pendingMic = r; requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, REQ_MIC); }
            }
        });
        w.setDownloadListener((u, ua, cd, mime, len) -> {
            if (u.startsWith("http")) external(Uri.parse(u));
            else Toast.makeText(this, "This download can't be saved here yet. Open the chat on your laptop or in the browser.", Toast.LENGTH_LONG).show();
        });
        CookieManager.getInstance().setAcceptThirdPartyCookies(w, false);
        return w;
    }

    /** Decides about the new window once its address is known. True: it is a tab now and may load. */
    private boolean adopt(Uri u) {
        WebView w = popup;
        popup = null;
        if (isClaude(u) || (u != null && "https".equals(u.getScheme()) && Links.provider(u.getHost()))) {
            if (isClaude(u)) w.setTag(u.toString());
            tabs.add(w);
            select(tabs.size() - 1);
            return true;
        }
        external(u);
        openers.remove(w);
        h.post(w::destroy); // not inside its own callback
        return false;
    }

    /** Android ended this tab's renderer (low memory or a crash). The WebView can't be used again; without
     *  this the whole account would close. */
    private void replaceLost(WebView old) {
        openers.remove(old);
        int i = tabs.indexOf(old);
        if (i >= 0) {
            WebView w = newWebView();
            w.setTag(old.getTag() == null ? HOME : old.getTag());
            tabs.set(i, w);
            unloaded.remove(old);
            unloaded.add(w);
            if (i == active) {
                content.removeAllViews();
                content.addView(w, new FrameLayout.LayoutParams(-1, -1));
                long now = SystemClock.elapsedRealtime();
                boolean again = lastGone != 0 && now - lastGone < 15000;
                lastGone = now;
                if (again) Toast.makeText(this, "The page keeps crashing. Reload in the ⋮ menu tries again.", Toast.LENGTH_LONG).show();
                else if (visible) loadLost(w); // otherwise when the app is opened again
            }
            renderStrip();
        }
        if (old == popup) popup = null;
        old.destroy();
    }

    private void loadLost(WebView w) { if (unloaded.remove(w)) w.loadUrl((String) w.getTag()); }

    private void select(int i) {
        if (tabs.isEmpty()) return;
        active = Math.max(0, Math.min(i, tabs.size() - 1));
        content.removeAllViews();
        for (int k = 0; k < tabs.size(); k++) { if (k == active) tabs.get(k).onResume(); else tabs.get(k).onPause(); }
        content.addView(tabs.get(active), new FrameLayout.LayoutParams(-1, -1));
        loadLost(tabs.get(active));
        renderStrip();
        saveTabs();
    }

    private void close(int i) {
        WebView w = tabs.remove(i);
        content.removeView(w);
        unloaded.remove(w);
        openers.remove(w);
        w.destroy();
        if (tabs.isEmpty()) addTab(HOME);
        select(Math.min(active >= i ? active - 1 : active, tabs.size() - 1));
    }

    private void renderStrip() {
        strip.removeAllViews();
        for (int k = 0; k < tabs.size(); k++) {
            final int idx = k;
            String t = tabs.get(k).getTitle();
            if (t == null || t.isEmpty() || t.startsWith("http")) t = "Claude";
            t = t.replace(" - Claude", "").replace(" | Claude", "");
            LinearLayout tab = new LinearLayout(this);
            tab.setGravity(Gravity.CENTER_VERTICAL);
            tab.setPadding(dp(12), 0, dp(4), 0);
            GradientDrawable bg = new GradientDrawable();
            bg.setCornerRadius(dp(18));
            bg.setColor(k == active ? 0xFF0F2747 : CARD);
            tab.setBackground(bg);
            TextView tv = text(t, 14, k == active ? 0xFFA9CCFF : TEXT);
            tv.setSingleLine(true);
            tv.setMaxWidth(dp(150));
            tv.setEllipsize(android.text.TextUtils.TruncateAt.END);
            tab.addView(tv);
            TextView x = text("×", 18, MUTED);
            x.setGravity(Gravity.CENTER);
            x.setOnClickListener(v -> close(idx));
            tab.addView(x, new LinearLayout.LayoutParams(dp(32), dp(36)));
            tab.setOnClickListener(v -> select(idx));
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-2, dp(36));
            lp.setMargins(dp(3), 0, dp(3), 0);
            strip.addView(tab, lp);
        }
    }

    private void menu(View anchor) {
        PopupMenu m = new PopupMenu(this, anchor);
        m.getMenu().add(0, 1, 0, "Reload");
        m.getMenu().add(0, 2, 0, "Open sign-in link from clipboard");
        if (LinkClient.installed(this)) m.getMenu().add(0, 3, 0, "Open this chat on laptop");
        m.getMenu().add(0, 4, 0, "Open in browser");
        m.getMenu().add(0, 5, 0, "All accounts");
        m.setOnMenuItemClickListener(it -> {
            WebView w = tabs.isEmpty() ? null : tabs.get(active);
            switch (it.getItemId()) {
                case 1: if (w != null) { if (unloaded.contains(w)) loadLost(w); else w.reload(); } return true;
                case 2: pasteLink(); return true;
                case 3: if (w != null && w.getUrl() != null) LinkClient.url(this, w.getUrl()); return true;
                case 4: if (w != null && w.getUrl() != null) external(Uri.parse(w.getUrl())); return true;
                case 5: startActivity(new Intent(this, ChatActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)); return true;
                default: return false;
            }
        });
        m.show();
    }

    /** E-mail sign-in links open in the browser by default: paste one to sign in this account. */
    private void pasteLink() {
        ClipboardManager cm = getSystemService(ClipboardManager.class);
        ClipData cd = cm.getPrimaryClip();
        String s = cd != null && cd.getItemCount() > 0 && cd.getItemAt(0).getText() != null ? cd.getItemAt(0).getText().toString().trim() : "";
        Uri u = Uri.parse(s);
        if (isClaude(u)) { addTab(s); select(tabs.size() - 1); }
        else Toast.makeText(this, "Copy the claude.ai sign-in link from the e-mail first", Toast.LENGTH_LONG).show();
    }

    // ---------------------------------------------------------------- lifecycle

    @Override protected void onStart() {
        super.onStart();
        h.removeCallbacks(endHidden);
        hiddenFile(this, slot()).delete();
        visible = true;
        if (!tabs.isEmpty()) { tabs.get(active).onResume(); tabs.get(active).resumeTimers(); loadLost(tabs.get(active)); }
    }

    @Override protected void onStop() {
        super.onStop();
        visible = false;
        saveTabs();
        for (WebView w : tabs) w.onPause();
        if (!tabs.isEmpty()) tabs.get(0).pauseTimers(); // JS timers stop while hidden (process-wide)
        try { Files.write(hiddenFile(this, slot()).toPath(), Long.toString(System.currentTimeMillis()).getBytes(StandardCharsets.UTF_8)); } catch (Exception ignored) {}
        h.postDelayed(endHidden, HIDDEN_LIMIT_MS);
    }

    @Override protected void onDestroy() {
        super.onDestroy();
        // a new window of this account may already run in this process: the old timer must not end it
        h.removeCallbacksAndMessages(null);
        content.removeAllViews();
        for (WebView w : tabs) w.destroy();
        tabs.clear();
        if (popup != null) { popup.destroy(); popup = null; }
    }

    private final Runnable endHidden = () -> {
        CookieManager.getInstance().flush();
        finishAndRemoveTask();
        Process.killProcess(Process.myPid());
    };

    @Override public void onBackPressed() {
        WebView w = tabs.isEmpty() ? null : tabs.get(active);
        if (w != null && w.canGoBack()) w.goBack(); else moveTaskToBack(true);
    }

    @Override protected void onActivityResult(int req, int res, Intent data) {
        super.onActivityResult(req, res, data);
        if (req == REQ_FILE && fileCb != null) { fileCb.onReceiveValue(pickedFiles(res, data)); fileCb = null; }
    }

    /** Several picked files come as ClipData, which parseResult ignores. */
    private static Uri[] pickedFiles(int res, Intent data) {
        ClipData c = res == RESULT_OK && data != null ? data.getClipData() : null;
        if (c == null || c.getItemCount() == 0) return WebChromeClient.FileChooserParams.parseResult(res, data);
        List<Uri> l = new ArrayList<>();
        for (int i = 0; i < c.getItemCount(); i++) if (c.getItemAt(i).getUri() != null) l.add(c.getItemAt(i).getUri());
        return l.toArray(new Uri[0]);
    }

    @Override public void onRequestPermissionsResult(int req, String[] p, int[] r) {
        super.onRequestPermissionsResult(req, p, r);
        if (req == REQ_MIC && pendingMic != null) {
            if (r.length > 0 && r[0] == PackageManager.PERMISSION_GRANTED) pendingMic.grant(pendingMic.getResources()); else pendingMic.deny();
            pendingMic = null;
        }
    }

    // ---------------------------------------------------------------- tabs that survive

    private File tabsFile() { return new File(getFilesDir(), "tabs_a" + slot() + ".json"); }

    private void saveTabs() {
        if (!ChatPrefs.rememberTabs(this)) { tabsFile().delete(); return; }
        try {
            JSONArray a = new JSONArray();
            int act = 0;
            for (int i = 0; i < tabs.size(); i++) {
                Object u = tabs.get(i).getTag(); // getUrl() is still null while a page loads or is offline
                if (u == null) continue;
                if (i <= active) act = a.length();
                a.put(u);
            }
            // whole file or nothing: Android may end this process at any moment
            File tmp = new File(tabsFile().getPath() + ".tmp");
            Files.write(tmp.toPath(), new JSONObject().put("tabs", a).put("active", act).toString().getBytes(StandardCharsets.UTF_8));
            Files.move(tmp.toPath(), tabsFile().toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
        } catch (Exception ignored) {}
    }

    private void restoreTabs() {
        int act = 0;
        try {
            if (ChatPrefs.rememberTabs(this) && tabsFile().isFile()) {
                JSONObject o = new JSONObject(new String(Files.readAllBytes(tabsFile().toPath()), StandardCharsets.UTF_8));
                JSONArray a = o.getJSONArray("tabs");
                for (int i = 0; i < a.length() && i < 12; i++) addTab(a.getString(i));
                act = o.optInt("active");
            }
        } catch (Exception ignored) {}
        if (tabs.isEmpty()) addTab(HOME);
        select(act);
    }

    // ---------------------------------------------------------------- helpers

    static boolean isClaude(Uri u) {
        return u != null && "https".equals(u.getScheme()) && Links.claude(u.getHost());
    }

    /** Single sign-on pages claude.ai sends you to (kept inside so the cookie lands in this account). */
    static boolean isSignIn(Uri u) {
        return u != null && "https".equals(u.getScheme()) && Links.signIn(u.getHost());
    }

    private void external(Uri u) {
        try { startActivity(new Intent(Intent.ACTION_VIEW, u).addCategory(Intent.CATEGORY_BROWSABLE).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)); }
        catch (Exception e) { Toast.makeText(this, "No app can open this link", Toast.LENGTH_SHORT).show(); }
    }

    private int dp(int v) { return Math.round(v * getResources().getDisplayMetrics().density); }

    private TextView text(String s, int sp, int color) {
        TextView t = new TextView(this);
        t.setText(s);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        t.setTextColor(color);
        return t;
    }

    private TextView icon(String s) {
        TextView t = text(s, 22, TEXT);
        t.setGravity(Gravity.CENTER);
        return t;
    }

    private TextView pill(String name, int color) {
        TextView t = text(name == null ? "Account" : name, 14, TEXT);
        t.setSingleLine(true);
        t.setMaxWidth(dp(120));
        t.setEllipsize(android.text.TextUtils.TruncateAt.END);
        t.setGravity(Gravity.CENTER_VERTICAL);
        t.setPadding(dp(12), 0, dp(12), 0);
        t.setMinHeight(dp(36));
        GradientDrawable bg = new GradientDrawable();
        bg.setCornerRadius(dp(18));
        bg.setColor(INNER);
        bg.setStroke(dp(2), color);
        t.setBackground(bg);
        return t;
    }
}
