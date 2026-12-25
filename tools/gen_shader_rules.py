#!/usr/bin/env python3
"""Generate crates/upfit-rage/data/shader_rules.json from docs/dev/reports/raw/shader_catalog.json.

The catalogue (written by crates/upfit-rage/examples/shader_catalog.rs over the 1548
vanilla .yft) is the SOURCE OF TRUTH. This script only reduces it to the fields the preflight
validator (crates/upfit-rage/src/validate/catalog.rs) needs, so the crate can `include_str!` a
~100 KB table instead of the 2.8 MB catalogue. Re-run after regenerating the catalogue:

    python tools/gen_shader_rules.py            # writes the data file
    python tools/gen_shader_rules.py --check    # exit 1 if the data file is stale

The test `catalog_in_sync` (crates/upfit-rage/tests/preflight.rs) re-derives the key fields from
the catalogue and fails when the two disagree.
"""
import hashlib
import json
import os
import sys

ROOT = os.path.normpath(os.path.join(os.path.dirname(__file__), ".."))
SRC = os.path.join(ROOT, "docs", "dev", "reports", "raw", "shader_catalog.json")
DST = os.path.join(ROOT, "crates", "upfit-rage", "data", "shader_rules.json")

# Shaders no vanilla vehicle uses. They were first taken for Enhanced (Gen9)-only, but Sollumz's Legacy
# cwxml/Shaders.xml (v2.6.0) lists vehicle_cloth2/paint3_lvr/paint4_emissive/paint7/paint7_enveff and
# cloth_default/cloth_normal_spec_tnt/cloth_spec_alpha, so they exist in Legacy: Warn, not Error.
NOT_IN_VANILLA = [
    "cloth_default", "cloth_normal_spec_tnt", "cloth_spec_alpha", "vehicle_cloth2",
    "vehicle_paint3_lvr", "vehicle_paint4_emissive", "vehicle_paint7", "vehicle_paint7_enveff",
]
# R14: engine-driven at run time (keep vanilla values, not artistic controls).
RUNTIME = ["dirtcolor", "dirtlevelmod", "trackanimuv", "track2animuv", "trackammoanimuv", "dimmersetpacked"]


def parse_vec(s):
    # "[2,5,5,0]" or "[0,0,0,0] [0,0,0,0] ..." -> flat list of floats
    out = []
    for part in s.split("] ["):
        out += [float(x) for x in part.strip("[]").split(",")]
    return out


def bucket_of_mask(m):
    m = int(m, 16) & 0xFF
    return m.bit_length() - 1


def shader_entry(name, s):
    sig = s["signatures"]
    assert len(sig) == 1, name
    params = []
    by_hash = {p["hash"]: p for p in s["params"]}
    for q in sig[0]["params"]:
        p = by_hash[q["hash"]]
        su = p["struct_unknowns"]
        u1 = None
        if len(su) == 1:
            u1 = int(su[0][0].split()[0].split("=")[1])
        e = {"name": q["name"], "hash": int(q["hash"], 16), "type": q["type"], "u1": u1}
        if q["type"] == 0:
            t = p["texture"]
            e["empty"] = t["empty_slot"]
            e["instances"] = p["instances"]
        else:
            comps = p.get("components", [])
            e["min"] = [c["min"] for c in comps]
            e["max"] = [c["max"] for c in comps]
            tv = p.get("top_vectors", [])
            e["distinct"] = p.get("distinct_vectors")
            e["set"] = [parse_vec(v) for v, _ in tv] if p.get("distinct_vectors") == len(tv) else None
        params.append(e)
    sizes = []
    for k in s["parameter_size"]:
        a, b = k.split()
        sizes.append([int(a.split("=")[1]), int(b.split("=")[1])])
    buckets = {}
    for m, n in s["render_bucket_mask"].items():
        buckets[bucket_of_mask(m)] = {"mask": int(m, 16), "n": n, "sps": []}
    sps = [[int(h, 16), fn, n] for h, fn, n in s["sps_file_hash"]]
    if len(buckets) == 1:
        for b in buckets.values():
            b["sps"] = [h for h, _, _ in sps]
    else:  # pair presets with buckets by instance count (vehicle_paint1: 0/4/5)
        for h, fn, n in sps:
            hit = [b for b in buckets.values() if b["n"] == n]
            assert len(hit) == 1, (name, fn)
            hit[0]["sps"].append(h)
    alpha = None
    vc = s.get("vertex_colour") or []
    if vc and vc[0].get("channels"):
        a = vc[0]["channels"][3]
        top = [v for v, _ in a["top"]]
        alpha = {"min": a["min"], "max": a["max"], "distinct": a["distinct"],
                 "set": sorted(top) if a["distinct"] <= len(top) else None}
    lod = s["geoms_by_kind_lod"]
    return {
        "name": name,
        "hash": int(s["hash"], 16),
        "params": params,
        "tex_count": [int(k) for k in s["texture_parameters_count"]],
        "param_sizes": sizes,
        "buckets": [[b, v["mask"], v["sps"]] for b, v in sorted(buckets.items())],
        "sps": [[h, fn] for h, fn, _ in sps],
        "decls": sorted({int(x["flags"], 16) for x in s["decls"]}),
        "strides": sorted({x["stride"] for x in s["decls"]}),
        "alpha": alpha,
        "lod_base": [lod.get(f"base:L{i}", 0) for i in range(4)],
        "lod_hi": lod.get("hi:L0", 0),
        "geoms": s["geometries"],
        "instances": s["instances"],
    }


def build():
    with open(SRC, "rb") as f:
        raw = f.read()
    d = json.loads(raw)
    shaders = [shader_entry(n, s) for n, s in sorted(d["shaders"].items())]
    return {
        "generated_by": "tools/gen_shader_rules.py",
        "source": "docs/dev/reports/raw/shader_catalog.json",
        "source_sha256": hashlib.sha256(raw).hexdigest(),
        "files": d["meta"]["yft_files_read"],
        "not_in_vanilla": NOT_IN_VANILLA,
        "runtime_params": RUNTIME,
        "shaders": shaders,
    }


def main():
    out = json.dumps(build(), separators=(",", ":"), sort_keys=True) + "\n"
    if "--check" in sys.argv:
        cur = open(DST, encoding="utf-8").read().replace("\r\n", "\n") if os.path.exists(DST) else ""
        if cur != out:
            print("stale:", DST)
            sys.exit(1)
        print("up to date")
        return
    os.makedirs(os.path.dirname(DST), exist_ok=True)
    with open(DST, "w", encoding="utf-8", newline="") as f:
        f.write(out)
    print(f"wrote {DST} ({len(out)} bytes)")


if __name__ == "__main__":
    main()
