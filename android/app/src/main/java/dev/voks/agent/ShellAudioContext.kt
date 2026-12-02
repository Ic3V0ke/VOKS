package dev.voks.agent

import android.content.AttributionSource
import android.content.Context
import android.content.ContextWrapper
import android.media.AudioManager
import android.os.Process

internal class ShellAudioContext(base: Context) : ContextWrapper(base) {
    init {
        require(Process.myUid() == SHELL_UID && base.applicationInfo.uid == SHELL_UID &&
            base.packageName == "com.android.shell") { "WRONG_HELPER_ATTRIBUTION" }
    }

    // A package context from app_process may carry the base system attribution.
    // Explicitly identify the package that owns this process's actual UID.
    private val source = AttributionSource.Builder(Process.myUid()).setPackageName(base.packageName).build()

    override fun getApplicationContext(): Context = this
    override fun getAttributionSource(): AttributionSource = source

    fun audioManager(): AudioManager =
        AudioManager::class.java.getConstructor(Context::class.java).newInstance(this)
}
