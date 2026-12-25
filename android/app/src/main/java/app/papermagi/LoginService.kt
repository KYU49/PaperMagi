package app.papermagi

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder

/**
 * ブラウザでログインしている間、アプリを動かしておく。
 *
 * ログインの結果は、ブラウザからこのアプリの中のサーバー（127.0.0.1）に届く。画面の後ろに
 * 回ったアプリは、止められたり通信できなくなったりするため。
 */
class LoginService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val manager = getSystemService(NotificationManager::class.java)
        val name = tr("drive.sign_in")
        manager.createNotificationChannel(NotificationChannel(ID, name, NotificationManager.IMPORTANCE_LOW))
        val notification = Notification.Builder(this, ID)
            .setSmallIcon(R.drawable.launcher)
            .setContentTitle(tr("drive.waiting"))
            .build()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(1, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SHORT_SERVICE)
        } else {
            startForeground(1, notification)
        }
        return START_NOT_STICKY
    }

    /** 3分たつと呼ばれる。ログインは、画面に戻れば続けられる。 */
    override fun onTimeout(startId: Int) = stopSelf()

    companion object {
        private const val ID = "login"

        fun start(context: Context) {
            // 画面を出している間に呼ぶので、普通の始め方でよい。すぐに止めても問題が起きない
            context.startService(Intent(context, LoginService::class.java))
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, LoginService::class.java))
        }
    }
}
