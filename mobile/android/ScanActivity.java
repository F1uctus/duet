package dev.f1uctus.duet;

import android.app.Activity;
import android.content.Intent;
import android.hardware.Camera;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.widget.Toast;
import com.google.zxing.BinaryBitmap;
import com.google.zxing.PlanarYUVLuminanceSource;
import com.google.zxing.common.HybridBinarizer;
import com.google.zxing.qrcode.QRCodeReader;

@SuppressWarnings("deprecation")
public final class ScanActivity extends Activity implements SurfaceHolder.Callback {
    private Camera camera;
    private long lastFrame;
    private boolean delivered;
    private final QRCodeReader reader = new QRCodeReader();

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        SurfaceView preview = new SurfaceView(this);
        preview.getHolder().addCallback(this);
        setContentView(preview);
    }

    @Override public void surfaceCreated(SurfaceHolder surface) {
        try {
            camera = Camera.open();
            camera.setDisplayOrientation(90);
            Camera.Parameters parameters = camera.getParameters();
            if (parameters.getSupportedFocusModes().contains(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE)) {
                parameters.setFocusMode(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE);
                camera.setParameters(parameters);
            }
            int width = parameters.getPreviewSize().width;
            int height = parameters.getPreviewSize().height;
            camera.setPreviewDisplay(surface);
            camera.setPreviewCallback((frame, ignored) -> inspect(frame, width, height));
            camera.startPreview();
        } catch (Exception unavailable) {
            Toast.makeText(this, "Камера недоступна. Введите ссылку вручную.", Toast.LENGTH_LONG).show();
            finish();
        }
    }

    private void inspect(byte[] frame, int width, int height) {
        long now = SystemClock.elapsedRealtime();
        if (delivered || now - lastFrame < 160) return;
        lastFrame = now;
        try {
            PlanarYUVLuminanceSource source = new PlanarYUVLuminanceSource(frame, width, height, 0, 0, width, height, false);
            String value = reader.decode(new BinaryBitmap(new HybridBinarizer(source))).getText();
            if ((value.startsWith("http://") || value.startsWith("https://")) && value.contains("#room=")) {
                delivered = true;
                setResult(RESULT_OK, new Intent().putExtra("invite", value));
                finish();
            }
        } catch (com.google.zxing.ReaderException ignored) {
            reader.reset();
        }
    }

    @Override public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {}

    @Override public void surfaceDestroyed(SurfaceHolder surface) {
        if (camera != null) {
            camera.setPreviewCallback(null);
            camera.release();
            camera = null;
        }
    }
}
