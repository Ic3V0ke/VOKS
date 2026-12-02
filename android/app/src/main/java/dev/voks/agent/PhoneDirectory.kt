package dev.voks.agent

import android.Manifest
import android.annotation.SuppressLint
import android.app.role.RoleManager
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.os.Build
import android.os.SystemClock
import android.provider.ContactsContract.CommonDataKinds.Phone
import android.provider.Settings
import android.telecom.PhoneAccount
import android.telecom.PhoneAccountHandle
import android.telecom.TelecomManager
import android.telephony.ServiceState
import android.telephony.TelephonyManager
import org.json.JSONArray
import org.json.JSONObject
import java.security.MessageDigest
import java.util.UUID

internal fun Context.hasPermission(permission: String) = checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

internal fun Context.isVoksDialer(): Boolean = getSystemService(RoleManager::class.java)?.let {
    it.isRoleAvailable(RoleManager.ROLE_DIALER) && it.isRoleHeld(RoleManager.ROLE_DIALER)
} == true

internal fun dialNumber(value: String): String? {
    if (value.length > 64 || value.any { it !in "0123456789+ ()-.\u00a0\u202f" }) return null
    val number = value.filter { it in "0123456789+" }
    return number.takeIf { it.matches(Regex("\\+?[0-9]{2,20}")) }
}

internal fun requestUuid(value: String): Boolean = value.length == 36 &&
    runCatching { UUID.fromString(value).toString() == value }.getOrDefault(false)

internal class PhoneFault(val code: String) : RuntimeException(code)

internal data class SimAccount(val handle: PhoneAccountHandle, val id: String, val label: String) {
    fun json() = JSONObject().put("id", id).put("label", label)
}

internal class PhoneDirectory(private val context: Context) {
    private val telecom = context.getSystemService(TelecomManager::class.java)!!
    private val telephony = context.getSystemService(TelephonyManager::class.java)!!
    private val privateSettings = context.getSharedPreferences("telephony", Context.MODE_PRIVATE)
    private val accountSalt = privateSettings.getString("accountSalt", null) ?: UUID.randomUUID().toString().also {
        privateSettings.edit().putString("accountSalt", it).apply()
    }
    private var lastChecked: Long? = null
    private var sims = emptyList<SimAccount>()
    private val accountIds = HashMap<PhoneAccountHandle, String>()

    @SuppressLint("MissingPermission")
    fun accounts(refresh: Boolean = false): List<SimAccount> {
        val now = SystemClock.elapsedRealtime()
        if (!context.hasPermission(Manifest.permission.READ_PHONE_STATE)) return emptyList()
        if (!refresh && lastChecked?.let { now - it < 4_000 } == true) return sims
        sims = telecom.callCapablePhoneAccounts.orEmpty().mapNotNull { handle ->
            val account = telecom.getPhoneAccount(handle)
            if (account?.hasCapabilities(PhoneAccount.CAPABILITY_SIM_SUBSCRIPTION) != true) return@mapNotNull null
            val label = account.label?.toString()?.trim()?.take(44).orEmpty()
            SimAccount(handle, accountId(handle), label)
        }.take(4).mapIndexed { index, sim -> sim.copy(label = sim.label.ifEmpty { "SIM ${index + 1}" }) }
        lastChecked = now
        return sims
    }

    fun accountId(handle: PhoneAccountHandle): String = accountIds.getOrPut(handle) {
        val input = "$accountSalt\n${handle.componentName.flattenToString()}\n${handle.id}"
        MessageDigest.getInstance("SHA-256").digest(input.toByteArray()).take(16)
            .joinToString("") { "%02x".format(it.toInt() and 255) }
    }

    @SuppressLint("MissingPermission")
    fun isEmergency(number: String): Boolean = telephony.isEmergencyNumber(number)

    @SuppressLint("MissingPermission")
    fun checkConnection(account: SimAccount) {
        val perSim = telephony.createForPhoneAccountHandle(account.handle)
        val airplane = Settings.Global.getInt(context.contentResolver, Settings.Global.AIRPLANE_MODE_ON, 0) != 0
        val state = runCatching {
            if (Build.VERSION.SDK_INT >= 33) perSim?.getServiceState(TelephonyManager.INCLUDE_LOCATION_DATA_NONE)?.state
            else perSim?.serviceState?.state
        }.getOrNull()
        if (state == ServiceState.STATE_IN_SERVICE) return
        if (airplane) throw PhoneFault("AIRPLANE_MODE")
        if (state == ServiceState.STATE_POWER_OFF) throw PhoneFault("NO_MOBILE_NETWORK")
        // Telecom still decides reachability in OUT_OF_SERVICE (IMS and Wi-Fi calling).
    }

    @SuppressLint("MissingPermission")
    fun place(number: String, sim: SimAccount?, requestId: String? = null) {
        if (!context.hasPermission(Manifest.permission.CALL_PHONE)) throw PhoneFault("PHONE_PERMISSION_REQUIRED")
        val extras = Bundle()
        sim?.let { extras.putParcelable(TelecomManager.EXTRA_PHONE_ACCOUNT_HANDLE, it.handle) }
        requestId?.let {
            extras.putBundle(TelecomManager.EXTRA_OUTGOING_CALL_EXTRAS, Bundle().apply { putString(EXTRA_REQUEST, it) })
        }
        telecom.placeCall(Uri.fromParts("tel", number, null), extras)
    }

    @SuppressLint("MissingPermission")
    fun contacts(query: String, offset: Int): JSONObject {
        if (!context.hasPermission(Manifest.permission.READ_CONTACTS)) throw PhoneFault("CONTACTS_PERMISSION_REQUIRED")
        if (query.length > 100 || offset !in 0..50_000) throw PhoneFault("INVALID_CONTACT_QUERY")
        val source = if (query.isBlank()) Phone.CONTENT_URI else Uri.withAppendedPath(Phone.CONTENT_FILTER_URI, Uri.encode(query))
        val results = JSONArray()
        var index = offset
        var more = false
        val fields = arrayOf(Phone._ID, Phone.DISPLAY_NAME_PRIMARY, Phone.NUMBER, Phone.CONTACT_ID, Phone.NORMALIZED_NUMBER)
        val sort = "${Phone.SORT_KEY_PRIMARY} ASC, ${Phone._ID} ASC"
        val cursor = context.contentResolver.query(source, fields, null, null, sort)
            ?: throw PhoneFault("CONTACTS_UNAVAILABLE")
        cursor.use {
            val unique = HashSet<Pair<Long, String>>()
            while (it.moveToNext()) {
                val number = dialNumber(it.getString(2).orEmpty()) ?: continue
                val normalized = dialNumber(it.getString(4).orEmpty()) ?: number
                if (!unique.add(it.getLong(3) to normalized) || unique.size <= offset) continue
                if (results.length() == 8) { more = true; break }
                index++
                results.put(JSONObject().put("name", it.getString(1)?.take(60).orEmpty())
                    .put("number", number).put("id", it.getLong(0)))
            }
        }
        return JSONObject().put("contacts", results).put("nextOffset", if (more) index else JSONObject.NULL)
    }

    companion object { const val EXTRA_REQUEST = "dev.voks.agent.extra.DIAL_REQUEST" }
}
