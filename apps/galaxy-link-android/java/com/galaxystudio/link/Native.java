package com.galaxystudio.link;

/** JNI entry points of liblinkcore.so (the service core). Only the main process loads it. */
final class Native {
    static { System.loadLibrary("linkcore"); }
    private Native() {}

    /** Starts the core thread once; later calls are no-ops while it runs. */
    static native boolean init(String filesDir, String deviceName, String model, String appVersion);
    /** A linkshared::Cmd as JSON. */
    static native void cmd(String json);
    /** A posted notification (JSON) plus the app icon as PNG (or null). */
    static native void notif(String json, byte[] iconPng);
    static native boolean running();
}
