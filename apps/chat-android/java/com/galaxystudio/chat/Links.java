package com.galaxystudio.chat;

import java.util.Locale;

/** Which hosts may load inside a tab. Same rules as the Windows app (policy.rs). No Android classes, so a plain JVM can test it. */
final class Links {
    private Links() {}

    static boolean claude(String host) {
        if (host == null) return false;
        host = host.toLowerCase(Locale.ROOT);
        return host.equals("claude.ai") || host.endsWith(".claude.ai");
    }

    /** Exact sign-in hosts of the identity providers Claude offers: Google, Apple, Microsoft. */
    static boolean provider(String host) {
        if (host == null) return false;
        host = host.toLowerCase(Locale.ROOT);
        switch (host) {
            case "accounts.youtube.com": case "gds.google.com": case "myaccount.google.com":
            case "appleid.apple.com": case "idmsa.apple.com": case "account.apple.com":
            case "login.microsoftonline.com": case "login.live.com": case "login.microsoft.com":
            case "account.live.com": case "account.microsoft.com": case "login.windows.net":
                return true;
            default:
                // accounts.google.com, .de, .co.uk, .com.br; not accounts.google.evil.com
                return host.matches("accounts\\.google\\.(com|[a-z]{2}|(co|com)\\.[a-z]{2})");
        }
    }

    /** Pages claude.ai sends you to while signing in (kept inside so the cookie lands in this account). */
    static boolean signIn(String host) {
        return provider(host) || (host != null && host.toLowerCase(Locale.ROOT).endsWith(".anthropic.com"));
    }
}
