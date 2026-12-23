package com.galaxystudio.chat;

import android.content.Context;

import org.json.JSONObject;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

/** Settings written by the Rust launcher (files/chat.json), read by the account processes. */
final class ChatPrefs {
    private ChatPrefs() {}

    static JSONObject read(Context c) {
        try { return new JSONObject(new String(Files.readAllBytes(new File(c.getFilesDir(), "chat.json").toPath()), StandardCharsets.UTF_8)); }
        catch (Exception e) { return new JSONObject(); }
    }

    static boolean rememberTabs(Context c) { return read(c).optBoolean("remember_tabs", true); }
}
