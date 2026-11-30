#!/usr/bin/env python3
"""Find the layer (or effect) where Mural's conversion of a Wallpaper Engine
scene stops matching the real Wallpaper Engine.

Builds variants of one Workshop scene by editing `visible` in its scene.json
(repacked into a copy of scene.pkg), renders every variant with Wallpaper
Engine (via wallpiper) and with Mural (we_convert + mural-runtime), and
reports each pair side by side with their similarity. The step where the
similarity drops is where the conversion goes wrong.

  objects mode   variant k shows only the first k visible objects
  effects mode   variant j shows one object with only its first j visible
                 effects (all other objects as in the original)

Run inside a headless sway (Ward private display), like we_corpus.py run:

  we_bisect.py --out /tmp/we-bisect/2406203993 build 2406203993
  we_bisect.py --out /tmp/we-bisect/2406203993 build 2406203993 --effects-of 111
  we_bisect.py --out ... run --wallpiper-dir ... --we-convert ... --mural-runtime ...
  we_bisect.py --out ... report
"""

from __future__ import annotations

import argparse
import html
import json
import shutil
import os
import subprocess
import time
from pathlib import Path

import we_corpus as wc
from wepkg import read_pkg, write_pkg


def visible(v) -> bool:
    if isinstance(v, bool):
        return v
    if isinstance(v, dict):
        return v.get("value", True) is not False
    return True


def kind(o: dict) -> str:
    for k in ("image", "particle", "text", "sound", "light", "model"):
        if o.get(k):
            return k
    return "other"


def scene_names(project: dict) -> tuple[str, str]:
    """(package file, scene json inside it): the project's `file` names the
    scene json (e.g. gifscene.json), and the package is named after it."""
    scene = project.get("file") or "scene.json"
    return Path(scene).stem + ".pkg", scene


def write_variant(src: Path, dst: Path, version: str, files: dict, scene: dict,
                  project: dict, label: str) -> None:
    pkg_name, scene_name = scene_names(project)
    dst.mkdir(parents=True, exist_ok=True)
    for f in src.iterdir():  # everything but the package and project, by link
        if f.name not in (pkg_name, "project.json") and not (dst / f.name).exists():
            (dst / f.name).symlink_to(f)
    files = dict(files)
    files[scene_name] = json.dumps(scene).encode()
    write_pkg(dst / pkg_name, version, files)
    proj = dict(project, title=f"{project.get('title', src.name)} [{label}]")
    (dst / "project.json").write_text(json.dumps(proj))


def cmd_build(a) -> None:
    src = Path(a.workshop) / a.id
    out = Path(a.out)
    project = json.loads((src / "project.json").read_text(encoding="utf-8-sig"))
    pkg_name, scene_name = scene_names(project)
    version, files = read_pkg(src / pkg_name)
    scene = json.loads(files[scene_name])
    objs = scene["objects"]
    variants = []

    def emit(label: str, desc: str, sc: dict) -> None:
        write_variant(src, out / "variants" / label, version, files, sc, project, label)
        variants.append({"label": label, "desc": desc,
                         "dir": str(out / "variants" / label)})

    if a.effects_of is None:
        shown = [i for i, o in enumerate(objs) if visible(o.get("visible", True))]
        cuts = list(range(1, len(shown) + 1))
        if len(cuts) > a.max_variants:  # evenly spaced, always ending at "all"
            step = len(cuts) / a.max_variants
            cuts = sorted({max(1, round(step * (n + 1))) for n in range(a.max_variants)})
        prev = 0
        for k in cuts:
            keep = set(shown[:k])
            sc = json.loads(json.dumps(scene))
            for i, o in enumerate(sc["objects"]):
                if i not in keep and i in shown:
                    o["visible"] = False
            added = [objs[i] for i in shown[prev:k]]
            desc = "; ".join(f"+{o.get('id')} {o.get('name', '')!s} ({kind(o)}, "
                             f"{len(o.get('effects') or [])} fx)" for o in added)
            emit(f"k{k:02d}", desc, sc)
            prev = k
    else:
        idx = next(i for i, o in enumerate(objs) if o.get("id") == a.effects_of)
        effs = objs[idx].get("effects") or []
        shown = [j for j, e in enumerate(effs) if visible(e.get("visible", True))]
        for j in range(len(shown) + 1):
            sc = json.loads(json.dumps(scene))
            for n, e in enumerate(sc["objects"][idx].get("effects") or []):
                if n in shown and n not in shown[:j]:
                    e["visible"] = False
            name = (effs[shown[j - 1]].get("name") or effs[shown[j - 1]].get("file", "?")) if j else "none"
            emit(f"e{j:02d}", f"object {a.effects_of}: first {j} effect(s), +{name}", sc)
    (out / "variants.json").write_text(json.dumps(variants, indent=1))
    print(f"{len(variants)} variants in {out / 'variants'}")


def cmd_run(a) -> None:
    out = Path(a.out)
    variants = json.loads((out / "variants.json").read_text())
    env = wc.session_env()
    results_path = out / "results.json"
    results = json.loads(results_path.read_text()) if results_path.exists() else {}

    if not a.skip_mural:
        # The converter never overwrites (it adds -2, -3, ... suffixes), so start
        # clean: repeated runs otherwise pile up a full copy of every wallpaper.
        shutil.rmtree(out / "mural-out", ignore_errors=True)
        p = subprocess.run([a.we_convert, str(out / "mural-out"), *[v["dir"] for v in variants]],
                           capture_output=True, text=True, timeout=1800)
        conv = {Path(json.loads(l)["source"]).name: json.loads(l) for l in p.stdout.splitlines()}
        for v in variants:
            r = wc.run_mural({"id": v["label"]}, conv.get(v["label"], {}), out, env,
                             a.mural_runtime, 30)
            results.setdefault(v["label"], {})["mural"] = r
            print(f"  mural {v['label']}: {'ok' if r['png'] else r.get('error')}", flush=True)
        results_path.write_text(json.dumps(results, indent=1))

    if not a.skip_wallpiper:
        wenv = wc.wp_env(env, Path(a.wallpiper_dir) if a.wallpiper_dir else None)
        wp = wc.Wallpiperd(out, wenv)
        try:
            wp.start()
            for v in variants:
                # Consecutive variants can look alike, so wait a fixed time
                # instead of waiting for the screen to change.
                # The first set waits for WE to start (wallpiperd allows 120 s).
                try:
                    s = wp.ctl("set", v["dir"], timeout=240)
                except subprocess.TimeoutExpired:
                    print(f"  wp {v['label']}: set timed out", flush=True)
                    continue
                time.sleep(a.settle)
                png = out / f"{v['label']}-wp.png"
                ok = wp.grab(png)
                results.setdefault(v["label"], {})["wp"] = {
                    "png": png.name if ok else None, "set_exit": s.returncode,
                    "error": s.stderr.strip()[-200:] or None}
                print(f"  wp {v['label']}: set={s.returncode} png={ok}", flush=True)
        finally:
            wp.stop()
        results_path.write_text(json.dumps(results, indent=1))


def cmd_report(a) -> None:
    from PIL import Image
    import base64, io
    out = Path(a.out)
    variants = json.loads((out / "variants.json").read_text())
    results = json.loads((out / "results.json").read_text())

    def thumb(p: Path | None) -> str:
        if not p or not p.exists():
            return '<div class="none">none</div>'
        with Image.open(p) as im:
            im = im.convert("RGB"); im.thumbnail((360, 225))
            buf = io.BytesIO(); im.save(buf, "JPEG", quality=72)
        return f'<img src="data:image/jpeg;base64,{base64.b64encode(buf.getvalue()).decode()}">'

    rows, prev = [], {}
    for v in variants:
        r = results.get(v["label"], {})
        wp = out / r["wp"]["png"] if (r.get("wp") or {}).get("png") else None
        mu = out / r["mural"]["png"] if (r.get("mural") or {}).get("png") else None
        sim = wc.similarity(mu, wp)[0] if wp and mu else None
        d_wp = wc.similarity(prev["wp"], wp)[0] if wp and prev.get("wp") else None
        d_mu = wc.similarity(prev["mu"], mu)[0] if mu and prev.get("mu") else None
        r.update(sim=sim, wp_vs_prev=d_wp, mural_vs_prev=d_mu)
        errs = (r.get("mural") or {}).get("compile_errors", [])
        rows.append(f"""<tr><td><b>{v['label']}</b><br><small>{html.escape(v['desc'])}</small>
<br>Mural vs WE: <b>{sim}</b><br><small>change from previous: WE {d_wp} · Mural {d_mu}</small>
{''.join(f'<div class="err">{html.escape(e["errors"][0])}</div>' for e in errs)}</td>
<td>{thumb(wp)}</td><td>{thumb(mu)}</td></tr>""")
        prev = {"wp": wp, "mu": mu}
    (out / "results.json").write_text(json.dumps(results, indent=1))
    rep = out / "report"; rep.mkdir(exist_ok=True)
    (rep / "index.html").write_text(f"""<!doctype html><meta charset="utf-8"><title>bisect</title>
<style>body{{font:13px system-ui;background:#1e1f29;color:#ddd;margin:20px}} td{{vertical-align:top;padding:6px;border-bottom:1px solid #333}}
img{{width:360px;display:block;border-radius:4px}} small{{color:#999}} .err{{font:11px monospace;color:#e06c75}}
.none{{width:360px;height:225px;display:grid;place-items:center;background:#0004}}</style>
<h1>{html.escape(out.name)} — Wallpaper Engine vs Mural, layer by layer</h1>
<table><tr><th>variant</th><th>Wallpaper Engine</th><th>Mural</th></tr>{''.join(rows)}</table>""")
    for v in variants:
        r = results[v["label"]]
        print(v["label"], r.get("sim"), "WEΔ", r.get("wp_vs_prev"), "MuralΔ", r.get("mural_vs_prev"),
              v["desc"][:90])


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", required=True)
    ap.add_argument("--workshop", default=str(Path.home() / ".local/share/Steam/steamapps/workshop/content/431960"))
    sub = ap.add_subparsers(dest="cmd", required=True)
    b = sub.add_parser("build")
    b.add_argument("id")
    b.add_argument("--effects-of", type=int, help="object id: bisect its effects instead")
    b.add_argument("--max-variants", type=int, default=12)
    r = sub.add_parser("run")
    r.add_argument("--wallpiper-dir")
    r.add_argument("--we-convert", required=True)
    r.add_argument("--mural-runtime", required=True)
    r.add_argument("--settle", type=float, default=7)
    r.add_argument("--skip-mural", action="store_true")
    r.add_argument("--skip-wallpiper", action="store_true")
    sub.add_parser("report")
    a = ap.parse_args()
    wc.WORKSHOP = Path(a.workshop)
    {"build": cmd_build, "run": cmd_run, "report": cmd_report}[a.cmd](a)


if __name__ == "__main__":
    main()
