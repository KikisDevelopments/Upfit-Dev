#!/usr/bin/env python3
"""Bone palette + parent rules from the vanilla bone corpus.

    cargo run -p upfit-rage --release --example bones_corpus -- docs/dev/reports/raw/bones/bones_corpus.json docs/dev/reports/raw/vanilla/all/rsc
    python tools/bone_palette.py docs/dev/reports/raw/bones/bones_corpus.json

Writes
  crates/upfit-rage/data/bone_palette.json  (compiled into upfit-rage validate::rig, used by upfit-export rig_check and the app: palette, parent rules, positions)
  docs/dev/reports/raw/bones/tables.md                
Shares are over the 4-wheel cars of the corpus (files with wheel_lf/rf/lr/rr + both front doors)
unless marked "all"; positions are car medians normalised to the drawable AABB (GTA axes:
x 0 = left .. 1 = right, y 0 = rear .. 1 = front, z 0 = bottom .. 1 = top).
"""
import json
import re
import sys

SRC = sys.argv[1] if len(sys.argv) > 1 else "docs/dev/reports/raw/bones/bones_corpus.json"
OUT = "crates/upfit-rage/data/bone_palette.json"
MD = "docs/dev/reports/raw/bones/tables.md"

# Light bones read by the engine (absent bone = no corona/beam for that light);
# required on a car regardless of their corpus share.
LIGHTS = ["headlight_l", "headlight_r", "taillight_l", "taillight_r", "brakelight_l", "brakelight_r",
          "indicator_lf", "indicator_rf", "indicator_lr", "indicator_rr", "reversinglight_l", "reversinglight_r"]
REQUIRED_SHARE = 0.80


def role(n):
    if n == "chassis":
        return "root"
    if n.startswith("door_"):
        return "door"
    if n in ("bonnet", "boot"):
        return n
    if re.fullmatch(r"wheel_[lr][fr]|wheel_[lr]m\d", n):
        return "wheel"
    if n.startswith(("hub_", "suspension_", "spring_", "transmission_", "wheelmesh_")):
        return "wheel_part"
    if re.fullmatch(r"siren\d+", n):
        return "siren"
    if n.startswith(("siren_glass", "sirenglass")):
        return "siren_glass"
    if re.fullmatch(r"extra_(\d+|ten)", n):
        return "extra"
    if re.fullmatch(r"misc_[a-z0-9]", n):
        return "misc"
    if n.startswith(("headlight", "taillight", "brakelight", "indicator", "reversinglight", "extralight", "interiorlight",
                     "platelight", "neon_", "dashglow", "doorlight")):
        return "light"
    if n.startswith(("window_", "windscreen")):
        return "glass"
    if n.startswith(("seat_",)):
        return "seat"
    if n.startswith("handle_"):
        return "handle"
    if n.startswith(("bumper_", "wing_", "bodyshell", "chassis_")):
        return "body"
    return "dummy"


def main():
    d = json.load(open(SRC))
    cars = d["summary"]["cars"]
    files = d["summary"]["files"]
    out = []
    rows = []
    for b in d["bones"]:
        n = b["name"]
        cf = b["car_files"]
        fam = re.fullmatch(r"siren\d+|siren_?glass_?\d+|extra_(\d+|ten)|extralight_\d|misc_[a-z0-9]|exhaust(_\d+)?|window_[lr][fmr]\d?", n)
        if cf < 10 and not (fam and b["files"] >= 3):
            continue
        par = b["car_parents"] if cf >= 10 else b["parents"]
        tot = sum(c for _, c in par) or 1
        # accepted parents: >= 2 % / >= 3 of the cars, or seen twice in any vanilla file
        allowed = [p for p, c in par if c / tot >= 0.02 or c >= 3]
        allowed += [p for p, c in b["parents"] if c >= 2 and p not in allowed]
        npos = b["car_npos_p10_p50_p90"] if cf >= 10 else b["npos_p10_p50_p90"]
        e = {
            "name": n,
            "role": role(n),
            "files": b["files"],
            "car_share": round(cf / cars, 3),
            "parent": par[0][0] if par else "chassis",
            "parent_share": round(par[0][1] / tot, 3) if par else 0,
            "parents": allowed,
            "flags": int(b["flags"][0][0], 16),
            "mesh": round(b["mesh"] / b["files"], 3),
            "phys": round(b["phys"] / b["files"], 3),
            "joint": round(b["joint"] / b["files"], 3),
            "limit": b["limits"][0][0] if b["limits"] else None,
            "rot_identity": round(b["rot_identity"] / b["files"], 3),
            "rot_common": b["rots"][0][0] if b["rots"] else None,
            "npos": [x[1] for x in npos],
            "npos_p10": [x[0] for x in npos],
            "npos_p90": [x[2] for x in npos],
            # wheelmesh_* are ZModeler/vanilla wheel LOD helpers generated with the wheel mesh
            "required": cf / cars >= REQUIRED_SHARE and not n.startswith("wheelmesh"),
            # recommended: common on cars (>= 60 %) or a light bone the engine reads
            "recommended": (cf / cars >= 0.6 and not n.startswith("wheelmesh")) or n in LIGHTS,
        }
        out.append(e)
        rows.append(e)
    # left/right pairs share their tier (reversinglight_l 0.81 / _r 0.79 must not split)
    by = {e["name"]: e for e in out}
    for e in out:
        for a, b in (("_l", "_r"), ("_lf", "_rf"), ("_lr", "_rr"), ("dside", "pside")):
            for x, y in ((a, b), (b, a)):
                if x in e["name"] and (e["name"].endswith(x) or x in ("dside", "pside")):
                    o = by.get(e["name"].replace(x, y))
                    if o:
                        for k in ("required", "recommended"):
                            e[k] = o[k] = e[k] or o[k]
    out.sort(key=lambda e: (-e["car_share"], e["name"]))
    doc = {
        "source": "docs/dev/reports/raw/bones/bones_corpus.json (examples/bones_corpus over docs/dev/reports/raw/vanilla/all/rsc)",
        "files": files,
        "cars": cars,
        "bone_count_p50": d["summary"]["bone_count_p50"],
        "bone_count_max": d["summary"]["bone_count_max"],
        "bones": out,
    }
    with open(OUT, "w", newline="") as f:
        json.dump(doc, f, indent=1)
        f.write("\n")
    # markdown tables
    L = []
    L.append("R = required on a car (share >= 80 %, missing = warning in the Rig panel); r = recommended (share >= 60 % or a light bone the engine reads; missing = info).\n")
    L.append(f"Corpus: {files} base .yft ({cars} four-wheel cars). Share = cars containing the bone. Parent = most common parent (cars) and its share; other accepted parents (>= 2 % or >= 3 files). Flags = most common. Mesh/Phys/Joint = share of files where the bone carries High geometry / a physics child / a crJointData rotation limit. Pos = car median, normalised to the drawable AABB (x 0 left..1 right, y 0 rear..1 front, z 0 bottom..1 top). R = required on a car by Upfit's Rig panel.\n")
    L.append("| Bone | Role | Share | Parent (share) | Other parents | Flags | Mesh | Phys | Joint (limit, deg) | Rot = identity | Pos x,y,z | R |")
    L.append("|---|---|---|---|---|---|---|---|---|---|---|---|")
    for e in out:
        if e["car_share"] < 0.05 and e["role"] not in ("siren", "extra", "light", "siren_glass"):
            continue
        lim = f"{e['joint']:.2f} ({e['limit']})" if e["joint"] > 0.05 else f"{e['joint']:.2f}"
        rot = f"{e['rot_identity']:.2f}" + (f" (else {e['rot_common']})" if e["rot_identity"] < 0.9 and e["rot_common"] else "")
        L.append(f"| `{e['name']}` | {e['role']} | {e['car_share']:.2f} | {e['parent']} ({e['parent_share']:.2f}) | {', '.join(p for p in e['parents'] if p != e['parent'])} | {e['flags']:#x} | {e['mesh']:.2f} | {e['phys']:.2f} | {lim} | {rot} | {e['npos'][0]:.2f}, {e['npos'][1]:.2f}, {e['npos'][2]:.2f} | {'R' if e['required'] else ('r' if e['recommended'] else '')} |")
    L.append("")
    L.append("Siren numbering gaps (vanilla files whose sirenN set skips a number):\n")
    for g in d["summary"]["siren_gaps"]:
        L.append(f"- {g['file']}: max siren{g['max']}, missing {g['missing']}")
    with open(MD, "w", newline="") as f:
        f.write("\n".join(L) + "\n")
    print(f"{len(out)} palette entries ({sum(e['required'] for e in out)} required) -> {OUT}; tables -> {MD}")


if __name__ == "__main__":
    main()
