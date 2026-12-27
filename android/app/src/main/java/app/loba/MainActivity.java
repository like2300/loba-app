package app.loba;

import android.Manifest;
import android.app.AlertDialog;
import android.app.NativeActivity;
import android.app.PendingIntent;
import android.app.PictureInPictureParams;
import android.app.RemoteAction;
import android.content.ActivityNotFoundException;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.database.Cursor;
import android.graphics.drawable.Icon;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.system.ErrnoException;
import android.system.Os;
import android.util.Rational;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.widget.ArrayAdapter;
import android.widget.ListView;
import android.widget.Toast;
import java.io.BufferedReader;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.List;

/** Relie Loba (en Rust) au système Android. Rust appelle `demander`, Java répond par `annoncer`. */
public final class MainActivity extends NativeActivity {
    private static final int PICK = 1;
    private static final int PERMISSIONS = 2;
    private static final String TOGGLE = "app.loba.BASCULE";

    static {
        System.loadLibrary("loba");
    }

    static native void annoncer(String quoi, String detail);

    /** Extensions attendues pendant que l'utilisateur répond à la demande de permission. */
    private String mWanted;
    /** Taille de la vidéo en lecture, ou null. */
    private Rational mPlaying;

    private final BroadcastReceiver mToggle = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            annoncer("bascule", "");
        }
    };

    @Override
    protected void onCreate(Bundle state) {
        try {
            // À faire avant super.onCreate : c'est lui qui démarre le code Rust.
            File videos = new File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MOVIES), "Loba");
            Os.setenv("LOBA_BIN", getApplicationInfo().nativeLibraryDir, true);
            Os.setenv("LOBA_DATA", getFilesDir().getAbsolutePath(), true);
            Os.setenv("LOBA_VIDEOS", videos.getAbsolutePath(), true);
            Os.setenv("TMPDIR", getCacheDir().getAbsolutePath(), true);
        } catch (ErrnoException e) {
            throw new IllegalStateException(e);
        }
        super.onCreate(state);
        IntentFilter filter = new IntentFilter(TOGGLE);
        if (Build.VERSION.SDK_INT >= 33) {
            registerReceiver(mToggle, filter, Context.RECEIVER_NOT_EXPORTED);
        } else {
            registerReceiver(mToggle, filter);
        }
        if (state == null) {
            opened(getIntent());
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        opened(intent);
    }

    /** Vidéo envoyée par une autre app. */
    private void opened(Intent intent) {
        if (Intent.ACTION_VIEW.equals(intent.getAction()) && intent.getData() != null) {
            read(intent.getData(), "ouvre");
        }
    }

    @Override
    protected void onDestroy() {
        unregisterReceiver(mToggle);
        super.onDestroy();
    }

    /** Appelé par Rust, depuis n'importe quel fil. */
    @SuppressWarnings("unused")
    void demander(String quoi, String detail) {
        runOnUiThread(() -> {
            switch (quoi) {
                case "choisir" -> choose(detail);
                case "ouvrir" -> show(detail);
                case "plein-ecran" -> fullscreen(detail.equals("oui"));
                case "lecture" -> playing(detail);
                case "reduire" -> {
                    if (hasPip()) {
                        enterPictureInPictureMode(pip());
                    } else {
                        Toast.makeText(this, "Ce téléphone n'a pas de petite fenêtre.", Toast.LENGTH_LONG).show();
                    }
                }
                case "licences" -> licences();
                case "travail" -> WorkService.show(this, detail);
                default -> throw new IllegalArgumentException(quoi);
            }
        });
    }

    // Fichiers

    private static boolean isVideo(String extensions) {
        return extensions.contains("mkv");
    }

    private void choose(String extensions) {
        mWanted = extensions;
        List<String> missing = new ArrayList<>();
        String read = Build.VERSION.SDK_INT >= 33
                ? Manifest.permission.READ_MEDIA_VIDEO
                : Manifest.permission.READ_EXTERNAL_STORAGE;
        if (isVideo(extensions)) {
            // Le Play Store réserve l'accès aux vidéos à d'autres apps. Loba copie alors la vidéo choisie.
            if (!BuildConfig.PLAY || Build.VERSION.SDK_INT <= 32) {
                missing.add(read);
            }
            if (Build.VERSION.SDK_INT <= 29) {
                missing.add(Manifest.permission.WRITE_EXTERNAL_STORAGE);
            }
            if (Build.VERSION.SDK_INT >= 33) {
                missing.add(Manifest.permission.POST_NOTIFICATIONS);
            }
        }
        missing.removeIf(p -> checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED);
        if (missing.isEmpty()) {
            openPicker();
        } else {
            requestPermissions(missing.toArray(new String[0]), PERMISSIONS);
        }
    }

    @Override
    public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        // Sans permission, le fichier choisi reste lisible : Loba le copie.
        if (request == PERMISSIONS && mWanted != null) {
            openPicker();
        }
    }

    private void openPicker() {
        // Les sous-titres n'ont pas de type connu d'Android : on laisse tous les fichiers visibles.
        String type = isVideo(mWanted) ? "video/*" : mWanted.contains("png") ? "image/*" : "*/*";
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE)
                .setType(type);
        try {
            startActivityForResult(intent, PICK);
        } catch (ActivityNotFoundException e) {
            annoncer("erreur", "Ce téléphone n'a pas de sélecteur de fichiers.");
        }
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != PICK) {
            return;
        }
        Uri uri = result == RESULT_OK && data != null ? data.getData() : null;
        if (uri == null) {
            annoncer("annule", "");
            return;
        }
        read(uri, "fichier");
    }

    private void read(Uri uri, String answer) {
        new Thread(() -> {
            try {
                annoncer(answer, locate(uri));
            } catch (IOException | SecurityException e) {
                annoncer("erreur", "Ce fichier n'est pas lisible : " + e.getMessage());
            }
        }).start();
    }

    /** Vrai chemin du fichier choisi. Un fichier sans chemin lisible est copié dans l'app. */
    private String locate(Uri uri) throws IOException {
        try (ParcelFileDescriptor file = getContentResolver().openFileDescriptor(uri, "r")) {
            if (file == null) {
                throw new IOException("fichier absent");
            }
            String path = realPath(file);
            if (path != null) {
                return path;
            }
            return copy(uri, file.getStatSize());
        }
    }

    private static String realPath(ParcelFileDescriptor file) {
        try {
            String path = Os.readlink("/proc/self/fd/" + file.getFd());
            // Un même fichier a plusieurs adresses internes. Seule /storage est stable.
            path = path.replaceFirst("^/mnt/(user/\\d+|media_rw|pass_through/\\d+)/", "/storage/");
            path = path.replaceFirst("^/data/media/", "/storage/emulated/");
            if (!path.startsWith("/storage/")) {
                return null;
            }
            try (InputStream test = new FileInputStream(path)) {
                return test.read() >= 0 ? path : null;
            }
        } catch (ErrnoException | IOException e) {
            return null;
        }
    }

    private String copy(Uri uri, long size) throws IOException {
        String name = "fichier";
        try (Cursor c = getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst() && c.getString(0) != null) {
                // Le nom vient d'une autre app : il ne doit pas changer de dossier.
                name = new File(c.getString(0)).getName();
            }
        }
        File dir = new File(getFilesDir(), "fichiers");
        if (!dir.isDirectory() && !dir.mkdirs()) {
            throw new IOException("dossier impossible à créer");
        }
        if (size > dir.getUsableSpace() - (200L << 20)) {
            throw new IOException("il n'y a pas assez de place sur le téléphone");
        }
        if (size > 50L << 20) {
            runOnUiThread(() -> Toast.makeText(this, "Copie de la vidéo dans Loba…", Toast.LENGTH_LONG).show());
        }
        File target = new File(dir, name);
        if (size > 0 && target.length() == size) {
            return target.getAbsolutePath();
        }
        File part = new File(dir, name + ".part");
        try (InputStream in = getContentResolver().openInputStream(uri);
                OutputStream out = new FileOutputStream(part)) {
            if (in == null) {
                throw new IOException("fichier absent");
            }
            byte[] buffer = new byte[1 << 16];
            for (int n = in.read(buffer); n > 0; n = in.read(buffer)) {
                out.write(buffer, 0, n);
            }
        } catch (IOException e) {
            part.delete();
            throw e;
        }
        if (!part.renameTo(target)) {
            throw new IOException("copie impossible");
        }
        return target.getAbsolutePath();
    }

    private void show(String target) {
        try {
            if (target.startsWith("https://")) {
                startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(target)));
            } else {
                // Android n'a pas d'action sûre pour ouvrir un dossier : on dit où il est.
                Toast.makeText(this, target.replace("/storage/emulated/0/", ""), Toast.LENGTH_LONG).show();
            }
        } catch (ActivityNotFoundException e) {
            Toast.makeText(this, target, Toast.LENGTH_LONG).show();
        }
    }

    /** Liste les licences livrées dans l'APK, puis montre celle que l'utilisateur touche. */
    private void licences() {
        try {
            String[] names = getAssets().list("licences");
            new AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                    .setTitle("Licences")
                    .setItems(names, (dialog, i) -> licence(names[i]))
                    .setNegativeButton("Fermer", null)
                    .show();
        } catch (IOException e) {
            Toast.makeText(this, e.toString(), Toast.LENGTH_LONG).show();
        }
    }

    private void licence(String name) {
        // Une liste de paragraphes : le fichier des crates fait plusieurs centaines de Ko.
        List<String> paragraphs = new ArrayList<>();
        try (BufferedReader in = new BufferedReader(new InputStreamReader(getAssets().open("licences/" + name)))) {
            StringBuilder paragraph = new StringBuilder();
            for (String line = in.readLine(); line != null; line = in.readLine()) {
                if (!line.trim().isEmpty()) {
                    paragraph.append(paragraph.length() == 0 ? "" : "\n").append(line.trim());
                } else if (paragraph.length() > 0) {
                    paragraphs.add(paragraph.toString());
                    paragraph.setLength(0);
                }
            }
            if (paragraph.length() > 0) {
                paragraphs.add(paragraph.toString());
            }
        } catch (IOException e) {
            Toast.makeText(this, e.toString(), Toast.LENGTH_LONG).show();
            return;
        }
        ListView text = new ListView(this);
        text.setDivider(null);
        text.setAdapter(new ArrayAdapter<>(this, R.layout.paragraphe, paragraphs));
        new AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setTitle(name)
                .setView(text)
                .setPositiveButton("Retour", (dialog, i) -> licences())
                .show();
    }

    // Lecture et petite fenêtre

    private void fullscreen(boolean on) {
        if (Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController bars = getWindow().getInsetsController();
            if (bars == null) {
                return;
            }
            bars.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            if (on) {
                bars.hide(WindowInsets.Type.systemBars());
            } else {
                bars.show(WindowInsets.Type.systemBars());
            }
        } else if (on) {
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN);
        } else {
            getWindow().clearFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN);
        }
    }

    private void playing(String size) {
        if (size.isEmpty()) {
            mPlaying = null;
            getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        } else {
            String[] sides = size.split(" ");
            float ratio = Float.parseFloat(sides[0]) / Math.max(1f, Float.parseFloat(sides[1]));
            // Android refuse une fenêtre plus allongée que 2,39.
            mPlaying = new Rational(Math.round(Math.max(0.42f, Math.min(2.39f, ratio)) * 1000), 1000);
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        }
        if (hasPip()) {
            setPictureInPictureParams(pip());
        }
    }

    private boolean hasPip() {
        return getPackageManager().hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE);
    }

    private PictureInPictureParams pip() {
        boolean playing = mPlaying != null;
        String label = playing ? "Pause" : "Lecture";
        PendingIntent toggle = PendingIntent.getBroadcast(this, 0,
                new Intent(TOGGLE).setPackage(getPackageName()), PendingIntent.FLAG_IMMUTABLE);
        Icon icon = Icon.createWithResource(this,
                playing ? android.R.drawable.ic_media_pause : android.R.drawable.ic_media_play);
        PictureInPictureParams.Builder params = new PictureInPictureParams.Builder()
                .setActions(List.of(new RemoteAction(icon, label, label, toggle)));
        if (playing) {
            params.setAspectRatio(mPlaying);
        }
        if (Build.VERSION.SDK_INT >= 31) {
            params.setAutoEnterEnabled(playing);
        }
        return params.build();
    }

    /** Avant Android 12, l'app demande elle-même la petite fenêtre quand on la quitte. */
    @Override
    protected void onUserLeaveHint() {
        super.onUserLeaveHint();
        if (Build.VERSION.SDK_INT < 31 && mPlaying != null && hasPip()) {
            enterPictureInPictureMode(pip());
        }
    }

    @Override
    public void onPictureInPictureModeChanged(boolean small, Configuration config) {
        super.onPictureInPictureModeChanged(small, config);
        annoncer(small ? "petit" : "grand", "");
    }

    @Override
    protected void onStop() {
        super.onStop();
        annoncer("cache", "");
    }
}
