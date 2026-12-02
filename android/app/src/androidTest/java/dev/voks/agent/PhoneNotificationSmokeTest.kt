package dev.voks.agent

import android.annotation.SuppressLint
import android.app.Activity
import android.app.Instrumentation
import android.app.NotificationChannel
import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.os.Bundle
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import android.view.View
import android.view.ViewGroup
import android.widget.TextView
import kotlinx.coroutines.runBlocking
import java.security.KeyFactory
import java.security.KeyStore
import java.security.PrivateKey
import java.security.Signature
import java.util.UUID

class PhoneNotificationSmokeTest : Instrumentation() {
    private var lanKeyCheck = false
    private var stage05 = false
    private var uiLaunch = false

    override fun onCreate(arguments: Bundle?) {
        super.onCreate(arguments)
        lanKeyCheck = arguments?.getString("lan-key") == "check"
        stage05 = arguments?.getString("stage-05") == "check"
        uiLaunch = arguments?.getString("ui-launch") == "check"
        start()
    }

    override fun onStart() {
        super.onStart()
        if (lanKeyCheck) {
            checkLanKey()
            return
        }
        if (stage05) {
            checkCompanion()
            return
        }
        if (uiLaunch) {
            checkMainActivity()
            return
        }
        val result = Bundle()
        var status = Activity.RESULT_CANCELED
        runOnMainSync {
            try {
                checkNotifications()
                result.putString("notifications", "DIALING ACTIVE RINGING passed")
                status = Activity.RESULT_OK
            } catch (error: Exception) {
                result.putString("failure", error.javaClass.simpleName)
            }
        }
        finish(status, result)
    }

    private fun checkMainActivity() {
        val result = Bundle()
        val activity = startActivitySync(Intent(targetContext, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK))
        waitForIdleSync()
        val content = activity.findViewById<ViewGroup>(android.R.id.content)
        var status = Activity.RESULT_CANCELED
        runOnMainSync {
            try {
                val laidOut = content.isLaidOut && content.width > 0
                result.putBoolean("windowLaidOut", laidOut)
                if (laidOut) {
                    val nav = descendants(content).filterIsInstance<FloatingNavigation>().first()
                    val indicator = nav.getChildAt(0)
                    check(indicator.width > 0 && indicator.height > 0)
                    result.putString("selectedIndicator", "PASS")
                }
                descendants(content).firstOrNull { it.contentDescription == "Закрыть" && it.isClickable }?.performClick()
                check(descendants(content).filterIsInstance<TextView>().any { it.text == "Подключение" })
                check(descendants(content).first { it.contentDescription == "Устройства" && it.isClickable }.performClick())
                check(descendants(content).filterIsInstance<TextView>().any { it.text == "Устройства" })
                check(descendants(content).first { it.contentDescription == "Настройки" && it.isClickable }.performClick())
                check(descendants(content).first { it.isClickable && it.contentDescription?.startsWith("Тема, ") == true }.performClick())
                check(descendants(content).filterIsInstance<TextView>().any { it.text == "Оформление" && it.isAccessibilityHeading })
                result.putString("mainActivity", "PASS")
                status = Activity.RESULT_OK
            } catch (error: Exception) {
                result.putString("failure", error.javaClass.simpleName)
            }
        }
        waitForIdleSync()
        runOnMainSync { activity.finish() }
        finish(status, result)
    }

    private fun descendants(view: View): Sequence<View> = sequence {
        yield(view)
        if (view is ViewGroup) {
            for (index in 0 until view.childCount) yieldAll(descendants(view.getChildAt(index)))
        }
    }

    private fun checkCompanion() {
        val result = Bundle()
        val prefix = "companion_instrumentation_"
        val sandbox = object : ContextWrapper(targetContext) {
            override fun getSharedPreferences(name: String, mode: Int) = super.getSharedPreferences(prefix + name, mode)
        }
        val data = sandbox.getSharedPreferences("lan_trust", Context.MODE_PRIVATE)
        val status = try {
            val olderPin = "a".repeat(64)
            val newerPin = "b".repeat(64)
            data.edit().clear().putString("desktopPin", olderPin).commit()
            val computers = TrustedComputers(sandbox)
            check(computers.has(olderPin) && computers.trust(newerPin))
            computers.name(olderPin, "Рабочий ПК")
            computers.connected(olderPin)
            val migrated = TrustedComputers(sandbox).list()
            check(migrated.size == 2 && migrated.first().name == "Рабочий ПК" && migrated.first().lastSeen > 0)
            check(computers.revoke(newerPin) && computers.has(olderPin) && !computers.has(newerPin))
            check(computers.revoke(null) && !computers.has(olderPin) && !data.contains("desktopPin"))
            result.putString("pairing", "PASS")

            runOnMainSync {
                val prefs = AgentPreferences(sandbox)
                check(!prefs.showCaller && prefs.autoConnect && !prefs.reduceMotion)
                val call = PhoneCall(UUID.randomUUID().toString(), PhoneDirection.INCOMING, null, "Проверка VOKS",
                    null, PhoneCallState.RINGING, System.currentTimeMillis())
                val notices = CallNotifications(sandbox)
                fun displayName() = notices.build(call, incoming = true, fullScreen = false).extras.getCharSequence(Notification.EXTRA_TEXT)?.toString()
                check(displayName() == "Телефонный вызов")
                prefs.showCaller = true
                prefs.theme = AgentTheme.DARK
                prefs.reduceMotion = true
                prefs.autoConnect = false
                check(displayName() == "Проверка VOKS")
                val saved = AgentPreferences(sandbox)
                check(saved.showCaller && saved.theme == AgentTheme.DARK && saved.reduceMotion && !saved.autoConnect)
            }
            result.putString("privacyAndSettings", "PASS")

            val report = runBlocking { AgentDiagnostics(targetContext).run() }
            check(probeStatus(report.optJSONObject("userService")) == ProbeStatus.SUPPORTED)
            result.putString("helper", "PASS")
            result.putString("direct", report.optJSONObject("direct")?.optString("status"))
            result.putString("redirection", report.optJSONObject("redirection")?.optString("status"))
            Activity.RESULT_OK
        } catch (error: Exception) {
            result.putString("failure", error.javaClass.simpleName)
            Activity.RESULT_CANCELED
        } finally {
            targetContext.deleteSharedPreferences(prefix + "lan_trust")
            targetContext.deleteSharedPreferences(prefix + "companion")
        }
        finish(status, result)
    }

    private fun checkLanKey() {
        val result = Bundle()
        val status = try {
            val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            val alias = if (store.containsAlias(LAN_TLS_KEY_ALIAS)) LAN_TLS_KEY_ALIAS else LEGACY_LAN_TLS_KEY_ALIAS
            val key = store.getKey(alias, null) as PrivateKey
            val info = KeyFactory.getInstance("EC", "AndroidKeyStore").getKeySpec(key, KeyInfo::class.java)
            result.putBoolean("rawDigestAuthorized", KeyProperties.DIGEST_NONE in info.digests)
            val digest = ByteArray(32) { it.toByte() }
            val signed = Signature.getInstance("NONEwithECDSA").run { initSign(key); update(digest); sign() }
            check(Signature.getInstance("NONEwithECDSA").run {
                initVerify(store.getCertificate(alias)); update(digest); verify(signed)
            })
            result.putString("tlsKey", "PASS")
            Activity.RESULT_OK
        } catch (error: Exception) {
            result.putString("failure", error.javaClass.simpleName)
            result.putString("cause", error.cause?.javaClass?.simpleName)
            Activity.RESULT_CANCELED
        }
        finish(status, result)
    }

    @SuppressLint("MissingPermission")
    private fun checkNotifications() {
        val manager = checkNotNull(targetContext.getSystemService(NotificationManager::class.java))
        val notices = CallNotifications(targetContext)
        val channel = "voks_notice_regression"
        manager.createNotificationChannel(NotificationChannel(channel, "Проверка уведомлений VOKS", NotificationManager.IMPORTANCE_LOW))
        val id = 79
        try {
            val base = PhoneCall(UUID.randomUUID().toString(), PhoneDirection.OUTGOING, null, "Проверка VOKS",
                null, PhoneCallState.DIALING, System.currentTimeMillis())
            for (state in listOf(PhoneCallState.DIALING, PhoneCallState.ACTIVE, PhoneCallState.RINGING)) {
                val ringing = state == PhoneCallState.RINGING
                val call = base.copy(state = state, direction = if (ringing) PhoneDirection.INCOMING else base.direction)
                val notice = notices.build(call, incoming = ringing, fullScreen = false, channel = channel)
                check(notice.fullScreenIntent == null)
                check(notice.actions.map { it.title.toString() } == if (ringing) listOf("Отклонить", "Принять") else listOf("Завершить"))
                manager.notify(id, notice)
                manager.cancel(id)
            }
        } finally {
            manager.cancel(id)
            manager.deleteNotificationChannel(channel)
        }
    }
}
