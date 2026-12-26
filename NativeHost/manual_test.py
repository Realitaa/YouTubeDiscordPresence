import json, os, select, struct, subprocess, sys, time

BIN = os.path.join(os.path.dirname(os.path.abspath(__file__)), "target/release/youtubediscordpresence-host")
proc = subprocess.Popen([BIN], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)

def send(obj):
    data = json.dumps(obj).encode()
    proc.stdin.write(struct.pack("<I", len(data)) + data)
    proc.stdin.flush()

buf = b""
def read_msg(timeout=30):
    global buf
    deadline = time.time() + timeout
    while time.time() < deadline:
        if len(buf) >= 4:
            n = struct.unpack("<I", buf[:4])[0]
            if len(buf) >= 4 + n:
                payload = buf[4:4+n]
                buf = buf[4+n:]
                return json.loads(payload)
        r, _, _ = select.select([proc.stdout], [], [], max(0, deadline - time.time()))
        if r:
            chunk = os.read(proc.stdout.fileno(), 65536)
            if not chunk:
                return None
            buf += chunk
    raise TimeoutError("no framed reply within timeout")

send({"getNativeVersion": True})
print("version reply:", read_msg())

now = int(time.time() * 1000)
send({
    "presenceData": {
        "details": "Never Gonna Give You Up",
        "details_url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        "state": "by Rick Astley",
        "state_url": "https://www.youtube.com/channel/UCuAXFkgsw1L7xaCfnd5JJOw",
        "assets": {
            "large_image": "https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg",
            "large_text": "Never Gonna Give You Up",
            "small_image": "playing-icon-6",
            "small_text": "YouTubeDiscordPresence on GitHub",
        },
        "timestamps": {"start": now - 60500.25, "end": now + 150000.75},
        "type": 3,
    },
    "jsApplicationType": "youtube",
})
print("update reply1:", read_msg())
print("update reply2:", read_msg())
time.sleep(1)
send({"presenceData": "#*IDLE*#"})
print("idle reply1:", read_msg())
proc.stdin.close()
rc = proc.wait(timeout=10)
print("exit:", rc)
print("stderr:\n", proc.stderr.read().decode()[:3000])
sys.exit(0 if rc == 0 else 1)
