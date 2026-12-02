package dev.voks.agent

import android.content.Context
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.DataInputStream
import java.net.Socket

internal class RequestReceipts<T>(private val capacity: Int) {
    private val receipts = LinkedHashMap<String, Pair<String, T>>()

    fun execute(id: String, arguments: String, action: () -> T): T {
        receipts[id]?.let { (original, response) ->
            if (original != arguments) throw PhoneFault("REQUEST_ID_CONFLICT")
            return response
        }
        val response = action()
        receipts[id] = arguments to response
        if (receipts.size > capacity) receipts.remove(receipts.keys.first())
        return response
    }
}

internal class CallControl(private val context: Context, private val shizukuReady: () -> Boolean) {
    private val receipts = RequestReceipts<JSONObject>(256)
    private val dialLedger = context.getSharedPreferences("dial_receipts", Context.MODE_PRIVATE)

    suspend fun serve(socket: Socket, desktopName: (String) -> Unit = {}) {
        socket.soTimeout = 8_000
        val reader = BridgeReader(DataInputStream(socket.getInputStream()))
        val writer = BridgeWriter(socket.getOutputStream())
        var oldState: JSONObject? = null
        while (!socket.isClosed) {
            val header = reader.header()
            require(header.kind == BRIDGE_CALL_COMMAND && header.length > 0) { "EXPECTED_CALL_COMMAND" }
            val command = JSONObject(reader.text(header))
            val reply = respond(command)
            val state = reply.optJSONObject("data")?.takeIf { it.has("protocolVersion") }
            if (state != null) {
                (command.opt("desktopName") as? String)?.let(desktopName)
                sendEvents(writer, oldState, state)
                oldState = state
            }
            writer.send(BRIDGE_CALL_REPLY, number = header.number, body = reply.toString().toByteArray(Charsets.UTF_8))
        }
    }

    private suspend fun respond(command: JSONObject): JSONObject {
        val id = command.optString("requestId")
        val operation = command.optString("type")
        return outcome(id) {
            if (!requestUuid(id)) throw PhoneFault("INVALID_REQUEST_ID")
            when (operation) {
                "CALL_GET_CONTACTS" -> TelecomCalls.contacts(command.optString("query"), command.optInt("offset"))
                "CALL_GET_STATE" -> withContext(Dispatchers.Main.immediate) { TelecomCalls.snapshot(shizukuReady()) }
                "CALL_GET_SIM_ACCOUNTS" -> withContext(Dispatchers.Main.immediate) {
                    JSONObject().put("simAccounts", JSONArray(TelecomCalls.accounts(true).map(SimAccount::json)))
                }
                else -> withContext(Dispatchers.Main.immediate) {
                    receipts.execute(id, command.toString()) { mutate(id, operation, command) }
                }
            }
        }
    }

    private fun mutate(requestId: String, type: String, command: JSONObject): JSONObject {
        // This receipt also covers platform errors after a command reaches Telecom.
        return try {
            if (!context.isVoksDialer()) throw PhoneFault("DIALER_REQUIRED")
            val pc = command.optString("target") == AudioTarget.PC.name
            val muted = command.optBoolean("muted", true)
            if (pc && !shizukuReady()) throw PhoneFault("SHIZUKU_UNAVAILABLE")
            if (type == "CALL_DIAL") {
                claimDial(requestId)
                val sim = command.optString("simId").ifEmpty { null }
                JSONObject().put("callId", TelecomCalls.dialRemote(command.optString("number"), sim, pc, muted, requestId))
            } else {
                val callId = command.optString("callId")
                if (!requestUuid(callId)) throw PhoneFault("INVALID_CALL_ID")
                TelecomCalls.operate(callId, type, remote = true, pc = pc, muted = muted, digit = command.optString("digit").singleOrNull())
                JSONObject().put("callId", callId)
            }
        } catch (fault: PhoneFault) {
            JSONObject().put("mutationError", fault.code)
        } catch (_: SecurityException) {
            JSONObject().put("mutationError", "PHONE_PERMISSION_REQUIRED")
        } catch (_: Exception) {
            JSONObject().put("mutationError", "TELECOM_ERROR")
        }
    }

    private fun claimDial(requestId: String) {
        if (dialLedger.contains(requestId)) throw PhoneFault("DIAL_ALREADY_REQUESTED")
        val old = dialLedger.all.entries.sortedBy { it.value as? Long ?: 0L }
        val transaction = dialLedger.edit().putLong(requestId, System.currentTimeMillis())
        old.take((old.size - 255).coerceAtLeast(0)).forEach { transaction.remove(it.key) }
        if (!transaction.commit()) throw PhoneFault("DIAL_RECEIPT_UNAVAILABLE")
    }

    private suspend fun outcome(id: String, block: suspend () -> JSONObject): JSONObject {
        val result = JSONObject().put("requestId", id)
        return try {
            val data = block()
            val error = data.optString("mutationError")
            if (error.isNotEmpty()) throw PhoneFault(error)
            result.put("ok", true).put("data", data)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (fault: PhoneFault) {
            result.put("ok", false).put("error", fault.code)
        } catch (_: SecurityException) {
            result.put("ok", false).put("error", "PHONE_PERMISSION_REQUIRED")
        } catch (_: Exception) {
            result.put("ok", false).put("error", "TELECOM_ERROR")
        }
    }

    private fun sendEvents(writer: BridgeWriter, before: JSONObject?, after: JSONObject) {
        if (before?.optJSONArray("simAccounts")?.toString() != after.optJSONArray("simAccounts")?.toString()) {
            writer.text(BRIDGE_CALL_EVENT, JSONObject().put("type", "SIM_ACCOUNTS_UPDATED").toString())
        }
        val previous = callRows(before)
        for ((id, call) in callRows(after)) {
            val prior = previous[id]
            val state = call.getString("state")
            if (prior?.optString("state") == state) continue
            val event = when (state) {
                "RINGING" -> "CALL_INCOMING"
                "ACTIVE" -> "CALL_CONNECTED"
                "DISCONNECTED" -> "CALL_DISCONNECTED"
                "ERROR" -> "CALL_ERROR"
                else -> "CALL_STATE_CHANGED"
            }
            if (before == null && state in setOf("DISCONNECTED", "ERROR")) continue
            writer.text(BRIDGE_CALL_EVENT, JSONObject().put("type", event).put("callId", id).put("state", state).toString())
        }
    }

    private fun callRows(state: JSONObject?): Map<String, JSONObject> {
        val array = state?.optJSONArray("calls") ?: return emptyMap()
        return (0 until array.length()).map(array::getJSONObject).associateBy { it.getString("callId") }
    }
}
