package app.loba;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import android.os.PowerManager;
import android.util.Log;

/** Garde Loba en vie pendant une traduction, et montre l'avancement dans une notification. */
public final class WorkService extends Service {
    private static final String CHANNEL = "travail";
    private static final int ID = 1;
    private static boolean sRunning;

    private PowerManager.WakeLock mLock;

    /** `detail` : pourcentage, espace, texte. Vide : le travail est fini. */
    static void show(Context context, String detail) {
        Intent intent = new Intent(context, WorkService.class);
        if (detail.isEmpty()) {
            sRunning = false;
            context.stopService(intent);
        } else if (sRunning) {
            context.getSystemService(NotificationManager.class).notify(ID, build(context, detail));
        } else {
            try {
                context.startForegroundService(intent.putExtra("detail", detail));
                sRunning = true;
            } catch (IllegalStateException e) {
                // Android refuse un départ quand l'app est cachée. Le travail continue sans protection.
                Log.w("Loba", "Travail sans notification", e);
            }
        }
    }

    private static Notification build(Context context, String detail) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        manager.createNotificationChannel(
                new NotificationChannel(CHANNEL, "Traductions en cours", NotificationManager.IMPORTANCE_LOW));
        int space = detail.indexOf(' ');
        PendingIntent open = PendingIntent.getActivity(context, 0,
                new Intent(context, MainActivity.class), PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.ic_travail)
                .setContentTitle("Loba")
                .setContentText(detail.substring(space + 1))
                .setProgress(100, Integer.parseInt(detail.substring(0, space)), false)
                .setContentIntent(open)
                .setOnlyAlertOnce(true)
                .setOngoing(true)
                .build();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int id) {
        Notification notification = build(this, intent.getStringExtra("detail"));
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        } else {
            startForeground(ID, notification);
        }
        if (mLock == null) {
            mLock = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "loba:travail");
            mLock.acquire(6 * 60 * 60 * 1000L);
        }
        return START_NOT_STICKY;
    }

    /** Android 15 limite ce service à six heures par jour. */
    @Override
    public void onTimeout(int id, int type) {
        sRunning = false;
        stopSelf();
    }

    @Override
    public void onDestroy() {
        if (mLock != null && mLock.isHeld()) {
            mLock.release();
        }
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
