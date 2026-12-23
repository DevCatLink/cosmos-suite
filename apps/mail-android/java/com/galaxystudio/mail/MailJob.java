package com.galaxystudio.mail;

/** JNI of libmailjob.so (engine only: IMAP + JSON cache, no UI). Loaded in the main process only. */
final class MailJob {
    static { System.loadLibrary("mailjob"); }
    private MailJob() {}

    /** New unread inbox mail since the last check: JSON [{acct,email,folder,uid,from,subject,date}]. */
    static native String nativeCheck(String filesDir, String secretsJson);
}
