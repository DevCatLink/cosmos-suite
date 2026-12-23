package com.galaxystudio.chat;

/** Account slot 0: its own process (":a0") and WebView data directory ("a0"). */
public class Acct0 extends AccountActivity {
    @Override protected int slot() { return 0; }
}
