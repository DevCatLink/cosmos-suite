package com.galaxystudio.mail;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Bundle;
import android.view.WindowInsets;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;

import java.io.ByteArrayInputStream;

/**
 * "Show original formatting": the mail's HTML in a sandboxed WebView. JavaScript off, no file or
 * content access, and every network request is refused unless the user tapped "Load images" (then
 * only http(s) images load, still no scripts). Links open in the default browser, never here.
 * Runs in its own ":html" process so a WebView never shares memory with the mail UI.
 */
public class HtmlActivity extends Activity {
    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        // The UI writes the HTML to a private cache file (intents can't carry large mails).
        String html = "";
        try { html = new String(java.nio.file.Files.readAllBytes(new java.io.File(getIntent().getStringExtra("path")).toPath()), "UTF-8"); } catch (Exception ignored) {}
        boolean images = getIntent().getBooleanExtra("images", false);
        WebView w = new WebView(this);
        w.setBackgroundColor(Color.WHITE); // mail HTML is designed for white
        WebSettings s = w.getSettings();
        s.setJavaScriptEnabled(false);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(false);
        s.setBlockNetworkLoads(!images);
        s.setBlockNetworkImage(!images);
        s.setLoadsImagesAutomatically(images);
        s.setGeolocationEnabled(false);
        s.setSaveFormData(false);
        s.setLoadWithOverviewMode(true);
        s.setUseWideViewPort(true);
        s.setBuiltInZoomControls(true);
        s.setDisplayZoomControls(false);
        w.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) {
                Uri u = r.getUrl();
                String sc = u.getScheme() == null ? "" : u.getScheme();
                if (sc.equals("http") || sc.equals("https") || sc.equals("mailto")) {
                    try { startActivity(new Intent(Intent.ACTION_VIEW, u).addCategory(Intent.CATEGORY_BROWSABLE)); } catch (Exception ignored) {}
                }
                return true;
            }
            @Override public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) {
                String sc = r.getUrl().getScheme();
                boolean ok = images && ("https".equals(sc) || "http".equals(sc)) && !r.isForMainFrame();
                return ok ? null : new WebResourceResponse("text/plain", "utf-8", new ByteArrayInputStream(new byte[0]));
            }
        });
        // a WebView ignores its own padding: the frame around it keeps clear of the system bars
        FrameLayout frame = new FrameLayout(this);
        frame.addView(w);
        frame.setOnApplyWindowInsetsListener((v, ins) -> {
            Insets i = ins.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            v.setPadding(i.left, i.top, i.right, i.bottom);
            return ins;
        });
        setContentView(frame);
        w.loadDataWithBaseURL("about:blank", html, "text/html", "utf-8", null);
    }
}
