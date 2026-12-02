package dev.voks.agent

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Person
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.util.Log

internal class CallNotifications(private val context: Context) {
    private val manager = context.getSystemService(NotificationManager::class.java)!!

    init {
        safely {
            manager.createNotificationChannels(listOf(
                NotificationChannel(RING_CHANNEL, "Входящие вызовы", NotificationManager.IMPORTANCE_HIGH).apply {
                    setSound(null, null) // Telecom owns the phone ringtone.
                    lockscreenVisibility = Notification.VISIBILITY_PRIVATE
                },
                NotificationChannel(ACTIVE_CHANNEL, "Текущий вызов", NotificationManager.IMPORTANCE_LOW),
            ))
        }
    }

    fun cancel() { safely { manager.cancel(NOTICE) } }

    @SuppressLint("MissingPermission")
    fun publish(call: PhoneCall, incoming: Boolean) {
        // Android only accepts CallStyle here when it has a full-screen intent for ringing.
        val fullScreen = incoming && runCatching {
            Build.VERSION.SDK_INT < 34 || manager.canUseFullScreenIntent()
        }.getOrDefault(false)
        if (fullScreen && safely { manager.notify(NOTICE, build(call, incoming, fullScreen = true)) }) return
        safely { manager.notify(NOTICE, build(call, incoming, fullScreen = false)) }
    }

    internal fun build(call: PhoneCall, incoming: Boolean, fullScreen: Boolean, channel: String =
        if (incoming) RING_CHANNEL else ACTIVE_CHANNEL): Notification {
        val open = PendingIntent.getActivity(context, 0, context.phoneIntent(), PendingIntent.FLAG_IMMUTABLE)
        val showCaller = AgentPreferences(context).showCaller
        val title = if (incoming) "Входящий вызов" else "Текущий вызов"
        val caller = if (showCaller) call.displayName() else "Телефонный вызов"
        val builder = Notification.Builder(context, channel)
            .setContentIntent(open).setContentTitle(title)
            .setContentText(caller).setSmallIcon(android.R.drawable.stat_sys_phone_call)
            .setCategory(Notification.CATEGORY_CALL)
            .setVisibility(if (showCaller) Notification.VISIBILITY_PUBLIC else Notification.VISIBILITY_PRIVATE).setOngoing(true)
        if (!incoming) {
            builder.addAction(action(call, "CALL_HANGUP", "Завершить"))
        } else {
            val decline = action(call, "CALL_REJECT", "Отклонить")
            val answer = action(call, "CALL_ANSWER", "Принять")
            if (fullScreen) {
                val person = Person.Builder().setName(caller).setImportant(true).build()
                builder.setStyle(Notification.CallStyle.forIncomingCall(person, decline.actionIntent, answer.actionIntent))
                    .setFullScreenIntent(open, true)
            } else {
                builder.addAction(decline).addAction(answer)
            }
        }
        return builder.build()
    }

    private fun action(call: PhoneCall, type: String, title: String): Notification.Action {
        val intent = Intent(context, PhoneActionReceiver::class.java).setAction(type)
            .setData(Uri.fromParts("voks-call", call.id, null)).putExtra(EXTRA_CALL_ID, call.id)
        val pending = PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_IMMUTABLE)
        return Notification.Action.Builder(null, title, pending).build()
    }

    private inline fun safely(operation: () -> Unit): Boolean = try {
        operation()
        true
    } catch (error: RuntimeException) {
        // Posting is optional for Telecom state and the bridge. Do not log the notification or caller.
        Log.w("VoksCallNotice", error.javaClass.simpleName)
        false
    }

    private companion object {
        const val NOTICE = 73
        const val RING_CHANNEL = "voks_calls_incoming"
        const val ACTIVE_CHANNEL = "voks_calls_active"
    }
}
