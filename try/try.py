#!/usr/bin/env python3
"""Never merged. Tries an installed Stash the way a listener uses it, on a machine that has none of the project's own tools.

    try.py <music folder> <what this run is called> [--keep] [--upgraded] -- <what starts the app>

It opens the app as installed, finds the core it runs (the port it listens on), adds the music folder, plays a song of each format,
listens to what comes out where the machine has a sound output that can be listened to, looks at the window (its words, read from a
picture), closes the app and opens it again. Every line says ok, NOT SO or note. Only NOT SO fails it.
Standard library only: it runs in bare Fedora, Debian and Arch containers.
"""
import array, json, math, os, platform, re, shutil, signal, subprocess, sys, time, urllib.parse, urllib.request

LINUX, MAC, WIN = (platform.system() == s for s in ("Linux", "Darwin", "Windows"))
bad = []


def ok(what, so, more=""):
    print(f"{'ok     ' if so else 'NOT SO '} {what}{'  (' + str(more) + ')' if more != '' else ''}", flush=True)
    if not so:
        bad.append(what)
    return so


def note(what):
    print(f"note    {what}", flush=True)


def run(*cmd, timeout=60, **kw):
    try:
        return subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, errors="replace", **kw)
    except (OSError, subprocess.TimeoutExpired) as e:
        return subprocess.CompletedProcess(cmd, 255, "", str(e))


# ---- the program

def pids():
    if LINUX:
        found = []
        for p in filter(str.isdigit, os.listdir("/proc")):
            try:
                if open(f"/proc/{p}/comm").read().strip() == "stash-desktop"[:15] and open(f"/proc/{p}/stat").read().split(")")[1].split()[0] != "Z":
                    found.append(int(p))
            except OSError:
                pass
        return found
    if MAC:
        return [int(p) for p in run("pgrep", "-x", "stash-desktop").stdout.split()]
    out = run("tasklist", "/FI", "IMAGENAME eq stash-desktop.exe", "/FO", "CSV", "/NH").stdout
    return [int(m) for m in re.findall(r'"stash-desktop\.exe","(\d+)"', out)]


def listening(pid):
    if LINUX:
        inodes = set()
        try:
            for fd in os.listdir(f"/proc/{pid}/fd"):
                m = re.match(r"socket:\[(\d+)\]", os.readlink(f"/proc/{pid}/fd/{fd}"))
                if m:
                    inodes.add(m.group(1))
        except OSError:
            return []
        rows = [l.split() for l in open(f"/proc/{pid}/net/tcp").read().splitlines()[1:]]
        return [int(r[1].split(":")[1], 16) for r in rows if r[3] == "0A" and r[9] in inodes]
    if MAC:
        return [int(p) for p in re.findall(r":(\d+) \(LISTEN\)", run("lsof", "-nP", "-a", "-p", str(pid), "-iTCP", "-sTCP:LISTEN").stdout)]
    out = run("powershell", "-NoProfile", "-Command", f"(Get-NetTCPConnection -State Listen -OwningProcess {pid}).LocalPort").stdout
    return [int(p) for p in out.split() if p.isdigit()]


port = started = None


def api(path, body=None, method=None, timeout=60):
    data = None if body is None else json.dumps(body).encode()
    q = urllib.request.Request(f"http://127.0.0.1:{port}/api/{path}", data, {"Content-Type": "application/json"}, method=method or ("POST" if data else "GET"))
    try:
        with urllib.request.urlopen(q, timeout=timeout) as a:
            return json.loads(a.read() or b"null")
    except urllib.error.HTTPError as e:
        return {"refused": e.code, "why": e.read().decode(errors="replace")[:300]}


def opened(cmd, log):
    """Starts the app and waits for its core. Seconds it took, or None."""
    global port
    began = time.time()
    kw = {"creationflags": 0x00000008} if WIN else {"start_new_session": True}
    global started
    started = subprocess.Popen(cmd, stdout=open(log, "a"), stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, **kw)
    while time.time() - began < 90:
        for pid in pids():
            for p in listening(pid):
                port = p
                try:
                    if "status" in (api("player", timeout=5) or {}):
                        return time.time() - began
                except OSError:
                    pass
        time.sleep(0.3)
    return None


def closed():
    """Closed as a listener closes it where that can be done from here; else asked to end."""
    if MAC:
        run("osascript", "-e", 'tell application "Stash" to quit', timeout=20)
    elif WIN:
        run("taskkill", "/IM", "stash-desktop.exe")
    else:
        w = run("xdotool", "search", "--name", "^Stash$").stdout.split()
        if w:
            run("xdotool", "windowclose", w[-1])
    for _ in range(40):
        if not pids():
            return "closed"
        time.sleep(0.25)
    for p in pids():
        os.kill(p, signal.SIGTERM)
    time.sleep(3)
    return "ended by hand" if not pids() else "would not end"


# ---- the window

def words(name):
    """What the screen says, read from a picture of it."""
    png = f"{name}.png"
    if MAC:
        run("screencapture", "-x", png)
        out = run("swift", os.path.join(os.path.dirname(os.path.abspath(__file__)), "read.swift"), png, timeout=180)
        return out.stdout if out.returncode == 0 else f"(not read: {out.stderr[-300:]})"
    if LINUX:
        got = run("import", "-window", "root", png)
        if got.returncode:
            return f"(no picture: {got.stderr[-200:]})"
        run("convert", png, "-resize", "200%", "-colorspace", "Gray", "-negate", "big.png")
        out = run("tesseract", "big.png", "-", "--psm", "11", timeout=120)
        if not out.stdout.strip():
            look = run("convert", png, "-format", "%wx%h, mean %[fx:mean], spread %[fx:standard_deviation], %k colours", "info:")
            print(f"        no words in it: the picture is {look.stdout}{look.stderr[-200:]}; the reader said {out.returncode} {out.stderr[-300:]}", flush=True)
            top = run("xwininfo", "-root", "-tree").stdout
            print("\n".join(l for l in top.splitlines() if "tash" in l)[:600])
        return out.stdout if out.returncode == 0 else f"(not read: {out.stderr[-300:]})"
    ps = ("Add-Type -AssemblyName System.Windows.Forms,System.Drawing;$b=[System.Windows.Forms.SystemInformation]::VirtualScreen;"
          "$m=New-Object System.Drawing.Bitmap $b.Width,$b.Height;[System.Drawing.Graphics]::FromImage($m).CopyFromScreen($b.Location,"
          f"[System.Drawing.Point]::Empty,$b.Size);$m.Save((Join-Path (Get-Location) '{png}'))")
    run("powershell", "-NoProfile", "-Command", ps)
    return "(a picture only)"


def saw(name, *wanted):
    text = words(name)
    flat = re.sub(r"\s+", " ", text)
    print(f"        the screen says: {flat[:900]}", flush=True)
    if text.startswith("("):
        note(f"{name}: {text[:200]}")
        return None
    low = flat.lower()
    missing = [w for w in wanted if w.lower() not in low]
    return ok(f"the window shows {', '.join(wanted)}", not missing, f"missing: {', '.join(missing)}" if missing else "")


# ---- the sound

def pitch(samples, rate):
    """The loudest tone between 150 and 2,500 Hz, and how loud it all is."""
    n = min(len(samples), rate)  # a second of it
    s = samples[len(samples) // 2 - n // 2:][:n]
    if len(s) < 4096:
        return 0, 0
    loud = math.sqrt(sum(v * v for v in s) / len(s))
    best = (0, 0)
    for hz in range(150, 2501, 5):
        w = 2 * math.cos(2 * math.pi * hz / rate)
        a = b = 0.0
        for v in s[:8192]:
            a, b = v + w * a - b, a
        power = a * a + b * b - w * a * b
        best = max(best, (power, hz))
    return best[1], loud


def heard():
    """(Hz, loudness) of two seconds of what goes to the output, or None where it can't be listened to."""
    rate, raw = 24000, None
    if LINUX and shutil.which("parec"):
        p = subprocess.Popen(["parec", "-d", "try.monitor", "--format=s16le", f"--rate={rate}", "--channels=1", "--raw"], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        raw = p.stdout.read(rate * 2 * 2)
        p.kill()
    elif MAC and shutil.which("ffmpeg") and os.environ.get("LISTEN"):
        out = "heard.raw"
        if os.path.exists(out):
            os.remove(out)
        run("ffmpeg", "-hide_banner", "-loglevel", "error", "-f", "avfoundation", "-i", f":{os.environ['LISTEN']}", "-t", "2", "-ac", "1", "-ar", str(rate), "-f", "s16le", out, timeout=25)
        raw = open(out, "rb").read() if os.path.exists(out) else None
    if not raw or len(raw) < rate:
        return None
    a = array.array("h")
    a.frombytes(raw[: len(raw) // 2 * 2])
    return pitch(a, rate)


def until(what, seconds=20):
    end = time.time() + seconds
    while time.time() < end:
        got = what()
        if got:
            return got
        time.sleep(0.25)
    return None


def moves(seconds=2.0):
    """How many seconds the song went on in so many seconds of the clock."""
    a, t = api("player")["position_ms"], time.time()
    time.sleep(seconds)
    b = api("player")["position_ms"]
    return (b - a) / 1000 / (time.time() - t)


def main():
    at = sys.argv.index("--")
    music, name, flags, cmd = sys.argv[1], sys.argv[2], sys.argv[3:at], sys.argv[at + 1:]
    want = json.load(open(os.path.join(music, "songs.json")))  # title -> Hz
    log = f"{name}.log"
    print(f"\n==== {name}: {' '.join(cmd)}", flush=True)

    took = opened(cmd, log)
    if not ok("it opens, and its core answers", took is not None, f"{took:.1f} s" if took else ""):
        print(open(log, errors="replace").read()[-3000:])
        words(f"{name}-not-open")
        sys.exit(1)
    time.sleep(6)
    ok("one Stash runs", len(pids()) == 1, pids())
    exported = run(*(["curl", "-s", f"http://127.0.0.1:{port}/api/export"])).stdout
    m = re.search(r"Stash desktop ([0-9.]+)", exported[:4000] + exported[-4000:])
    note(f"it says it is version {m.group(1) if m else '?'}")

    before = api("counts")
    if "--upgraded" in flags:
        ok("the library from before the update is here", before["tracks"] == len(want) and before["liked"] == 1 and before["playlists"] >= 1, before)
    else:
        ok("a new library starts empty", before["tracks"] == 0, before)
        saw(f"{name}-first", "Stash" if MAC else "Home", "Search")
        api("scan", {"folder": os.path.abspath(music)})
        got = until(lambda: api("counts")["tracks"] == len(want) and api("counts"), 60)
        ok(f"it finds all {len(want)} songs in the folder", bool(got), got or api("scan"))

    page = api("tracks?offset=0&limit=100")
    rows = page if isinstance(page, list) else next(v for v in page.values() if isinstance(v, list))
    ids = {r["title"]: r["id"] for r in rows}
    ok("with their titles from the tags", set(ids) == set(want), sorted(set(want) ^ set(ids)) or "")

    outs = api("player/devices")
    note("sound outputs: " + ", ".join(d.get("description") or d["name"] for d in outs.get("devices", [])) if "devices" in outs else f"sound outputs: {outs}")
    if os.environ.get("OUTPUT"):
        mine = [d for d in outs.get("devices", []) if os.environ["OUTPUT"] in (d.get("description") or "")]
        if mine:
            api("player/device", {"name": mine[0]["name"]})
    first = next(iter(ids.values()))
    api("player/play", {"ids": [first]})
    state = until(lambda: (lambda s: s["status"] == "playing" and s["position_ms"] > 500 and s)(api("player")), 25)
    if not state:
        s = api("player")
        why = f"{s['status']}, {s.get('error')}, {s.get('reason')}"
        if WIN or os.environ.get("NO_SOUND"):
            note(f"nothing plays on this machine, which has no sound output: {why}")
        else:
            ok("a song plays", False, why)
    else:
        ok("a song plays", True)
        for title, hz in list(want.items())[:1 if "--short" in flags else None]:
            api("player/play", {"ids": [ids[title]]})
            s = until(lambda: (lambda s: s["status"] == "playing" and (s["track"] or {}).get("title") == title and s["position_ms"] > 300 and s)(api("player")), 20)
            if not s:
                ok(f"{title} plays", False, api("player").get("error"))
                continue
            pace, sound, sig = moves(), heard(), api("player").get("signal") or {}
            how = f"{sig.get('codec')}, {json.dumps(sig.get('decoded'))}, out by {sig.get('driver')}, {pace:.2f} s a second"
            right = 0.9 < pace < 1.1
            if sound:
                how += f", heard {sound[0]} Hz (it is {hz}), loudness {sound[1]:.0f}"
                # The song goes on playing: if a second or third listen to the same sound is right, it was the recording and not the app.
                for again in range(3):
                    if abs(sound[0] - hz) <= 10 or not (0.9 < moves(1.0) < 1.1):
                        break
                    sound = heard() or sound
                    how += f", heard again {sound[0]} Hz"
                right = right and abs(sound[0] - hz) <= 10 and sound[1] > 200
            ok(f"{title} plays", right, how)
        if not sound:
            note("nobody listened: this machine's output can't be recorded")

        api("player/pause", {"paused": True})
        time.sleep(0.6)
        still = moves(1.0)
        ok("pause holds the song", api("player")["status"] == "paused" and abs(still) < 0.02, f"{still:.2f}")
        api("player/pause", {"paused": False})
        api("player/seek", {"seconds": 20})
        time.sleep(1.0)
        ok("a jump inside a song", 20 <= api("player")["position_ms"] / 1000 < 24, api("player")["position_ms"])
        api("player/speed", {"speed": 1.5})
        time.sleep(0.6)
        pace = moves()
        ok("one and a half times the speed", 1.35 < pace < 1.65, f"{pace:.2f}")
        api("player/speed", {"speed": 1.0})
        api("player/eq", {"on": True, "bass": 6, "treble": -3})
        time.sleep(1)
        s = api("player")
        ok("the equalizer is in the way of the sound", bool((s.get("signal") or {}).get("equalized")) and s["status"] == "playing", (s.get("signal") or {}).get("equalized"))
        api("player/eq", {"on": False, "bass": 0, "treble": 0})
        # The end of one song into the next one, without a stop.
        two, names = list(ids.values())[:2], list(ids)[:2]
        for n in range(4):
            api("player/play", {"ids": two})
            # The first of the two itself, not the song before it that is still playing out.
            until(lambda: (lambda s: s["status"] == "playing" and (s["track"] or {}).get("title") == names[0] and 200 < s["position_ms"] < 5000)(api("player")))
            api("player/seek", {"seconds": api("player")["duration_ms"] / 1000 - 3})
            on = until(lambda: (lambda s: s["index"] == 1 and s["status"] == "playing" and s)(api("player")), 12)
            s = api("player")
            ok(f"the next song follows by itself ({n + 1})", bool(on), "" if on else f"{s['status']} {(s['track'] or {}).get('title')} at {s['position_ms']} of {s['duration_ms']}, {s.get('error')}")
        saw(f"{name}-playing", (api("player")["track"] or {}).get("title", "?").split()[0], "Stash" if MAC else "Home")

    if "--upgraded" not in flags:
        ok("a like is kept", "refused" not in api("tracks/like", {"id": first, "liked": True}))
        made = api("playlists", {"name": "Try"})
        put = api(f"playlists/{made.get('id')}/add", {"ids": list(ids.values())[:3]})
        ok("a playlist is made, with songs in it", "refused" not in put, json.dumps(put)[:120])

    if "--upgraded" in flags or "--keep" not in flags:
        words_, tube = "Daft Punk Get Lucky", None
        found = api("addons/search?" + urllib.parse.urlencode({"q": words_, "limit": 5}), timeout=90)
        groups = found if isinstance(found, list) else next((v for v in found.values() if isinstance(v, list)), []) if isinstance(found, dict) else []
        for g in groups:
            if g.get("tracks"):
                tube = (g["addon"]["id"], g["tracks"][0])
            note(f"search on {g.get('addon', {}).get('name')}: {len(g.get('tracks') or [])} songs, {g.get('error')}")
        if tube:
            api("player/play", {"addon": tube[0], "tracks": [tube[1]]})
            s = until(lambda: (lambda s: s["status"] == "playing" and s["position_ms"] > 1500 and s)(api("player")), 45)
            s = s or api("player")
            note(f"streaming from it: {s['status']}, {s.get('position_ms')} ms, {s.get('error')} (GitHub's machines are often refused by YouTube, so this proves nothing when it fails)")

    kept = api("counts")
    if LINUX or MAC:
        # A second start while it is open.
        subprocess.Popen(cmd, stdout=open(log, "a"), stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, start_new_session=True)
        time.sleep(8)
        ok("opening it twice leaves one Stash", len(pids()) == 1, pids())
    note(f"closing it: {closed()}")
    ok("nothing of it runs on", not pids(), pids())
    took = opened(cmd, log)
    ok("it opens again", took is not None, f"{took:.1f} s" if took else "")
    if took:
        time.sleep(4)
        now = api("counts")
        ok("with the same library", now == kept, now)
        note(f"closing it: {closed()}")
    said = [l for l in open(log, errors="replace").read().splitlines() if l.strip()]
    print(f"---- what it printed ({len(said)} lines)")
    print("\n".join(l[:300] for l in said[-25:]))
    print(f"==== {name}: {'all of it is so' if not bad else 'NOT SO: ' + '; '.join(bad)}")
    sys.exit(1 if bad else 0)


try:
    main()
except (OSError, KeyError, TypeError) as e:
    # Most likely it is gone: what it said last, and how it ended.
    print(f"NOT SO  it goes on running ({type(e).__name__}: {e}); running now: {pids()}; it ended with {started and started.poll()}")
    log = f"{sys.argv[2]}.log"
    print("---- what it printed\n" + "\n".join(l[:300] for l in open(log, errors="replace").read().splitlines()[-40:]))
    sys.exit(1)
