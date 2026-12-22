#!/usr/bin/env python3
"""Wallpaper Engine renderer comparison corpus (wallpiper phase 0).

Renders the same Workshop wallpapers with linux-wallpaperengine (lwe) and with
the real Wallpaper Engine through wallpiper, captures one frame of each, and
builds a static HTML report that puts them beside the author's preview.

Subcommands (run in order):

  select   scan the Workshop content dir and pick a stratified corpus
  convert  convert every corpus item to a Mural wallpaper (src-tauri's
           we_convert binary, the app's own converter)
  run      render every corpus item with lwe, Mural (mural-runtime / mpv)
           and wallpiper
           (must run inside a Wayland session wallpiper has a portal for;
           intended for a headless sway such as a Ward private display)
  report   compute image metrics and write <out>/report/index.html

Everything goes under --out (default /tmp/we-corpus). Requires Pillow, grim,
ffmpeg (preview frame extraction), linux-wallpaperengine and a wallpiper
build (--wallpiper-dir, or wallpiperd/wallpiperctl on PATH).
"""

from __future__ import annotations

from collections import Counter
import argparse
import hashlib
import html
import json
import os
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

STEAM = Path.home() / ".local/share/Steam"
WORKSHOP = STEAM / "steamapps/workshop/content/431960"
MATURE = {"mature", "questionable"}
# Lines in lwe output that indicate a degraded render.
LWE_WARN_KEYS = (
    "error", "failed", "not supported", "unsupported", "cannot", "unknown",
    "missing", "not implemented", "exception",
)
LWE_IGNORE = (
    "glew", "pulseaudio", "audio is disabled", "xdg_session_type", "[ao/", "alsoft",
    "pipewire", "alsa",
)


# --------------------------------------------------------------------- select

def load_project(item: Path) -> dict | None:
    try:
        return json.loads((item / "project.json").read_text(encoding="utf-8-sig"))
    except (OSError, ValueError):
        return None


def describe(item: Path, proj: dict) -> dict:
    general = proj.get("general") or {}
    props = general.get("properties") or {}
    tags = [str(t) for t in proj.get("tags") or []]
    size = sum(f.stat().st_size for f in item.rglob("*") if f.is_file())
    return {
        "id": item.name,
        "title": str(proj.get("title", item.name)),
        "type": str(proj.get("type", "unknown")).lower(),
        "file": proj.get("file"),
        "rating": proj.get("contentrating", ""),
        "tags": tags,
        "properties": len(props),
        "audio_reactive": bool(general.get("supportsaudioprocessing")),
        "bytes": size,
    }


def is_mature(d: dict) -> bool:
    return str(d["rating"]).lower() in MATURE or any(t.lower() in MATURE for t in d["tags"])


def cmd_select(a) -> None:
    items = []
    for item in sorted(Path(a.workshop).iterdir()):
        proj = load_project(item) if item.is_dir() else None
        if proj is None:
            continue
        d = describe(item, proj)
        if a.include_mature or not is_mature(d):
            items.append(d)
    # Stable pseudo-random order, so a given library always yields the same corpus.
    items.sort(key=lambda d: hashlib.sha1((a.seed + d["id"]).encode()).hexdigest())

    quota = {"scene": a.scene, "video": a.video, "web": a.web, "application": a.other}
    chosen, counts = [], {k: 0 for k in quota}
    # Guarantee coverage of the risky features before filling by type.
    for pred in (lambda d: d["audio_reactive"], lambda d: d["properties"] >= 10):
        for d in items:
            t = d["type"] if d["type"] in quota else "application"
            if pred(d) and d not in chosen and counts[t] < quota[t]:
                chosen.append(d); counts[t] += 1
                break
    for d in items:
        t = d["type"] if d["type"] in quota else "application"
        if d not in chosen and counts[t] < quota[t]:
            chosen.append(d); counts[t] += 1

    out = Path(a.out); out.mkdir(parents=True, exist_ok=True)
    (out / "corpus.json").write_text(json.dumps(chosen, indent=1))
    print(f"{len(items)} eligible items; chose {len(chosen)}: {counts}")
    print(f"wrote {out / 'corpus.json'}")


# ------------------------------------------------------------------------ run

def session_env() -> dict:
    env = dict(os.environ)
    env.setdefault("XDG_SESSION_TYPE", "wayland")
    rt = Path(env.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}"))
    if "SWAYSOCK" not in env:
        socks = sorted(rt.glob("sway-ipc.*.sock"))
        if socks:
            env["SWAYSOCK"] = str(socks[0])
            env.setdefault("XDG_CURRENT_DESKTOP", "sway")
    # Captures and wallpapers belong on a private sway display. Without one this
    # environment is the operator's own session, so refuse rather than draw a
    # wallpaper on their desktop and screenshot it.
    if "SWAYSOCK" not in env or not Path(env["SWAYSOCK"]).exists():
        raise SystemExit("we_corpus: no private sway display (run inside run-in-display.sh or set "
                         "XDG_RUNTIME_DIR to the display's runtime dir); refusing to use this session")
    return env


def first_output(env: dict) -> str:
    try:
        outs = json.loads(subprocess.run(["swaymsg", "-t", "get_outputs", "-r"], env=env,
                                         capture_output=True, text=True, timeout=10).stdout)
        return outs[0]["name"]
    except Exception:
        return "HEADLESS-1"


def park_cursor(env: dict) -> None:
    """Put the pointer at the output centre for Wallpaper Engine, which reads it
    directly. Parallax scenes follow the cursor, so an unparked pointer makes
    references depend on wherever it was left. Mural's background surface gets
    no pointer events and assumes this same centred cursor (scene harness):
    matched, 1819732462 scores 0.95; mismatched 0.47-0.69."""
    try:
        o = json.loads(subprocess.run(["swaymsg", "-t", "get_outputs", "-r"], env=env,
                                      capture_output=True, text=True, timeout=10).stdout)[0]
        r = o["rect"]
        cx, cy = r["x"] + r["width"] // 2, r["y"] + r["height"] // 2
        subprocess.run(["swaymsg", "seat", "-", "cursor", "set", str(cx), str(cy)],
                       env=env, capture_output=True, timeout=10)
    except Exception:
        pass


def output_centre(env: dict) -> tuple[int, int] | None:
    try:
        o = json.loads(subprocess.run(["swaymsg", "-t", "get_outputs", "-r"], env=env,
                                      capture_output=True, text=True, timeout=10).stdout)[0]
        r = o["rect"]
        return r["x"] + r["width"] // 2, r["y"] + r["height"] // 2
    except Exception:
        return None


def rss_kb(pid: int) -> int:
    try:
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith("VmRSS:"):
                return int(line.split()[1])
    except OSError:
        pass
    return 0


def run_lwe(d: dict, out: Path, output: str, env: dict, timeout: float,
            preload: str | None = None) -> dict:
    png = out / f"{d['id']}-lwe.png"
    log = out / f"{d['id']}-lwe.log"
    png.unlink(missing_ok=True)
    cmd = ["linux-wallpaperengine", "--screen-root", output, "--silent", "--fps", "30",
           str(WORKSHOP / d["id"])]
    if preload:
        # lwe's bundled CEF aborts with "close symbol missing" unless libcef
        # is first in the symbol lookup order (web wallpapers only).
        env = {**env, "LD_PRELOAD": preload}
    # Grab the screen after a fixed settle time, the same way the wallpiper
    # pass does (lwe's own --screenshot fires before web pages have loaded).
    settle = 15 if d["type"] == "web" else 8
    t0 = time.monotonic()
    with open(log, "w") as lf:
        p = subprocess.Popen(cmd, stdout=lf, stderr=subprocess.STDOUT, env=env,
                             start_new_session=True)
        peak, exit_code = 0, None
        while time.monotonic() - t0 < min(settle, timeout):
            peak = max(peak, rss_kb(p.pid))
            if p.poll() is not None:
                exit_code = p.returncode
                break
            time.sleep(0.5)
        if exit_code is None:
            subprocess.run(["grim", str(png)], env=env, capture_output=True, timeout=30)
        secs = time.monotonic() - t0
        if p.poll() is None:
            os.killpg(p.pid, signal.SIGTERM)
            try:
                p.wait(5)
            except subprocess.TimeoutExpired:
                os.killpg(p.pid, signal.SIGKILL)
    text = log.read_text(errors="replace")
    warnings = sorted({ln.strip()[:200] for ln in text.splitlines()
                       if any(k in ln.lower() for k in LWE_WARN_KEYS)
                       and not any(k in ln.lower() for k in LWE_IGNORE)})
    return {
        "png": png.name if png.exists() else None,
        "exit": exit_code, "secs": round(secs, 1), "peak_rss_mb": peak // 1024,
        "timed_out": False,
        "warnings": warnings[:20], "warning_count": len(warnings),
    }


def wp_env(env: dict, wp_dir: Path | None) -> dict:
    env = dict(env)
    env.setdefault("WALLPIPER_TRAY_OPTS", "notray")
    if "SWAYSOCK" in env:
        env.setdefault("WALLPIPER_PORTAL", "sway")
    if wp_dir:
        env["PATH"] = f"{wp_dir}:{env.get('PATH', '')}"
    return env


WE_CONFIG = Path.home() / ".local/share/Steam/steamapps/common/wallpaper_engine/config.json"


class Wallpiperd:
    """One wallpiperd (plus its portal, Proton and Wallpaper Engine). Every
    wallpiperctl call gets the daemon's exact environment: a different
    WALLPIPER_* env resolves a different Proton and fails."""

    def __init__(self, out: Path, env: dict):
        self.out, self.env, self.proc, self.starts = out, env, None, 0
        self.mute_hung = False
        # Wallpaper Engine saves the current wallpaper to its config on every
        # set, so one that crashes it is reloaded, and crashes it again, on
        # each restart (run 10: 40 starts, 40 crashes). Even a saved wallpaper
        # that renders can wedge it: with 2688873830 (Backstreet Lofi) saved,
        # 2.8.49 animates it but never answers another `-control` command.
        # So every start boots with no saved wallpaper, and stop() puts the
        # config this run began with back.
        root = env.get("WALLPIPER_STEAM_ROOT")
        self.we_config = (Path(root) / "steamapps/common/wallpaper_engine/config.json"
                          if root else WE_CONFIG)
        self.we_config_start = (self.we_config.read_bytes()
                                if self.we_config.exists() else None)

    def boot_config(self) -> bytes | None:
        if self.we_config_start is None:
            return None
        config = json.loads(self.we_config_start, strict=False)
        for user in config.values():
            wallpapers = (user.get("general", {}).get("wallpaperconfig", {})
                          if isinstance(user, dict) else {})
            if "selectedwallpapers" in wallpapers:
                wallpapers["selectedwallpapers"] = {}
        return json.dumps(config, indent=2).encode()

    def start(self) -> float:
        boot = self.boot_config()
        if boot is not None:
            self.we_config.write_bytes(boot)
        self.starts += 1
        log = self.out / f"wallpiperd-{self.starts}.log"
        self.log = open(log, "w")
        # WE reads the cursor through the portal, not the compositor's pointer;
        # the sway portal reports none unless pinned, leaving WE with whatever
        # Xwayland last had (a bottom-right cursor skewed parallax references:
        # 2862403717 scored .51 centred vs .997 with Mural's cursor there).
        env = dict(self.env)
        centre = output_centre(env)
        if centre and "WALLPIPER_CURSOR_FIXED" not in env:
            env["WALLPIPER_CURSOR_FIXED"] = f"{centre[0]} {centre[1]}"
        self.proc = subprocess.Popen(["wallpiperd"], stdout=self.log, stderr=subprocess.STDOUT,
                                     env=env, start_new_session=True)
        t0 = time.monotonic()
        while time.monotonic() - t0 < 120:
            if "tracking new renderer" in log.read_text(errors="replace"):
                break
            if self.proc.poll() is not None:
                raise RuntimeError(f"wallpiperd exited with {self.proc.returncode}")
            time.sleep(1)
        else:
            raise RuntimeError("wallpiperd did not start Wallpaper Engine within 120 s")
        secs = round(time.monotonic() - t0, 1)
        time.sleep(10)
        # Muting only silences captures; `wallpaper64.exe -control mute` can
        # hang indefinitely. Never let it block the run: short timeout, then
        # kill just the stuck control process.
        try:
            self.ctl("mute", timeout=15)
        except subprocess.TimeoutExpired:
            self.mute_hung = True
            subprocess.run(["pkill", "-f", "wallpaper64.exe -control mute"],
                           env=self.env, capture_output=True)
        return secs

    def stop(self) -> None:
        if self.proc and self.proc.poll() is None:
            os.killpg(self.proc.pid, signal.SIGTERM)
            try:
                self.proc.wait(15)
            except subprocess.TimeoutExpired:
                os.killpg(self.proc.pid, signal.SIGKILL)
            self.log.close()
        time.sleep(3)
        if self.we_config_start is not None:
            self.we_config.write_bytes(self.we_config_start)

    def ctl(self, *args: str, timeout: float = 90) -> subprocess.CompletedProcess:
        return subprocess.run(["wallpiperctl", *args], env=self.env, capture_output=True,
                              text=True, timeout=timeout)

    def grab(self, png: Path) -> bool:
        """The frame actually on screen. grim (screencopy) when available:
        `wallpiperctl capture` returns some frames vertically flipped."""
        png.unlink(missing_ok=True)
        if shutil.which("grim", path=self.env.get("PATH")):
            subprocess.run(["grim", str(png)], env=self.env, capture_output=True, timeout=30)
        else:
            self.ctl("capture", "0", str(png), timeout=30)
        return png.exists()


BURST_INTERVAL = 1.0


def grab_burst(grab, out: Path, stem: str, n: int) -> list[str]:
    """Grab n more frames, BURST_INTERVAL apart, as <stem>-b<k>.png. Animated
    wallpapers and video are scored on the best-matching pair of frames, since
    one frame per renderer mostly measures where each one's clock was."""
    names = []
    for k in range(n):
        time.sleep(BURST_INTERVAL)
        png = out / f"{stem}-b{k}.png"
        png.unlink(missing_ok=True)
        grab(png)
        if png.exists():
            names.append(png.name)
    return names


def burst_frames(out: Path, stem: str) -> list[Path]:
    """The primary frame plus any burst frames on disk for it."""
    primary = out / f"{stem}.png"
    return ([primary] if primary.exists() else []) + sorted(out.glob(f"{stem}-b*.png"))


def best_pair(a: list[Path], b: list[Path]) -> float | None:
    """Highest similarity over every pair of frames from a and b."""
    scores = [similarity(x, y)[0] for x in a for y in b]
    return max(scores) if scores else None


def set_and_wait(wp: Wallpiperd, wid: str, out: Path, settle: float) -> dict:
    """Set a wallpaper and wait until the screen changes from what was shown
    before. Returns the set exit code, how long the switch took, and whether
    it happened at all."""
    before, probe = out / "_before.png", out / "_probe.png"
    have_before = wp.grab(before)
    t0 = time.monotonic()
    try:
        # The item's directory rather than its id: wallpiperctl resolves a
        # bare id against Steam's own workshop folder, and a corpus may live
        # elsewhere (`--workshop`).
        s = wp.ctl("set", str(WORKSHOP / wid))
    except subprocess.TimeoutExpired:
        # Wallpaper Engine died or wedged; report it as not switched so the
        # caller restarts the daemon instead of abandoning the whole run.
        subprocess.run(["pkill", "-f", "wallpaper64.exe -control"], capture_output=True)
        return {"set_exit": None, "switched": False, "switch_secs": None,
                "error": "wallpiperctl set timed out"}
    switched = False
    while time.monotonic() - t0 < 30:
        time.sleep(2)
        if have_before and wp.grab(probe) and similarity(before, probe)[0] < 0.97:
            switched = True
            break
    secs = round(time.monotonic() - t0, 1)
    park_cursor(wp.env)
    time.sleep(settle)
    return {"set_exit": s.returncode, "switched": switched, "switch_secs": secs if switched else None,
            "error": s.stderr.strip()[-300:] or None}


def run_wallpiper(corpus: list[dict], out: Path, env: dict, settle: float, burst: int = 0) -> dict:
    """Set + grab every item on one daemon. If the screen does not change
    after a set (observed: Wallpaper Engine ignores sets after some video
    wallpapers), restart the daemon once and retry, and record that."""
    results = {}
    wp = Wallpiperd(out, env)
    try:
        results["_startup_secs"] = wp.start()
        prev_png = None
        for d in corpus:
            png = out / f"{d['id']}-wp.png"
            r = set_and_wait(wp, d["id"], out, settle)
            if not r["switched"]:
                wp.stop(); wp.start()
                r2 = set_and_wait(wp, d["id"], out, settle)
                r = {**r2, "restarted": True, "first_try": r}
            r["png"] = png.name if wp.grab(png) else None
            # A detected change can be a transition that ends on the previous
            # wallpaper (run b1: 1244395764's frame was 1282988865's). Record
            # how alike consecutive captures are so scoring can tell.
            if r["png"] and prev_png is not None and prev_png.exists():
                r["prev_sim"] = similarity(png, prev_png)[0]
            prev_png = png if r["png"] else prev_png
            if burst and r["png"]:
                r["burst"] = grab_burst(wp.grab, out, f"{d['id']}-wp", burst)
            results[d["id"]] = r
            print(f"  wp {d['id']}: set={r['set_exit']} switched={r['switched']} "
                  f"restarted={r.get('restarted', False)} png={'ok' if r['png'] else 'none'}",
                  flush=True)
        results["_daemon_starts"] = wp.starts
    finally:
        wp.stop()
        for f in ("_before.png", "_probe.png"):
            (out / f).unlink(missing_ok=True)
    return results


# -------------------------------------------------------------------- convert

def cmd_convert(a) -> None:
    out = Path(a.out)
    corpus = json.loads((out / "corpus.json").read_text())
    exe = a.we_convert or shutil.which("we_convert")
    if not exe:
        sys.exit("we_convert not found: build it with `cargo build --release --bin we_convert` "
                 "in src-tauri and pass --we-convert")
    # The converter never overwrites (it adds -2, -3, ... suffixes), so start
    # clean: repeated runs otherwise pile up a full copy of every wallpaper.
    shutil.rmtree(out / "mural-out", ignore_errors=True)
    p = subprocess.run([exe, str(out / "mural-out"), *[str(WORKSHOP / d["id"]) for d in corpus]],
                       capture_output=True, text=True, timeout=3600)
    conv = {}
    for line in p.stdout.splitlines():
        rec = json.loads(line)
        conv[Path(rec["source"]).name] = rec
    (out / "convert.json").write_text(json.dumps(conv, indent=1))
    ok = sum(r["ok"] for r in conv.values())
    print(f"converted {ok}/{len(conv)}; wrote {out / 'convert.json'}")


def cmd_defaults(a) -> None:
    """Check Mural's automatic engine choice against the corpus verdicts.

    A converted scene plays natively unless its conversion was rated major
    (mural.json source.fidelity); then the Wallpaper Engine original plays.
    Crosses that default with each item's latest Mural-vs-WE verdict from the
    given results.json files (later files win) and lists the two costly
    cases: a native default that diverges, and a fallback that was not needed.
    """
    out = Path(a.out)
    conv = json.loads((out / "convert.json").read_text())
    verdict = {}
    for f in a.results:
        for wid, v in json.loads(Path(f).read_text(), strict=False).items():
            if isinstance(v, dict) and v.get("mural_verdict"):
                verdict[wid] = (v["mural_verdict"], v.get("mural_vs_wp_best"))
    rows = []
    for wid, rec in sorted(conv.items()):
        if not rec.get("ok"):
            fid, level = None, "failed"
        else:
            try:
                fid = json.loads((Path(rec["path"]) / "mural.json").read_text())["source"].get("fidelity")
            except (OSError, KeyError, ValueError):
                fid = None
            level = (fid or {}).get("level", "unrated")
        default = "native" if level in ("faithful", "minor", "unrated") else "original"
        v, score = verdict.get(wid, ("no-result", None))
        rows.append({"id": wid, "fidelity": level, "default": default, "verdict": v, "score": score,
                     "problems": (fid or {}).get("problems", [])[:3]})
    tally = Counter((r["default"], r["verdict"]) for r in rows)
    for (d, v), n in sorted(tally.items()):
        print(f"{n:4}  default {d:8}  {v}")
    risky = [r for r in rows if r["default"] == "native" and r["verdict"] == "mural-diverges"]
    lost = [r for r in rows if r["default"] == "original" and r["verdict"] == "mural-match"]
    print(f"\nnative default but diverges ({len(risky)}):")
    for r in risky:
        print(f"  {r['id']}  {r['fidelity']:8} ncc {r['score']}")
    print(f"\nfalls back although it matches ({len(lost)}):")
    for r in lost:
        print(f"  {r['id']}  {r['problems'][:1]}")
    (out / "defaults.json").write_text(json.dumps(rows, indent=1))
    print(f"\nwrote {out / 'defaults.json'}")


def run_mural(d: dict, conv: dict, out: Path, env: dict, runtime: str, timeout: float,
              burst: int = 0) -> dict:
    """Show a converted wallpaper the way Mural does (mural-runtime for
    scene/web/shader, mpv for video) and grab the screen after a settle time.

    A runtime that is still alive at the capture but never mapped any memory
    or printed a line never started (a 185 MB debug binary paging in from a
    busy disk); its frames are black and say nothing about the wallpaper, so
    that attempt is repeated once."""
    r = _run_mural_once(d, conv, out, env, runtime, timeout, burst)
    if r.get("not_started"):
        r = _run_mural_once(d, conv, out, env, runtime, timeout, burst)
        r["retried"] = True
    return r


def ref_clock_tz(ref_png: Path, ref_tz: str | None) -> str | None:
    """A TZ under which the wall clock now reads the reference's capture time
    of day, to the hour: SceneScript's engine.timeOfDay picks day or night
    layers (2164591875), so a render made at another hour shows another scene.
    The capture time is the reference PNG's mtime (keep it when copying), read
    in the zone of the machine WE ran on. Etc/GMT names, since ICU (WebKit's
    Date) ignores POSIX offsets it cannot parse."""
    if not ref_tz or not ref_png.exists():
        return None
    from datetime import datetime, timezone
    from zoneinfo import ZoneInfo
    ref = datetime.fromtimestamp(ref_png.stat().st_mtime, ZoneInfo(ref_tz))
    now = datetime.now(timezone.utc)
    ref_h = ref.hour + ref.minute / 60
    now_h = now.hour + now.minute / 60
    # Local hour = UTC hour + east; Etc/GMT-N is N hours east of UTC.
    east = round((ref_h - now_h + 12) % 24 - 12)
    east = max(-12, min(14, east))
    return "Etc/GMT" if east == 0 else f"Etc/GMT{'-' if east > 0 else '+'}{abs(east)}"


def _run_mural_once(d: dict, conv: dict, out: Path, env: dict, runtime: str, timeout: float,
                    burst: int) -> dict:
    png = out / f"{d['id']}-mural.png"
    log = out / f"{d['id']}-mural.log"
    png.unlink(missing_ok=True)
    if not conv.get("ok"):
        return {"png": None, "error": conv.get("error", "not converted")}
    if conv["type"] == "video":
        cmd = ["mpv", "--fs", "--no-border", "--no-osc", "--mute=yes", "--loop-file=inf",
               "--panscan=1.0", conv["entry"]]
    else:
        cmd = [runtime, conv["path"]]
    settle = min(15 if conv["type"] == "web" else 10, timeout)
    # Print the page console (shader compile errors) into the log.
    # Capture from a source that does not exist, i.e. silence, unless one is
    # given: the default sink's monitor carries whatever the host is playing,
    # which drove 3619370125's visualiser in one run and not the next.
    env = {"MURAL_AUDIO_SOURCE": "we-corpus-silence", **env, "MURAL_RUNTIME_CONSOLE": "1"}
    tz = ref_clock_tz(out / f"{d['id']}-wp.png", env.get("WE_CORPUS_REF_TZ"))
    if tz:
        env["TZ"] = tz
    t0 = time.monotonic()
    with open(log, "w") as lf:
        p = subprocess.Popen(cmd, stdout=lf, stderr=subprocess.STDOUT, env=env,
                             start_new_session=True)
        peak, exit_code, parked = 0, None, False
        while time.monotonic() - t0 < settle:
            peak = max(peak, rss_kb(p.pid))
            if not parked and time.monotonic() - t0 > 3:
                park_cursor(env)  # once the surface exists, so it gets the motion
                parked = True
            if p.poll() is not None:
                exit_code = p.returncode
                break
            time.sleep(0.5)
        if exit_code is None:
            grim = lambda f: subprocess.run(["grim", str(f)], env=env, capture_output=True, timeout=30)
            grim(png)
            if burst:
                for old in out.glob(f"{d['id']}-mural-b*.png"):
                    old.unlink()
                grab_burst(grim, out, f"{d['id']}-mural", burst)
            os.killpg(p.pid, signal.SIGTERM)
            try:
                p.wait(5)
            except subprocess.TimeoutExpired:
                os.killpg(p.pid, signal.SIGKILL)
    time.sleep(1)  # let the layer surface go before the next item
    not_started = exit_code is None and peak == 0 and log.stat().st_size == 0
    return {"png": png.name if png.exists() else None, "exit": exit_code,
            "not_started": not_started,
            "renderer": "mpv" if conv["type"] == "video" else "mural-runtime",
            "compile_errors": shader_errors(log),
            "peak_rss_mb": peak // 1024, "warnings": conv.get("warnings", [])}


def shader_errors(log: Path) -> list[dict]:
    """Shader compile failures from a mural-runtime console log: the compiler
    messages plus the source lines they point at."""
    import re
    text = log.read_text(errors="replace") if log.exists() else ""
    out, seen = [], set()
    for b in text.split("CONSOLE ERROR [mural/scene] compile error:")[1:]:
        if "\n---\n" not in b:
            continue
        msgs, src = b.split("\n---\n", 1)
        src = re.split(r"\n\S+:\d+:\d+: CONSOLE ", src)[0].split("\n")
        errs = [l.strip()[:200] for l in msgs.splitlines() if l.startswith("ERROR:")]
        if not errs or tuple(errs) in seen:
            continue
        seen.add(tuple(errs))
        nums = sorted({int(m.group(1)) for e in errs for m in [re.match(r"ERROR: 0:(\d+):", e)] if m})
        out.append({"errors": errs[:4],
                    "source": [src[n - 1].strip()[:200] for n in nums[:3] if 0 < n <= len(src)]})
    return out


def cmd_run(a) -> None:
    out = Path(a.out)
    corpus = json.loads((out / "corpus.json").read_text())
    if a.only_type:
        corpus = [d for d in corpus if d["type"] == a.only_type]
    if a.limit:
        corpus = corpus[: a.limit]
    env = session_env()
    if a.ref_tz:
        env["WE_CORPUS_REF_TZ"] = a.ref_tz
    output = first_output(env)
    results_path = out / "results.json"
    results = json.loads(results_path.read_text()) if results_path.exists() else {}
    if not a.skip_lwe:
        if not shutil.which("linux-wallpaperengine", path=env.get("PATH")):
            sys.exit("linux-wallpaperengine not found")
        for d in corpus:
            r = run_lwe(d, out, output, env, a.timeout,
                        a.lwe_preload if d["type"] == "web" else None)
            r["preload"] = bool(a.lwe_preload and d["type"] == "web")
            results.setdefault(d["id"], {})["lwe"] = r
            print(f"  lwe {d['id']} {d['type']}: png={'ok' if r['png'] else 'none'} "
                  f"exit={r['exit']} warn={r['warning_count']} {r['secs']}s", flush=True)
            results_path.write_text(json.dumps(results, indent=1))
    if not a.skip_mural and (out / "convert.json").exists():
        conv = json.loads((out / "convert.json").read_text())
        runtime = a.mural_runtime or shutil.which("mural-runtime", path=env.get("PATH")) or "mural-runtime"
        for d in corpus:
            if a.resume and (results.get(d["id"]) or {}).get("mural", {}).get("png"):
                continue
            r = run_mural(d, conv.get(d["id"], {}), out, env, runtime, a.timeout, a.burst)
            results.setdefault(d["id"], {})["mural"] = r
            print(f"  mural {d['id']} {d['type']}: png={'ok' if r['png'] else 'none'} "
                  f"exit={r.get('exit')} {r.get('error', '')}", flush=True)
            results_path.write_text(json.dumps(results, indent=1))
    if not a.skip_wallpiper:
        wenv = wp_env(env, Path(a.wallpiper_dir) if a.wallpiper_dir else None)
        try:
            wp = run_wallpiper(corpus, out, wenv, a.settle, a.burst)
        except Exception as e:  # recorded, so a partial run still reports
            wp = {"_error": str(e)}
            print(f"wallpiper run failed: {e}", flush=True)
        for k, v in wp.items():
            if k.startswith("_"):
                results[k] = v
            else:
                results.setdefault(k, {})["wp"] = v
    results["_output"] = output
    results_path.write_text(json.dumps(results, indent=1))
    print(f"wrote {results_path}")


# --------------------------------------------------------------------- report

def gray_small(path: Path, size=(64, 40)):
    from PIL import Image
    with Image.open(path) as im:
        return im.convert("L").resize(size)


def stats(path: Path) -> dict:
    from PIL import Image, ImageStat
    with Image.open(path) as im:
        g = im.convert("L").resize((320, 200))
        st = ImageStat.Stat(g)
        hist = g.histogram()
        dark = sum(hist[:12]) / (320 * 200)
        small = im.convert("RGB").resize((160, 100))
        colors = len(set(getattr(small, "get_flattened_data", small.getdata)()))
    return {"mean": round(st.mean[0], 1), "stddev": round(st.stddev[0], 1),
            "dark_frac": round(dark, 3), "colors": colors}


def similarity(a: Path, b: Path) -> tuple[float, bool]:
    """Normalised cross-correlation of 64x40 grayscale thumbnails, 1 = same.
    Also tries b flipped vertically; returns (score, flipped)."""
    from PIL import ImageOps

    def ncc(x, y) -> float:
        flat = lambda im: list(getattr(im, "get_flattened_data", im.getdata)())
        xs, ys = flat(x), flat(y)
        mx, my = sum(xs) / len(xs), sum(ys) / len(ys)
        num = sum((p - mx) * (q - my) for p, q in zip(xs, ys))
        den = (sum((p - mx) ** 2 for p in xs) * sum((q - my) ** 2 for q in ys)) ** 0.5
        return num / den if den else 0.0

    ga, gb = gray_small(a), gray_small(b)
    s, sf = ncc(ga, gb), ncc(ga, ImageOps.flip(gb))
    return (round(sf, 3), True) if sf > s else (round(s, 3), False)


def preview_frame(d: dict, out: Path) -> Path | None:
    item = WORKSHOP / d["id"]
    for name in ("preview.jpg", "preview.png", "preview.gif", "preview.webp"):
        src = item / name
        if src.exists():
            dst = out / f"{d['id']}-preview.png"
            if not dst.exists():
                subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-i", str(src),
                                "-frames:v", "1", str(dst)], timeout=30)
            return dst if dst.exists() else None
    return None


def verdict(r: dict) -> tuple[str, str]:
    lwe, wp = r.get("lwe") or {}, r.get("wp") or {}
    # A lwe that exits before the settle time produced no wallpaper.
    ls, ws = r.get("lwe_stats"), r.get("wp_stats")
    if not lwe.get("png"):
        return "lwe-fail", "lwe produced no frame" + (" (timed out)" if lwe.get("timed_out") else
                                                      f" (exit {lwe.get('exit')})")
    if not wp.get("png"):
        return "wp-fail", "wallpiper produced no frame"
    if ls and (ls["colors"] < 8 or ls["stddev"] < 2) and not (ws["colors"] < 8 or ws["stddev"] < 2):
        return "lwe-blank", "lwe frame is blank/flat, wallpiper's is not"
    sim = r.get("lwe_vs_wp")
    if sim is not None and sim < 0.5:
        return "diverges", f"lwe and wallpiper frames differ (ncc {sim})"
    return "match", f"similar frames (ncc {sim})"


def mural_verdict(r: dict) -> tuple[str, str]:
    m, ws, ms = r.get("mural") or {}, r.get("wp_stats"), r.get("mural_stats")
    if not m:
        return "not-run", "Mural pass not run"
    if m.get("error"):
        return "conv-fail", "conversion failed: " + m["error"][:160]
    if not m.get("png"):
        return "mural-fail", f"no frame ({m.get('renderer')} exited {m.get('exit')})"
    if not ws:
        return "no-reference", "no Wallpaper Engine frame to compare with"
    if not (r.get("wp") or {}).get("switched", True):
        # The screen never changed after the set, even after a restart: the
        # frame may be the previous wallpaper (run 8: 860771710's WE frame was
        # pixel-identical to 1224682475's). Do not score against it.
        return "no-reference", "Wallpaper Engine switch to this item was not confirmed"
    sim0 = r.get("mural_vs_wp_best", r.get("mural_vs_wp"))
    prev_sim = (r.get("wp") or {}).get("prev_sim")
    if prev_sim is not None and prev_sim > 0.85 and (sim0 is None or sim0 < 0.5):
        return "no-reference", f"Wallpaper Engine's frame matches the previous wallpaper's ({prev_sim})"
    flat = lambda st: st["colors"] < 8 or st["stddev"] < 2
    if flat(ms) and not flat(ws):
        return "mural-blank", "Mural frame is blank/flat, Wallpaper Engine's is not"
    if flat(ms) and flat(ws):
        # NCC of two near-uniform frames is noise (a black starfield scored
        # 0.21, a flat grey 0.16); compare their brightness instead.
        d = abs(ms["mean"] - ws["mean"])
        if d <= 8:
            return "mural-match", f"both frames flat, mean {ms['mean']} vs {ws['mean']}"
        return "mural-diverges", f"both frames flat but brightness differs ({ms['mean']} vs {ws['mean']})"
    self_min = r.get("mural_self_min")
    if (self_min is not None and self_min < 0.2 and ms["dark_frac"] > 0.95 and ws["dark_frac"] > 0.95
            and abs(ms["mean"] - ws["mean"]) <= 8):
        # A sparse random field (1178515888's starfield): Mural's own frames
        # 1 s apart do not correlate, so no cross-renderer pair can either.
        return "mural-match", (f"sparse stochastic frames (Mural self-min {self_min}); "
                               f"dark {ms['dark_frac']} vs {ws['dark_frac']}, mean {ms['mean']} vs {ws['mean']}")
    sim = r.get("mural_vs_wp_best", r.get("mural_vs_wp"))
    how = (f"best pair ncc {sim}, single {r.get('mural_vs_wp')}, Mural self-min {r.get('mural_self_min')}"
           if "mural_vs_wp_best" in r else f"ncc {sim}")
    if sim is not None and sim < 0.5:
        return "mural-diverges", f"Mural and Wallpaper Engine frames differ ({how})"
    return "mural-match", f"similar to Wallpaper Engine ({how})"


def cmd_report(a) -> None:
    from PIL import Image
    out = Path(a.out)
    corpus = json.loads((out / "corpus.json").read_text())
    results = json.loads((out / "results.json").read_text())
    rep = out / "report"; (rep / "img").mkdir(parents=True, exist_ok=True)

    def thumb(src: Path | None, name: str) -> str | None:
        if not src or not src.exists():
            return None
        with Image.open(src) as im:
            im = im.convert("RGB"); im.thumbnail((480, 300))
            if a.inline:  # one self-contained file (Ward labs cap files at 4 MiB)
                import base64, io
                im.thumbnail((360, 225))
                buf = io.BytesIO(); im.save(buf, "JPEG", quality=72)
                return "data:image/jpeg;base64," + base64.b64encode(buf.getvalue()).decode()
            im.save(rep / "img" / name, quality=82)
        return f"img/{name}"

    rows, tally, mtally = [], {}, {}
    for d in corpus:
        r = results.get(d["id"], {})
        lwe_png = out / r["lwe"]["png"] if (r.get("lwe") or {}).get("png") else None
        wp_png = out / r["wp"]["png"] if (r.get("wp") or {}).get("png") else None
        if lwe_png: r["lwe_stats"] = stats(lwe_png)
        if wp_png: r["wp_stats"] = stats(wp_png)
        if lwe_png and wp_png:
            r["lwe_vs_wp"], r["wp_flipped_vs_lwe"] = similarity(lwe_png, wp_png)
        mural_png = out / r["mural"]["png"] if (r.get("mural") or {}).get("png") else None
        if mural_png: r["mural_stats"] = stats(mural_png)
        if mural_png and wp_png:
            r["mural_vs_wp"], _ = similarity(mural_png, wp_png)
            mb, wb = burst_frames(out, f"{d['id']}-mural"), burst_frames(out, f"{d['id']}-wp")
            if len(mb) > 1 or len(wb) > 1:
                r["mural_vs_wp_best"] = best_pair(mb, wb)
                # How much Mural moves between its own frames: low = heavily animated.
                self_scores = [similarity(mb[0], x)[0] for x in mb[1:]]
                r["mural_self_min"] = min(self_scores) if self_scores else None
        r["mural_verdict"], r["mural_why"] = mural_verdict(r)
        mtally[r["mural_verdict"]] = mtally.get(r["mural_verdict"], 0) + 1
        v, why = verdict(r)
        if (r.get("wp") or {}).get("png") and not r["wp"].get("switched", True):
            v, why = "wp-fail", "Wallpaper Engine did not switch to this wallpaper"
        r["verdict"], r["why"] = v, why
        tally[v] = tally.get(v, 0) + 1
        rows.append((d, r, thumb(preview_frame(d, out), f"{d['id']}-p.jpg"),
                     thumb(lwe_png, f"{d['id']}-l.jpg"), thumb(wp_png, f"{d['id']}-w.jpg"),
                     thumb(mural_png, f"{d['id']}-m.jpg")))
    (out / "results.json").write_text(json.dumps(results, indent=1))

    def img(src, alt):
        return f'<img src="{src}" alt="{alt}">' if src else f'<div class="none">no {alt}</div>'

    order = {"lwe-fail": 0, "lwe-blank": 1, "diverges": 2, "wp-fail": 3, "match": 4}
    rows.sort(key=lambda t: (order.get(t[1]["verdict"], 9), t[0]["type"]))
    cards = []
    for d, r, p, l, w, m in rows:
        lwe = r.get("lwe") or {}
        warn = "".join(f"<li>{html.escape(x)}</li>" for x in lwe.get("warnings", [])[:6])
        cwarn = (r.get("mural") or {}).get("warnings", [])
        cerr = (r.get("mural") or {}).get("compile_errors", [])
        cerr_html = "".join(
            "<li>" + "<br>".join(html.escape(e) for e in x["errors"][:2])
            + "".join(f"<br><code>{html.escape(l)}</code>" for l in x["source"]) + "</li>"
            for x in cerr)
        cwarn_html = "".join(f"<li>{html.escape(x[:200])}</li>" for x in cwarn[:8])
        if len(cwarn) > 8:
            cwarn_html += f"<li>… {len(cwarn) - 8} more</li>"
        cards.append(f"""
<section id="w{d['id']}" class="card {r['verdict']}">
 <h2><span class="badge">{r['verdict']}</span><span class="badge {r['mural_verdict']}">{r['mural_verdict']}</span> {html.escape(d['title'])}
  <small>{d['id']} · {d['type']} · {d['properties']} props{' · audio' if d['audio_reactive'] else ''}</small></h2>
 <p class="why">{html.escape(r['why'])}
  · wp switch {(r.get('wp') or {}).get('switch_secs', '?')}s{' after daemon restart' if (r.get('wp') or {}).get('restarted') else ''}
  · lwe {lwe.get('secs', '?')}s, {lwe.get('peak_rss_mb', '?')} MiB, {lwe.get('warning_count', 0)} warnings
  <br>Mural: {html.escape(r['mural_why'])} · {len(cwarn)} converter warnings{f' · {len(cerr)} shader compile failure(s)' if cerr else ''}</p>
 <div class="row"><figure>{img(p, 'preview')}<figcaption>author preview</figcaption></figure>
  <figure>{img(l, 'lwe frame')}<figcaption>linux-wallpaperengine</figcaption></figure>
  <figure>{img(w, 'wallpiper frame')}<figcaption>Wallpaper Engine (wallpiper)</figcaption></figure>
  <figure>{img(m, 'Mural frame')}<figcaption>Mural (converted)</figcaption></figure></div>
 {f'<ul class="warn">{warn}</ul>' if warn else ''}
 {f'<ul class="err">{cerr_html}</ul>' if cerr else ''}
 {f'<details><summary>converter warnings</summary><ul class="warn">{cwarn_html}</ul></details>' if cwarn else ''}
</section>""")
    msummary = " · ".join(f"{k}: {v}" for k, v in sorted(mtally.items()))
    summary = " · ".join(f"{k}: {v}" for k, v in sorted(tally.items(), key=lambda kv: order.get(kv[0], 9)))
    (rep / "index.html").write_text(f"""<!doctype html><meta charset="utf-8">
<title>WE renderer corpus</title>
<style>
body{{font:14px system-ui,sans-serif;background:#1e1f29;color:#ddd;margin:24px}}
h1{{font-size:20px}} h2{{font-size:15px;margin:0 0 4px}} small{{color:#999;font-weight:normal}}
.card{{background:#272936;border-radius:8px;padding:12px;margin:12px 0;border-left:4px solid #555}}
.lwe-fail,.lwe-blank{{border-color:#e06c75}} .diverges{{border-color:#e5c07b}}
.wp-fail{{border-color:#c678dd}} .match{{border-color:#98c379}}
.badge.conv-fail,.badge.mural-fail,.badge.mural-blank{{background:#e06c7566}} .badge.mural-diverges{{background:#e5c07b55}}
.badge.mural-match{{background:#98c37955}} img{{width:280px}} .none{{width:280px}}
.badge{{font-size:11px;background:#0005;padding:2px 6px;border-radius:4px;margin-right:6px}}
.row{{display:flex;gap:8px;flex-wrap:wrap}} figure{{margin:0}} img{{width:320px;border-radius:4px;display:block}}
figcaption{{font-size:11px;color:#999}} .none{{width:320px;height:200px;display:grid;place-items:center;background:#0004;color:#e06c75}}
.why{{color:#aaa;margin:2px 0 8px}} .err{{font:11px monospace;color:#e06c75;margin:6px 0 0}} .warn{{font:11px monospace;color:#d19a66;margin:6px 0 0}}
</style>
<h1>Wallpaper Engine renderer corpus — {len(rows)} wallpapers</h1>
<p>lwe vs Wallpaper Engine: {html.escape(summary)}.<br>Mural conversion vs Wallpaper Engine: {html.escape(msummary)}.<br>Output {html.escape(str(results.get('_output', '?')))};
wallpiper startup {results.get('_startup_secs', '?')} s, daemon starts {results.get('_daemon_starts', '?')}{(' · wallpiper error: ' + html.escape(results['_error'])) if results.get('_error') else ''}.
Frames are single captures of animated wallpapers; "diverges" needs a human look.</p>
{(out / 'findings.html').read_text() if (out / 'findings.html').exists() else ''}
{''.join(cards)}
""")
    print(f"{summary}\nwrote {rep / 'index.html'}")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", default="/tmp/we-corpus")
    ap.add_argument("--workshop", default=str(Path.home() / ".local/share/Steam/steamapps/workshop/content/431960"))
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("select")
    s.add_argument("--scene", type=int, default=24)
    s.add_argument("--video", type=int, default=6)
    s.add_argument("--web", type=int, default=8)
    s.add_argument("--other", type=int, default=2)
    s.add_argument("--seed", default="mural")
    s.add_argument("--include-mature", action="store_true")
    r = sub.add_parser("run")
    r.add_argument("--wallpiper-dir")
    r.add_argument("--timeout", type=float, default=45)
    r.add_argument("--settle", type=float, default=8)
    r.add_argument("--burst", type=int, default=0,
                   help="extra frames per renderer, 1 s apart; scored on the best-matching pair")
    r.add_argument("--limit", type=int)
    r.add_argument("--skip-lwe", action="store_true")
    r.add_argument("--skip-mural", action="store_true")
    r.add_argument("--ref-tz", default="America/New_York",
                   help="zone of the machine the WE references were captured on; Mural renders "
                        "with its clock at the reference's hour (wp PNG mtime). '' disables")
    r.add_argument("--resume", action="store_true",
                   help="skip items whose Mural capture is already in results.json")
    r.add_argument("--mural-runtime", help="mural-runtime binary (default: PATH)")
    r.add_argument("--only-type", help="only items of this project type")
    r.add_argument("--lwe-preload", help="LD_PRELOAD for lwe on web wallpapers, "
                   "e.g. /opt/linux-wallpaperengine/libcef.so")
    r.add_argument("--skip-wallpiper", action="store_true")
    cv = sub.add_parser("convert")
    cv.add_argument("--we-convert", help="path to the we_convert binary (default: PATH)")
    df = sub.add_parser("defaults", help="check the automatic engine choice against corpus verdicts")
    df.add_argument("results", nargs="+", help="results.json files with verdicts (later ones win)")
    rp = sub.add_parser("report")
    rp.add_argument("--inline", action="store_true", help="embed images in index.html")
    a = ap.parse_args()
    globals()["WORKSHOP"] = Path(a.workshop)
    {"select": cmd_select, "convert": cmd_convert, "run": cmd_run, "report": cmd_report,
     "defaults": cmd_defaults}[a.cmd](a)


if __name__ == "__main__":
    main()
