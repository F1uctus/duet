package dev.f1uctus.duet;

import android.Manifest;
import android.app.AlertDialog;
import android.app.NativeActivity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.view.WindowManager;
import android.widget.EditText;

public final class MainActivity extends NativeActivity {
    static { System.loadLibrary("duet_game"); }

    private static final int CAMERA = 101, MICROPHONE = 102, LAN = 103, SCAN = 104;
    private static final String LOCAL_NETWORK = "android.permission.ACCESS_LOCAL_NETWORK";

    private native void nativePath(String path);
    private native void nativeText(String text);
    private native void nativeMic(boolean allowed);
    private native void nativeNetwork(boolean allowed);

    @Override public void onCreate(Bundle state) {
        nativePath(getFilesDir().getAbsolutePath());
        super.onCreate(state);
    }

    public void showInput(String title, String value) {
        runOnUiThread(() -> {
            EditText editor = new EditText(this);
            editor.setSingleLine(true);
            editor.setText(value);
            editor.setSelection(value.length());
            AlertDialog dialog = new AlertDialog.Builder(this)
                .setTitle(title).setView(editor)
                .setPositiveButton("Сохранить", (d, which) -> nativeText(editor.getText().toString()))
                .setNegativeButton("Отмена", (d, which) -> nativeText(null))
                .setOnCancelListener(d -> nativeText(null)).create();
            if (dialog.getWindow() != null) {
                dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
            }
            editor.requestFocus();
            dialog.show();
        });
    }

    public void copyInvite(String value) {
        runOnUiThread(() -> {
            ClipboardManager clipboard = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
            clipboard.setPrimaryClip(ClipData.newPlainText("Комната", value));
        });
    }

    public void scanInvite() {
        runOnUiThread(() -> {
            if (allowed(Manifest.permission.CAMERA)) launchScanner();
            else requestPermissions(new String[] { Manifest.permission.CAMERA }, CAMERA);
        });
    }

    private void launchScanner() { startActivityForResult(new Intent(this, ScanActivity.class), SCAN); }

    public void askMicrophone() {
        runOnUiThread(() -> {
            if (allowed(Manifest.permission.RECORD_AUDIO)) nativeMic(true);
            else requestPermissions(new String[] { Manifest.permission.RECORD_AUDIO }, MICROPHONE);
        });
    }

    public void askNetwork() {
        runOnUiThread(() -> {
            if (getApplicationInfo().targetSdkVersion < 37 || android.os.Build.VERSION.SDK_INT < 37
                || allowed(LOCAL_NETWORK)) nativeNetwork(true);
            else requestPermissions(new String[] { LOCAL_NETWORK }, LAN);
        });
    }

    private boolean allowed(String permission) {
        return checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED;
    }

    @Override public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        boolean granted = results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED;
        if (request == CAMERA) {
            if (granted) launchScanner();
            else nativeText(null);
        }
        if (request == MICROPHONE) nativeMic(granted);
        if (request == LAN) nativeNetwork(granted);
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == SCAN) nativeText(result == RESULT_OK && data != null ? data.getStringExtra("invite") : null);
    }
}
