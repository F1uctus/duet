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
import android.view.ContextThemeWrapper;
import android.view.View;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.widget.EditText;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;

public final class MainActivity extends NativeActivity {
    static { System.loadLibrary("duet_game"); }

    private static final int CAMERA = 101, MICROPHONE = 102, LAN = 103, SCAN = 104, WORDS = 105;
    private static final String LOCAL_NETWORK = "android.permission.ACCESS_LOCAL_NETWORK";

    private native void nativePath(String path);
    private native void nativeText(String text);
    private native void nativeMic(boolean allowed);
    private native void nativeNetwork(boolean allowed);
    private native void nativeWordFile(byte[] data, int error);
    private int wordFileLimit;
    private boolean darkTheme;

    @Override public void onCreate(Bundle state) {
        nativePath(getFilesDir().getAbsolutePath());
        super.onCreate(state);
    }

    public void showInput(String title, String value) {
        runOnUiThread(() -> {
            int theme = darkTheme ? android.R.style.Theme_Material_Dialog_Alert
                : android.R.style.Theme_Material_Light_Dialog_Alert;
            Context dialogContext = new ContextThemeWrapper(this, theme);
            EditText editor = new EditText(dialogContext);
            editor.setSingleLine(true);
            editor.setText(value);
            editor.setSelection(value.length());
            AlertDialog dialog = new AlertDialog.Builder(dialogContext)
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

    public void setDarkTheme(String theme) {
        runOnUiThread(() -> {
            darkTheme = theme.equals("dark");
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                WindowInsetsController controller = getWindow().getInsetsController();
                int lightBars = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                    | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
                if (controller != null) controller.setSystemBarsAppearance(darkTheme ? 0 : lightBars, lightBars);
            } else {
                View decor = getWindow().getDecorView();
                int flags = decor.getSystemUiVisibility();
                int lightBars = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
                decor.setSystemUiVisibility(darkTheme ? flags & ~lightBars : flags | lightBars);
            }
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

    public void pickWords(String limit) {
        runOnUiThread(() -> {
            wordFileLimit = Integer.parseInt(limit);
            Intent picker = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            picker.addCategory(Intent.CATEGORY_OPENABLE);
            picker.setType("text/plain");
            try { startActivityForResult(picker, WORDS); }
            catch (android.content.ActivityNotFoundException error) { nativeWordFile(null, 2); }
        });
    }

    private void readWords(android.net.Uri uri, int limit) {
        try (InputStream input = getContentResolver().openInputStream(uri)) {
            if (input == null) throw new IOException("No input stream");
            ByteArrayOutputStream data = new ByteArrayOutputStream();
            byte[] buffer = new byte[8192];
            for (int read; (read = input.read(buffer)) != -1;) {
                if (data.size() + read > limit) {
                    nativeWordFile(null, 1);
                    return;
                }
                data.write(buffer, 0, read);
            }
            nativeWordFile(data.toByteArray(), 0);
        } catch (IOException | SecurityException error) {
            nativeWordFile(null, 2);
        }
    }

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
        if (request == WORDS && result == RESULT_OK && data != null && data.getData() != null) {
            android.net.Uri uri = data.getData();
            int limit = wordFileLimit;
            new Thread(() -> readWords(uri, limit), "duet-word-import").start();
        }
    }
}
