# The ZModeler 3 project format (`.z3d`)

Notes on how a `.z3d` file is built. **Everything here was learned from the files themselves**: three projects made in
ZModeler 3 were read byte by byte and compared, on 2026-12-16. The class names are text that ZModeler stores in the file.
Upfit's reader is [upfit-z3d](../../crates/upfit-z3d/src/lib.rs).

The three files: **car** (a full vehicle, 64 MB, v3.2), **lamp** (one emergency light, 90 KB, v3.2) and **radio** (2.9 MB, v3.3).

A `.z3d` is a plain container of chunks, partly packed with zlib. The first part is the overview, the second part has the
details. "Proven" means that it holds for every instance in all three files.

# Overview

## Container
- Header: `ZM3S` + 4 version bytes (3,2,1,0 / 3,3,1,0) + u32 object count.
- Chunk: tag[4] + u32 object_id + u32 flags + u32 size + body. Terminated by `ENDF` + 12 zero bytes.
- Tags seen: THMB (JPEG thumbnail), INFO ("Time spent on file"), SBST, DECL, DATA.
- SBST (v3.2 files): body = u32 len + "core::io::CZIPStream\0" + u32 uncompressed_size + zlib stream.
  Decompressed content is itself a chunk stream (DECL/DATA.../ENDF). v3.3 file was stored uncompressed.
- Object IDs are 0x0101xxxx; cross-references inside DATA bodies use the same IDs (little-endian).

## DECL (type declaration per object)
- u32 kind (18=scene object, 33=service, 64=named thing/material preset, 66=interface), u32 strlen, class name.
- Classes: scene::CPolyMesh (geometry), scene::CMeshNode, scene::CUVMeshNode, scene::CDummyNode,
  scene::CCompoundNode (hierarchy), scene::CSceneLayer, scene::CNode, rend::CShaderMaterial, rend::CMaterial,
  rend::CUVMeshNodeRenderTechnique, rend::CStandardRenderIndxTechnique, services::C{Render,NodesBind,
  Animation,Materials,Textures}Service, ZModeler::Scene, ZModeler::Workspace, core::CDefaultCompatibilityInfo,
  System.* = ZMod built-in material presets (Diff, Spec, Bump.Diff_Spec_Refl ...).

## DATA (per object, matched by id)
- CMeshNode: nested 'DATA' sub-chunk, u32 strlen + name ("lamp L0"), 4x4 float matrix, bbox floats, child/ref ids.
- CShaderMaterial: name, GTA shader name ("vehicle_lightsemissive"), float params, param names (dirtLevelMod,
  emissiveMultiplier), texture refs by id.
- CPolyMesh: header (u32 flags, counts) then fixed-size vertex records starting 0x00010013: pos vec3, normal
  vec3, UV floats, color. The exact layout is below.
- CTexturesService DATA holds texture paths / embedded textures (1.1MB in radio file).

# Proven details

## Container (all 3 files)
- File = `ZM3S` + ver[4] (3,2,1,0 | 3,3,1,0) + u32 object_count + chunks; file ends exactly at ENDF (16 bytes, size 0).
- object_count == number of DECL chunks (109 / 3009 / 1040).
- SBST inner stream: DECL/DATA chunks back to back, NO ENDF inside, consumed exactly to uncompressed_size.
- ZModeler's deflate output is NOT reproducible with zlib (tried levels 0-9 x memLevel 1-9 x strategies 0-4,
  and per-chunk flush modes; first difference at byte 1-6). Byte-exact rewrite therefore re-emits the original
  compressed stream when the inner bytes are unchanged; changed content is recompressed with zlib (that
  ZModeler reads such a stream is inferred, not tested).
- Chunk `flags` field on DATA = per-class serialisation version (e.g. CPolyMesh 0x03000900 in v3.2 files,
  0x03030000 in v3.3; CMeshNode 0x03010000; CCompoundNode 0x00030004; CTexturesService 0x30104 / 0x30300).

## DECL body
- u32 kind; then EITHER str class (kinds 18 scene, 33 service, 66 interface) + trailing u32 0
  (kind 66 CDefaultCompatibilityInfo: trailing str "ZModeler::Compatibility")
  OR u32 0 + str name (kind 64 presets System.*, ZModeler::Scene, ZModeler::Workspace, shared::IUVNodeSwitcher).
- str = u32 length INCLUDING the trailing NUL + bytes.

## Scene graph
- ZModeler::Scene DATA = u32 nlayers; per layer {u32 index, u32 layer_id(CSceneLayer), u32 0, node};
  node = {u32 node_id, u32 nchildren, node[nchildren]} (recursive). Consumed exactly on all 3.
- CSceneLayer DATA (28 b) = u32 layer_index (0..3), u32 0 x3, u32 1, u32 (0 or 0x28000000), u32 root CNode id.
- Every scene node (CNode/CMeshNode/CDummyNode/CCompoundNode) is reachable exactly once via the Scene tree
  OR a CCompoundNode slot (car: 149 tree + 309 slot = 458; radio 6+4; lamp 11+0).
  CUVMeshNode are NOT in the tree (UV-editor helper meshes, listed by shared::IUVNodeSwitcher).
- CNode base serialisation (CNode DATA, and the nested 'DATA' id0 flags0 sub-chunk that starts
  CMeshNode/CDummyNode/CUVMeshNode bodies):
  u32 flags (1, 3, 5, 9, 129, 513, 521 seen), u32 0, u32 u2 (usually 0), str alt_name (usually ""),
  str name, u32 0, u32 shape_type, shape bytes (0 -> none, 4 -> bbox min vec4 + max vec4 (32 b),
  0x40 -> 36 b unknown), float[16] matrix. Nested chunk size matches exactly for all nodes.
- CCompoundNode (flat, v0x30004): same base but WITHOUT shape_type field (u32 0 then matrix), then
  u32 nslots, nslots * 80 bytes {u32 lod_mask, 19 u32 where some positions hold the same child id}.
  Each slot references exactly one child node. lod_mask seen: 0 (CDummyNode, ref positions 1,3,6,9,18),
  1,2,4,8,16 (CMeshNode L0..L4, positions 1,3,6,11,16,17,18), 32 (CMeshNode/CDummyNode "[COL]" collision).
- Matrix: row-major, row-vector convention (translation in floats 12..14). Tree children are local to
  their tree parent (the lamp's lens sits on its housing only with local interpretation).
- Compound slot children: geometry is in the COMPOUND's space. Using the compound world transform for
  the child (ignoring child matrix) puts 117/137 LOD meshes' bbox centre within 3 cm of L0 (rest <= 8 cm
  except bonnet L1/L2 0.32 m). The child's stored matrix equals the compound world matrix in ~half the
  cases (cached copy) and differs in the rest - meaning unknown, kept raw.
- CMeshNode DATA after base chunk: u32 1, u32 0, u32 u2, u32 4, bbox min vec4, max vec4,
  u32 render_technique_id (CStandardRenderIndxTechnique, 12 zero bytes), u32 polymesh_id,
  user-props chunk, 20 bytes tail (00 00 00 ff ...).
  Check: bbox == min/max of CPolyMesh vertex positions for all 245 CMeshNodes (|d| < 1e-4).
- CUVMeshNode: same as CMeshNode up to polymesh_id, then u32 owner CMeshNode id, rest raw.
- User-props sub-chunk: 'DATA' id 0 flags 0x221: u32 n, n * {str key, str value, 12 bytes (zero, or
  "00000000 03000000 00000000" for Mass)}. Holds GTA bone props on nodes (RotX "0, 45", Mass, E ...) and
  GTA shader parameters on materials (dirtLevelMod "1, 1, 1, 1", emissiveMultiplier "3.0", ...).

## CPolyMesh (all 1233 meshes decode AND re-encode byte-identically)
- header: u32 vertex_format, u32 nverts, u32 face_mode, u32 nfaces.
- vertex record, stride = 20 + payload; layout in order:
  u32 vflags(1|9|3), u32 0, u32 vunk2, u32 vertex_format, then by bit:
  0x1 pos f32x3 | 0x2 normal f32x3 | 0x10 tangent f32x4 (w = +-1) | 0x4 color0 u32 | 0x8 color1 u32 |
  bits16-19 = n -> n x uv f32x2 | 0x20 extra uv f32x2 | 0x100000 16 bytes | 0x200000 20 bytes | u32 vtail.
  Formats seen: 0x3(44 b) 0x10013(68) 0x10017(72) 0x10037(80) 0x100003(60) 0x110037(96) 0x11003f(100)
  0x4031003f(120) 0x7031003f(120). High bits 0x40000000/0x30000000 do not change size.
- face_mode: 1 mixed (per-face u32 poly_type 2=ngon 3=tri 4=quad precedes each face), 2 all ngons,
  3 all tris, 4 all quads (checked against actual corner counts for every mesh).
- face record: [u32 poly_type if mode 1], u32 fflags(1|9|3), u32 0, u32 faux, u32 material_id,
  u32 n, u16 index[n], u32 0. Indices < nverts everywhere; blocks end exactly at body end.
- Stored polygon order: cross(b-a, c-a) points along the vertex normal for 98.7% of triangles.

## Materials
- CMaterial: str name, ...; CShaderMaterial: str name, str GTA shader, ..., user-props chunk (shader params).
- Texture stage pattern: u32 slot_bit, u32 texture_id, 0,1,1,1,2,2,2, u32, slot_bit...
  slot_bit -> texture (inferred from file names): 0x20 diffuse, 0x100 normal (_n/_nrml), 0x1000 specular
  (_spec), 0x2000 environment (env.*), 0x400 dirt/2nd diffuse (mud/black), 0x40 rare (sign).
- CMaterialsService DATA: u32 n + n material ids.

## Textures (CTexturesService, consumed exactly on all 3)
- u32 npaths, npaths*str, u32 ntex, ntex*{u32 id, str name, str source_path, str ytd_dictionary,
  u32 max_mip, (max_mip+1)*{u32 format, u32 w, u32 h, u32 pitch, u32 size, size bytes}}.
- Pixel data IS embedded (lamp 0.29 MB, radio 1.1 MB, car 209 MB of the 244 MB).
- format: FourCC 'DXT1'/'DXT5' or number. v0x30104: D3DFORMAT (21 A8R8G8B8, 22 X8R8G8B8, 28 A8, 50 L8,
  36 A16B16G16R16). v0x30300 (radio, ZMod 3.3): DXGI_FORMAT (71 BC1, 98 BC7, 28 R8G8B8A8) - pitch/size match.
- An extracted DXT5 texture decodes to a readable picture (not mirrored).

## Coordinate system
- ZModeler space is Y-up, vehicle front at -Z, and mirrored vs. a right-handed frame: the steering wheel
  and dials of a left-hand-drive car are at +X. glTF export mirrors X (and reverses winding). Inference, not byte-proven.
