package com.galaxystudio.mail;

import android.content.Context;
import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;

import java.nio.charset.StandardCharsets;
import java.security.KeyStore;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * App passwords, encrypted with an AES-256-GCM key that lives in the Android Keystore (hardware-
 * backed on Galaxy phones, never leaves it). Only the ciphertext is stored, in private preferences.
 * Never in plain files, never in logs.
 */
final class Secrets {
    private static final String KEY = "galaxymail_secrets";
    private Secrets() {}

    private static SecretKey key() throws Exception {
        KeyStore ks = KeyStore.getInstance("AndroidKeyStore");
        ks.load(null);
        if (ks.containsAlias(KEY)) return ((KeyStore.SecretKeyEntry) ks.getEntry(KEY, null)).getSecretKey();
        KeyGenerator g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        g.init(new KeyGenParameterSpec.Builder(KEY, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256).build());
        return g.generateKey();
    }

    // Both processes (UI and background job) use this; device-protected storage isn't needed
    // because mail never syncs before the first unlock.
    // MODE_MULTI_PROCESS: read the file again if the other process changed it (a new account must
    // reach a background process that is already running).
    @SuppressWarnings("deprecation")
    private static SharedPreferences prefs(Context c) { return c.getSharedPreferences("secrets", Context.MODE_MULTI_PROCESS); }

    static synchronized void put(Context c, String id, String value) throws Exception {
        Cipher ci = Cipher.getInstance("AES/GCM/NoPadding");
        ci.init(Cipher.ENCRYPT_MODE, key());
        byte[] iv = ci.getIV(), ct = ci.doFinal(value.getBytes(StandardCharsets.UTF_8));
        byte[] all = new byte[iv.length + ct.length];
        System.arraycopy(iv, 0, all, 0, iv.length);
        System.arraycopy(ct, 0, all, iv.length, ct.length);
        prefs(c).edit().putString(id, Base64.encodeToString(all, Base64.NO_WRAP)).commit();
    }

    static synchronized String get(Context c, String id) {
        String s = prefs(c).getString(id, null);
        if (s == null) return null;
        try {
            byte[] all = Base64.decode(s, Base64.NO_WRAP);
            Cipher ci = Cipher.getInstance("AES/GCM/NoPadding");
            ci.init(Cipher.DECRYPT_MODE, key(), new GCMParameterSpec(128, all, 0, 12));
            return new String(ci.doFinal(all, 12, all.length - 12), StandardCharsets.UTF_8);
        } catch (Exception e) {
            return null; // key invalidated (e.g. device reset): the user signs in again
        }
    }

    static synchronized void remove(Context c, String id) { prefs(c).edit().remove(id).commit(); }
}
