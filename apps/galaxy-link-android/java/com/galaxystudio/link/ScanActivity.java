package com.galaxystudio.link;

import android.Manifest;
import android.app.Activity;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.ImageFormat;
import android.graphics.SurfaceTexture;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Log;
import android.util.Size;
import android.view.Gravity;
import android.view.Surface;
import android.view.TextureView;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONObject;

import java.nio.ByteBuffer;
import java.util.Arrays;

/**
 * QR scanner for pairing (Camera2 framework API; CameraX needs Maven). Frames are decoded by the
 * pure-Rust `rqrr` decoder in libgalaxylink (this activity runs in the ":ui" process). On a
 * galaxylink://pair URL the service starts pairing and we close.
 */
public class ScanActivity extends Activity implements TextureView.SurfaceTextureListener {
    static { System.loadLibrary("galaxylink"); }

    /** Decodes the luma plane; returns the QR text or null. */
    private static native String decode(ByteBuffer y, int width, int height, int rowStride);

    private TextureView view;
    private HandlerThread thread;
    private Handler bg;
    private CameraDevice camera;
    private CameraCaptureSession session;
    private ImageReader reader;
    private Size size = new Size(1280, 720);
    private volatile boolean done;

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);
        view = new TextureView(this);
        int w = getResources().getDisplayMetrics().widthPixels;
        root.addView(view, new FrameLayout.LayoutParams(w, w * 16 / 9, Gravity.CENTER));
        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.VERTICAL);
        bar.setGravity(Gravity.CENTER_HORIZONTAL);
        bar.setPadding(48, 48, 48, 160);
        TextView hint = new TextView(this);
        hint.setText(R.string.scan_hint);
        hint.setTextColor(Color.WHITE);
        hint.setTextSize(17);
        hint.setGravity(Gravity.CENTER);
        bar.addView(hint);
        Button type = new Button(this);
        type.setText(R.string.type_code);
        type.setTextColor(0xFFA9CCFF);
        type.setBackgroundColor(0xFF0F2747);
        type.setAllCaps(false);
        type.setOnClickListener(v -> finish());
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, 144);
        lp.topMargin = 32;
        bar.addView(type, lp);
        root.addView(bar, new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM));
        setContentView(root);
        if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{Manifest.permission.CAMERA}, 1);
        }
    }

    @Override public void onRequestPermissionsResult(int req, String[] p, int[] res) {
        if (res.length > 0 && res[0] == PackageManager.PERMISSION_GRANTED) { if (view.isAvailable()) open(); }
        else { Toast.makeText(this, R.string.camera_denied, Toast.LENGTH_LONG).show(); finish(); }
    }

    @Override protected void onResume() {
        super.onResume();
        thread = new HandlerThread("qr");
        thread.start();
        bg = new Handler(thread.getLooper());
        if (view.isAvailable()) open(); else view.setSurfaceTextureListener(this);
    }

    @Override protected void onPause() {
        close();
        thread.quitSafely();
        super.onPause();
    }

    @Override public void onSurfaceTextureAvailable(SurfaceTexture st, int w, int h) { open(); }
    @Override public void onSurfaceTextureSizeChanged(SurfaceTexture st, int w, int h) {}
    @Override public boolean onSurfaceTextureDestroyed(SurfaceTexture st) { return true; }
    @Override public void onSurfaceTextureUpdated(SurfaceTexture st) {}

    private void open() {
        if (camera != null || checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) return;
        CameraManager cm = getSystemService(CameraManager.class);
        try {
            String id = null;
            for (String c : cm.getCameraIdList()) {
                CameraCharacteristics ch = cm.getCameraCharacteristics(c);
                Integer facing = ch.get(CameraCharacteristics.LENS_FACING);
                if (facing != null && facing == CameraCharacteristics.LENS_FACING_BACK) {
                    id = c;
                    StreamConfigurationMap map = ch.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
                    if (map != null) size = closest(map.getOutputSizes(ImageFormat.YUV_420_888));
                    break;
                }
            }
            if (id == null) { finish(); return; }
            reader = ImageReader.newInstance(size.getWidth(), size.getHeight(), ImageFormat.YUV_420_888, 2);
            reader.setOnImageAvailableListener(this::onImage, bg);
            cm.openCamera(id, new CameraDevice.StateCallback() {
                @Override public void onOpened(CameraDevice d) { camera = d; startPreview(); }
                @Override public void onDisconnected(CameraDevice d) { d.close(); camera = null; }
                @Override public void onError(CameraDevice d, int e) { d.close(); camera = null; }
            }, bg);
        } catch (CameraAccessException | SecurityException e) {
            Log.w(Bridge.TAG, "camera: " + e);
            finish();
        }
    }

    /** Around 1280x720: enough pixels for a QR code on a laptop screen, cheap to decode. */
    private static Size closest(Size[] sizes) {
        Size best = sizes[0];
        for (Size s : sizes) {
            if (Math.abs(s.getWidth() * s.getHeight() - 1280 * 720) < Math.abs(best.getWidth() * best.getHeight() - 1280 * 720)) best = s;
        }
        return best;
    }

    @SuppressWarnings("deprecation")
    private void startPreview() {
        try {
            SurfaceTexture st = view.getSurfaceTexture();
            if (st == null || camera == null) return;
            st.setDefaultBufferSize(size.getWidth(), size.getHeight());
            Surface preview = new Surface(st);
            CaptureRequest.Builder rb = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
            rb.addTarget(preview);
            rb.addTarget(reader.getSurface());
            rb.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
            camera.createCaptureSession(Arrays.asList(preview, reader.getSurface()), new CameraCaptureSession.StateCallback() {
                @Override public void onConfigured(CameraCaptureSession s) {
                    session = s;
                    try { s.setRepeatingRequest(rb.build(), null, bg); } catch (CameraAccessException | IllegalStateException e) { Log.w(Bridge.TAG, "preview: " + e); }
                }
                @Override public void onConfigureFailed(CameraCaptureSession s) { finish(); }
            }, bg);
        } catch (CameraAccessException | IllegalStateException e) {
            Log.w(Bridge.TAG, "preview: " + e);
        }
    }

    private void onImage(ImageReader r) {
        Image img = r.acquireLatestImage();
        if (img == null) return;
        try {
            if (done) return;
            Image.Plane y = img.getPlanes()[0];
            String text = decode(y.getBuffer(), img.getWidth(), img.getHeight(), y.getRowStride());
            if (text != null && text.startsWith("galaxylink://pair")) {
                done = true;
                LinkService.start(this, new JSONObject().put("c", "pair_qr").put("url", text).toString());
                runOnUiThread(() -> { Toast.makeText(this, R.string.pairing, Toast.LENGTH_SHORT).show(); finish(); });
            }
        } catch (Exception e) {
            Log.w(Bridge.TAG, "decode: " + e);
        } finally {
            img.close();
        }
    }

    private void close() {
        if (session != null) { session.close(); session = null; }
        if (camera != null) { camera.close(); camera = null; }
        if (reader != null) { reader.close(); reader = null; }
    }
}
