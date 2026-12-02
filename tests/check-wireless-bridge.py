"""Verify Agent authentication and status without establishing a call or opening audio."""

import argparse
import hashlib
import hmac
import json
import socket
import struct
import subprocess
import uuid


def take(sock, length):
    data = bytearray()
    while len(data) < length:
        chunk = sock.recv(length - len(data))
        if not chunk:
            raise EOFError("Agent closed the connection")
        data.extend(chunk)
    return bytes(data)


def begin_authentication(sock, key, backend=0):
    challenge = take(sock, 40)
    if challenge[:8] != b"VOKSAB01":
        raise ValueError("Unknown Agent protocol")
    config = bytes([backend, 0, 0, 0, 0, 0])

    def proof(side):
        body = challenge[:8] + bytes([side]) + challenge[8:] + config
        return hmac.digest(key, body, hashlib.sha256)

    sock.sendall(config + proof(1))
    return proof(2)


def packet(sock):
    kind, sequence, _, length = struct.unpack("<BIQH", take(sock, 15))
    if length > 4096:
        raise RuntimeError("Frame exceeds the protocol limit")
    return kind, sequence, take(sock, length)


def command(sock, sequence, payload):
    payload.setdefault("requestId", str(uuid.uuid4()))
    body = json.dumps(payload).encode("utf-8")
    sock.sendall(struct.pack("<BIQH", 8, sequence, 0, len(body)) + body)
    for _ in range(16):
        kind, number, frame = packet(sock)
        if kind == 11:
            continue
        if kind != 9 or number != sequence:
            raise RuntimeError("Expected the identified control reply")
        reply = json.loads(frame)
        if reply["requestId"] != payload["requestId"]:
            raise RuntimeError("Control reply request ID mismatch")
        return reply
    raise RuntimeError("No reply after control events")


def remote_control(port, key):
    with socket.create_connection(("127.0.0.1", port), timeout=4) as invalid:
        begin_authentication(invalid, bytes([key[0] ^ 1]) + key[1:], 3)
        try:
            take(invalid, 32)
        except (EOFError, ConnectionResetError):
            print("Control HMAC rejected")
        else:
            raise RuntimeError("Control accepted an invalid HMAC")

    with socket.create_connection(("127.0.0.1", port), timeout=4) as control:
        proof = begin_authentication(control, key, 3)
        if not hmac.compare_digest(proof, take(control, 32)):
            raise RuntimeError("Control Agent proof invalid")
        state = command(control, 1, {"type": "CALL_GET_STATE"})["data"]
        assert state["protocolVersion"] == 2
        print("Control state:", json.dumps({key: state[key] for key in (
            "dialerRole", "phonePermission", "contactsPermission", "shizukuReady"
        )} | {"simCount": len(state["simAccounts"]), "callCount": len(state["calls"])}))
        with socket.create_connection(("127.0.0.1", port), timeout=4) as probe:
            proof = begin_authentication(probe, key)
            assert hmac.compare_digest(take(probe, 32), proof)
            assert packet(probe)[0] == 4
        print("Concurrent read-only status responding")
        invalid_dial = {"type": "CALL_DIAL", "number": "invalid"}
        first = command(control, 2, invalid_dial)
        expected = ("INVALID_NUMBER" if state["phonePermission"] else "PHONE_PERMISSION_REQUIRED") if state["dialerRole"] else "DIALER_REQUIRED"
        assert first.get("error") == expected and not first["ok"]
        assert command(control, 3, invalid_dial) == first
        if state["dialerRole"]:
            conflict = invalid_dial | {"number": "also-invalid"}
            assert command(control, 4, conflict).get("error") == "REQUEST_ID_CONFLICT"
            different_call = {"type": "CALL_HANGUP", "callId": str(uuid.uuid4())}
            assert command(control, 5, different_call).get("error") == "CALL_NOT_FOUND"
            print("Invalid number, replay, request conflict and unknown call ID rejected")
        else:
            print("Dialer role enforced and rejected command replayed without execution")


def check(adb, selection, telephony=False):
    def run(*arguments):
        return subprocess.run(
            [adb, *selection, *arguments],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=7,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )

    response = run("exec-out", "run-as", "dev.voks.agent", "cat", "no_backup/voks-bridge.json")
    try:
        endpoint = json.loads(response.stdout)
        if response.returncode != 0 or endpoint["version"] != 1:
            raise ValueError
        phone_port = int(endpoint["port"])
        key = bytes.fromhex(endpoint["token"])
        if not 0 < phone_port < 65536 or len(key) != 32:
            raise ValueError
    except (ValueError, KeyError, TypeError):
        raise SystemExit("Enable the PC connection in VOKS Agent and check Wireless ADB.") from None

    forward = run("forward", "--no-rebind", "tcp:0", f"tcp:{phone_port}")
    if forward.returncode != 0:
        raise SystemExit("Could not create the Wireless ADB forward.")
    port = int(forward.stdout)
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=4) as invalid:
            begin_authentication(invalid, bytes([key[0] ^ 1]) + key[1:])
            try:
                take(invalid, 32)
            except (EOFError, ConnectionResetError):
                print("Wrong HMAC rejected")
            else:
                raise RuntimeError("Wrong HMAC was accepted")
        with socket.create_connection(("127.0.0.1", port), timeout=4) as valid:
            proof = begin_authentication(valid, key)
            if not hmac.compare_digest(take(valid, 32), proof):
                raise ValueError("Agent's proof is invalid")
            kind, _, body = packet(valid)
            if kind != 4:
                raise RuntimeError("Expected an Agent status frame")
            status = json.loads(body)
            if not (status["armed"] and status["shizuku"] == "SUPPORTED" and status["shizukuPermission"]):
                raise RuntimeError("Agent or Shizuku is not ready")
            print(f"Authenticated Wireless ADB bridge: {status['callState']}")
        if telephony:
            remote_control(port, key)
    finally:
        run("forward", "--remove", f"tcp:{port}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adb", default="adb")
    parser.add_argument("--transport-id", type=int)
    parser.add_argument("--telephony", action="store_true")
    args = parser.parse_args()
    check(args.adb, ["-t", str(args.transport_id)] if args.transport_id else ["-e"], args.telephony)
