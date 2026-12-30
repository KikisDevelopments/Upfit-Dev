//! `.yft` (+ `_hi.yft`, `.ytd`, `+hi.ytd`) -> Scene: the inverse of `upfit_export::export_vehicle`.
//!
//! Mapping:
//! * Skeleton bones become nodes in skeleton order: bones that carry geometry or collision become
//!   compound parts named after the bone, the others dummies. Child-drawable wheels
//!   (`wheel_lf`'s geometry in its physics child drawable) become `[wheel_lf]`, the ZModeler
//!   wheel convention the exporter reads back into the child drawable.
//! * LOD slots: `<name>_hi.yft` High = **L0**; base `<name>.yft` High / Med / Low / VLow =
//!   **L1 / L2 / L3 / L4** (the exporter's convention, read off `build_file`). Wheel child
//!   drawables follow the same rule (base High/Med/Low = L1/L2/L3, `_hi` High = L0).
//! * Each compound gets one mesh slot per level that has triangles (`<bone>_L<k>`, LOD mask
//!   `1 << k`) and a `<bone> [COL]` slot (mask 32) for its physics child's bound: geometry / BVH
//!   bounds become a triangle mesh with per-triangle surface words (`upfit.col_surfaces`),
//!   boxes a 12-triangle box, discs (wheels) only the mass. Masses are stored as ZModeler's
//!   `Mass` property (the exporter multiplies by 2.204623).
//! * Materials: one per distinct shader (all files), original shader name and the complete
//!   parameter block (`Material::shader_params`, so the exporter writes the same values),
//!   paint1 preset from the `.sps` hash, texture references by name.
//! * Textures: `.ytd` + `+hi.ytd` decoded to DDS (the `+hi` copy wins: the exporter splits it
//!   again); DXT/BC/A8/L8 pass through the exporter untouched.
//! * Joints: rotation-limit records -> `upfit.joint`; bone tag / flags that differ from what
//!   the exporter would compute -> `upfit.bone_tag` / `upfit.bone_flags`.

use crate::frame::{from_gta, zm_world};
use crate::{ImportError, ImportOptions, ImportReport, Result};
use glam::{Mat4, Quat, Vec3};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use upfit_export::build::ZMOD_MASS_SCALE;
use upfit_export::templates::{templates, KNOWN_SHADER_NAMES};
use upfit_rage::bounds::{BoundKind, BoundPolygon};
use upfit_rage::drawable::{DrawableBase, ParamValue as RageParam};
use upfit_rage::{joaat, Resource, Texture as RageTexture, TextureFormat, Yft, Ytd};
use upfit_scene::edit_collision::Surface;
use upfit_scene::{LodSlot, Material, Mesh, Node, NodeKind, ParamValue, Scene, ShaderParam, Space, SubMesh, Texture, TextureRef, TextureSlot};

/// Node property with the per-vertex GTA ID (light ID) the exporter writes into Colour0 alpha.
pub const VERTEX_ID_PROP: &str = "upfit.vertex_ids";
/// Node property with the per-triangle collision surface words of a `[COL]` mesh.
pub const COL_SURFACE_PROP: &str = "upfit.col_surfaces";

/// The files of one vehicle.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VehicleFiles {
    pub yft: PathBuf,
    pub hi: Option<PathBuf>,
    pub ytd: Option<PathBuf>,
    pub ytd_hi: Option<PathBuf>,
}

fn stem_of(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A path that names the car's `.meta` files: such a file, or a folder with them.
fn is_meta(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("meta")) || p.is_dir()
}

/// The `.meta` files and folders among the given paths.
pub fn metas_given(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths.iter().filter(|p| is_meta(p)).cloned().collect()
}

/// Read the car's own meta files into the scene ([`upfit_export::own_metas`]).
pub(crate) fn read_metas(scene: &mut Scene, rep: &mut ImportReport, paths: &[PathBuf]) -> Result<()> {
    let yft = companions(paths).yft;
    let stem = stem_of(&yft);
    let model = if stem.to_ascii_lowercase().ends_with("_hi") { stem[..stem.len() - 3].to_string() } else { stem };
    take_metas(scene, rep, upfit_export::own_metas::read(&yft, &model, &metas_given(paths)).map_err(ImportError::Other)?);
    Ok(())
}

pub(crate) fn take_metas(scene: &mut Scene, rep: &mut ImportReport, c: upfit_export::own_metas::Carried) {
    rep.files.extend(c.files);
    rep.notes.extend(c.notes);
    rep.warnings.extend(c.warnings);
    scene.props.extend(c.props);
}

/// Sort the given paths by what their names say, without a look at the disk. A `_hi.yft` alone is the model.
pub(crate) fn sort_given(paths: &[PathBuf]) -> VehicleFiles {
    let mut f = by_name(paths);
    if f.yft.as_os_str().is_empty() {
        f.yft = f.hi.take().unwrap_or_default();
    }
    f
}

fn by_name(paths: &[PathBuf]) -> VehicleFiles {
    let mut f = VehicleFiles::default();
    let mut yfts: Vec<PathBuf> = Vec::new();
    for p in paths {
        let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let stem = stem_of(p).to_ascii_lowercase();
        match ext.as_str() {
            "ytd" if stem.ends_with("+hi") => f.ytd_hi = Some(p.clone()),
            "ytd" => f.ytd = Some(p.clone()),
            // the car's own data files ([`metas_given`])
            _ if is_meta(p) => {}
            _ => yfts.push(p.clone()),
        }
    }
    for p in &yfts {
        if stem_of(p).to_ascii_lowercase().ends_with("_hi") {
            f.hi = Some(p.clone());
        } else if f.yft.as_os_str().is_empty() {
            f.yft = p.clone();
        }
    }
    f
}

/// Work out the companion files: explicit paths win, else `<stem>_hi.yft`, `<stem>.ytd`,
/// `<stem>+hi.ytd` next to the model. Giving the `_hi.yft` alone opens its base file.
pub fn companions(paths: &[PathBuf]) -> VehicleFiles {
    let mut f = by_name(paths);
    if f.yft.as_os_str().is_empty() {
        if let Some(h) = f.hi.clone() {
            let s = stem_of(&h);
            let base = h.with_file_name(format!("{}.yft", &s[..s.len() - 3]));
            if base.is_file() {
                f.yft = base;
            } else {
                // only a _hi file: import it as the main file (its High becomes L0)
                f.yft = h;
                f.hi = None;
            }
        }
    }
    let stem = stem_of(&f.yft);
    let dir = f.yft.parent().map(Path::to_path_buf).unwrap_or_default();
    let base_stem = if stem.to_ascii_lowercase().ends_with("_hi") { stem[..stem.len() - 3].to_string() } else { stem.clone() };
    let near = |name: String| -> Option<PathBuf> {
        let p = dir.join(&name);
        if p.is_file() {
            return Some(p);
        }
        // case-insensitive lookup (game files are lower case, user copies often are not)
        std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).find(|e| e.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case(&name)).unwrap_or(false))
    };
    if f.hi.is_none() && !stem.to_ascii_lowercase().ends_with("_hi") {
        f.hi = near(format!("{base_stem}_hi.yft"));
    }
    if f.ytd.is_none() {
        f.ytd = near(format!("{base_stem}.ytd"));
    }
    if f.ytd_hi.is_none() {
        f.ytd_hi = near(format!("{base_stem}+hi.ytd"));
    }
    f
}

pub(crate) fn read_file(p: &Path) -> Result<Vec<u8>> {
    std::fs::read(p).map_err(|e| ImportError::Io { path: p.to_path_buf(), msg: e.to_string() })
}

/// Parse a game resource with clear refusals: wrong magic (encrypted / locked / not a GTA V
/// resource), wrong resource type, truncated or malformed data. Never panics.
pub fn parse_yft(p: &Path) -> Result<Yft> {
    parse_yft_bytes(p, &read_file(p)?)
}

/// [`parse_yft`] of bytes from anywhere; `p` is for messages. Every way into the importer ends here, so the author's lock is
/// asked for here and not where the bytes were found.
pub(crate) fn parse_yft_bytes(p: &Path, bytes: &[u8]) -> Result<Yft> {
    check_rsc(p, bytes, upfit_rage::versions::YFT, "yft")?;
    let res = guard(p, "yft", || Resource::from_bytes(bytes).map_err(|e| e.to_string()))?;
    // the author's permission comes before any geometry
    crate::permission::check_resource(bytes, &res).into_result(p)?;
    let y = guard(p, "yft", || Yft::from_resource(res).map_err(|e| e.to_string()))?;
    if y.fragment.drawable.is_none() {
        return Err(ImportError::Malformed { path: p.to_path_buf(), format: "yft", reason: "the fragment has no drawable (no geometry)".into() });
    }
    Ok(y)
}

pub fn parse_ytd(p: &Path) -> Result<Ytd> {
    parse_ytd_bytes(p, &read_file(p)?)
}

fn parse_ytd_bytes(p: &Path, bytes: &[u8]) -> Result<Ytd> {
    check_rsc(p, bytes, upfit_rage::versions::YTD, "ytd")?;
    guard(p, "ytd", || Ytd::read(bytes).map_err(|e| e.to_string()))
}

fn check_rsc(p: &Path, b: &[u8], version: u32, what: &'static str) -> Result<()> {
    if b.len() < 16 {
        if b.len() >= 4 && &b[0..4] != b"RSC7" {
            return Err(ImportError::Refused { path: p.to_path_buf(), reason: format!("not a GTA V resource (no RSC7 header): not a .{what}") });
        }
        return Err(ImportError::Malformed { path: p.to_path_buf(), format: what, reason: format!("file is only {} bytes (truncated)", b.len()) });
    }
    if &b[0..4] != b"RSC7" {
        return Err(ImportError::Refused {
            path: p.to_path_buf(),
            reason: format!("not an unpacked GTA V resource (no RSC7 header): the file is encrypted, damaged or not a .{what}; extract it again with an RPF tool"),
        });
    }
    let v = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    if v != version {
        return Err(ImportError::Refused { path: p.to_path_buf(), reason: format!("resource type {v} is not a .{what} (expected {version})") });
    }
    Ok(())
}

/// Run a decoder; a panic inside it (corrupt counts in a damaged file) becomes a refusal.
fn guard<T>(p: &Path, what: &'static str, f: impl FnOnce() -> std::result::Result<T, String>) -> Result<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(ImportError::Malformed { path: p.to_path_buf(), format: what, reason: e }),
        Err(_) => Err(ImportError::Malformed { path: p.to_path_buf(), format: what, reason: "corrupt data (decoder stopped)".into() }),
    }
}

/// Scene texture format string the exporter's `.ytd` builder understands.
pub fn format_string(f: TextureFormat) -> Option<&'static str> {
    Some(match f {
        TextureFormat::DXT1 => "DXT1",
        TextureFormat::DXT3 => "DXT3",
        TextureFormat::DXT5 => "DXT5",
        TextureFormat::ATI1 => "ATI1",
        TextureFormat::ATI2 => "ATI2",
        TextureFormat::BC7 => "DXGI:BC7_UNORM",
        TextureFormat::A8R8G8B8 => "D3D:A8R8G8B8",
        TextureFormat::X8R8G8B8 => "D3D:X8R8G8B8",
        TextureFormat::A8B8G8R8 => "DXGI:R8G8B8A8_UNORM",
        TextureFormat::A8 => "D3D:A8",
        TextureFormat::L8 => "D3D:L8",
        _ => return None,
    })
}

/// Shader name of a shader-name hash (vanilla template table, then the known-name list).
pub fn shader_name(hash: u32) -> Option<String> {
    let t = templates();
    if let Some(s) = t.t.shaders.iter().find(|s| s.hash == hash).and_then(|s| s.name.clone()) {
        return Some(s);
    }
    KNOWN_SHADER_NAMES.iter().find(|n| joaat(n) == hash).map(|s| s.to_string())
}

fn slot_of(sampler: &str) -> Option<TextureSlot> {
    Some(match sampler {
        "DiffuseSampler" | "PlateBgSampler" => TextureSlot::Diffuse,
        "DiffuseSampler2" => TextureSlot::Diffuse2,
        "BumpSampler" | "PlateBgBumpSampler" => TextureSlot::Normal,
        "SpecSampler" => TextureSlot::Specular,
        "DirtSampler" => TextureSlot::Dirt,
        _ => return None,
    })
}

/// Per (bone, level) geometry being assembled (GTA model space).
#[derive(Default)]
struct MeshBuild {
    pos: Vec<Vec3>,
    nrm: Vec<Vec3>,
    tan: Vec<[f32; 4]>,
    tan_ok: bool,
    col: [Vec<[u8; 4]>; 2],
    uvs: Vec<Vec<[f32; 2]>>,
    tris: Vec<([u32; 3], usize)>,
    ids: Vec<u8>,
    any_id_shader: bool,
    /// bit-exact vertex key -> index: copies of one vertex in several geometries (the exporter
    /// duplicates vertices at geometry splits) become one vertex again
    weld: HashMap<Vec<u32>, u32>,
}

struct Builder {
    rep: ImportReport,
    materials: Vec<Material>,
    mat_key: HashMap<String, usize>,
    meshes: BTreeMap<(usize, u8), MeshBuild>,
    child_drawable: Vec<bool>,
    world: Vec<(Quat, Vec3)>,
    mixed_bone_tris: usize,
    multi_weight_verts: usize,
    binormal_files: std::collections::BTreeSet<String>,
}

impl Builder {
    /// Scene material for a shader of one file (deduplicated across files by content).
    fn material(&mut self, sh: &upfit_rage::Shader) -> usize {
        let name = shader_name(sh.name_hash);
        let mut key = format!("{:08x}|{:08x}|{}", sh.name_hash, sh.file_name_hash, sh.render_bucket);
        for p in &sh.params {
            match &p.value {
                RageParam::Texture(t) => key.push_str(&format!("|{:08x}:t:{}", p.name_hash, t.as_ref().and_then(|t| t.name.clone()).unwrap_or_default())),
                RageParam::Vectors(v) => key.push_str(&format!("|{:08x}:{:?}", p.name_hash, v.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>())),
            }
        }
        if let Some(&i) = self.mat_key.get(&key) {
            return i;
        }
        let shader = name.clone().unwrap_or_else(|| format!("hash_{:08x}", sh.name_hash));
        if name.is_none() {
            self.rep.approx("shader", shader.clone(), "shader name unknown to Upfit: the exporter writes vehicle_mesh for it");
        } else if templates().shader(&shader).is_none() {
            self.rep.approx("shader", shader.clone(), "not in the vanilla vehicle shader table: the exporter writes vehicle_mesh for it");
        }
        let mut params = Vec::new();
        let mut textures = Vec::new();
        let mut diffuse = None;
        for p in &sh.params {
            let pname = upfit_export::material::param_name(p.name_hash);
            if pname.starts_with("hash_") {
                self.rep.approx("shader parameter", format!("{shader}.{pname}"), "parameter name unknown: the exporter writes the vanilla default value");
            }
            let value = match &p.value {
                RageParam::Texture(t) => {
                    let tn = t.as_ref().and_then(|t| t.name.clone()).filter(|n| !n.is_empty());
                    if let (Some(n), Some(slot)) = (&tn, slot_of(&pname)) {
                        if slot == TextureSlot::Diffuse && diffuse.is_none() {
                            diffuse = Some(n.clone());
                        }
                        textures.push(TextureRef { slot, texture: None, name: n.clone() });
                    }
                    ParamValue::Texture(tn)
                }
                RageParam::Vectors(v) => ParamValue::Vectors(v.clone()),
            };
            params.push(ShaderParam { name: pname, value });
        }
        // the exporter fills parameters missing from the file with the vanilla value
        if let Some(t) = templates().shader(&shader) {
            let have: Vec<u32> = sh.params.iter().map(|p| p.name_hash).collect();
            let missing = t.params.iter().filter(|p| !have.contains(&p.hash)).count();
            if missing > 0 {
                self.rep.approx("shader parameters", shader.clone(), format!("{missing} parameter(s) of the vanilla signature absent in the file: exported with vanilla defaults"));
            }
        }
        let preset = if shader == "vehicle_paint1" {
            upfit_export::material::PRESETS.iter().find(|x| joaat(x.2) == sh.file_name_hash).map(|x| x.0.to_string())
        } else {
            None
        };
        let short = shader.strip_prefix("vehicle_").unwrap_or(&shader).to_string();
        let base = match &diffuse {
            Some(d) => format!("{short}_{d}"),
            None => short,
        };
        let mut nm = base.clone();
        let mut k = 2;
        while self.materials.iter().any(|m| m.name.eq_ignore_ascii_case(&nm)) {
            nm = format!("{base}_{k}");
            k += 1;
        }
        let mut m = Material::named(nm);
        m.shader = Some(shader);
        m.shader_params = Some(params);
        m.preset = preset;
        m.textures = textures;
        self.materials.push(m);
        let i = self.materials.len() - 1;
        self.mat_key.insert(key, i);
        i
    }

    /// Add one drawable's LOD slot at scene LOD `level`. `child_bone` = bone of an unskinned
    /// child drawable (its geometry is relative to that bone).
    fn add_models(&mut self, d: &DrawableBase, slot: usize, level: u8, child_bone: Option<usize>, file: &str) {
        let shaders = d.shaders();
        let mut mat_of: HashMap<u16, usize> = HashMap::new();
        let used: std::collections::BTreeSet<u16> = d.lod_models(slot).iter().flat_map(|m| m.geometries.iter().map(|g| g.shader_index)).collect();
        for (i, sh) in shaders.iter().enumerate() {
            if used.contains(&(i as u16)) {
                let m = self.material(sh);
                mat_of.insert(i as u16, m);
            }
        }
        let nb = self.world.len();
        for model in d.lod_models(slot) {
            let skinned = model.has_skin() != 0;
            for (gi, g) in model.geometries.iter().enumerate() {
                let (Some(vb), Some(ib)) = (&g.vertex_buffer, &g.index_buffer) else { continue };
                if vb.decl.computed_stride() > vb.stride as usize || vb.data.len() < vb.vertex_count as usize * vb.stride as usize {
                    self.rep.warn(format!("{file}: geometry {gi} has an inconsistent vertex layout: skipped"));
                    continue;
                }
                let Some(&mat) = mat_of.get(&g.shader_index) else {
                    self.rep.warn(format!("{file}: geometry {gi} uses missing shader {}: skipped", g.shader_index));
                    continue;
                };
                let id_shader = self.materials[mat].shader.as_deref().is_some_and(upfit_export::mesh::alpha_is_id);
                let nv = vb.vertex_count as usize;
                let pos = vb.positions();
                let nrm = vb.read_attribute(3);
                let tan = vb.read_attribute(14);
                let c0 = vb.read_bytes4(4);
                let c1 = vb.read_bytes4(5);
                let uv_sets: Vec<Vec<[f32; 4]>> = (6..14).filter_map(|s| vb.read_attribute(s)).collect();
                if vb.decl.flags & (1 << 15) != 0 {
                    self.binormal_files.insert(file.to_string());
                }
                let idx = if skinned { vb.read_bytes4(2) } else { None };
                let wts = if skinned { vb.read_bytes4(1) } else { None };
                let bone_of = |v: usize| -> usize {
                    if let Some(b) = child_bone {
                        return b;
                    }
                    if !skinned {
                        return (model.bone_index() as usize).min(nb.saturating_sub(1));
                    }
                    let Some(ix) = &idx else { return 0 };
                    // D3DCOLOR order: the bone index of a rigid vehicle vertex is byte 2
                    let k = ix[v][2] as usize;
                    let b = g.bone_ids.get(k).map(|&b| b as usize).unwrap_or(k);
                    b.min(nb.saturating_sub(1))
                };
                if let Some(w) = &wts {
                    self.multi_weight_verts += w.iter().filter(|w| w[2] != 255).count();
                }
                let mut remap: HashMap<(usize, u16), u32> = HashMap::new();
                for t in ib.indices.chunks_exact(3) {
                    if t.iter().any(|&i| i as usize >= nv || i as usize >= pos.len()) {
                        self.rep.warn(format!("{file}: geometry {gi} has an index out of range: triangle skipped"));
                        continue;
                    }
                    let bone = bone_of(t[0] as usize);
                    if t.iter().any(|&i| bone_of(i as usize) != bone) {
                        self.mixed_bone_tris += 1;
                    }
                    let (bw_rot, bw_t) = if child_bone.is_some() { self.world[bone] } else { (Quat::IDENTITY, Vec3::ZERO) };
                    let mb = self.meshes.entry((bone, level)).or_insert_with(|| MeshBuild::default());
                    if id_shader {
                        mb.any_id_shader = true;
                    }
                    let mut tri = [0u32; 3];
                    for (k, &vi) in t.iter().enumerate() {
                        if let Some(&n) = remap.get(&(bone, vi)) {
                            tri[k] = n;
                            continue;
                        }
                        let v = vi as usize;
                        // converted attributes first; vertices equal after conversion are one
                        // vertex (the exporter duplicates them at geometry splits and the
                        // conversion is lossy only below float precision)
                        let p = bw_t + bw_rot * Vec3::from(pos[v]);
                        let nn = nrm.as_ref().map(|a| Vec3::new(a[v][0], a[v][1], a[v][2])).unwrap_or(Vec3::Z);
                        let nn = bw_rot * nn;
                        let nn = if nn.length_squared() > 1e-12 && nn.is_finite() { nn.normalize() } else { Vec3::Z };
                        let tg = tan.as_ref().map(|a| {
                            let tv = bw_rot * Vec3::new(a[v][0], a[v][1], a[v][2]);
                            [tv.x, tv.y, tv.z, if a[v][3] < 0.0 { -1.0 } else { 1.0 }]
                        });
                        // BGRA (D3DCOLOR) -> RGBA
                        let rgba = |c: &Option<Vec<[u8; 4]>>| c.as_ref().map(|c| [c[v][2], c[v][1], c[v][0], c[v][3]]).unwrap_or([255; 4]);
                        let (ca, cb) = (rgba(&c0), rgba(&c1));
                        let id = c0.as_ref().map(|c| c[v][3]).unwrap_or(0);
                        let uvv: Vec<[f32; 2]> = uv_sets.iter().map(|a| [a[v][0], a[v][1]]).collect();
                        let mut wkey: Vec<u32> = vec![mat as u32, u32::from_le_bytes(ca), u32::from_le_bytes(cb), uvv.len() as u32];
                        wkey.extend(p.to_array().iter().chain(nn.to_array().iter()).chain(tg.unwrap_or([9.0; 4]).iter()).map(|f| f.to_bits()));
                        wkey.extend(uvv.iter().flatten().map(|f| f.to_bits()));
                        if let Some(&n) = mb.weld.get(&wkey) {
                            remap.insert((bone, vi), n);
                            tri[k] = n;
                            continue;
                        }
                        let n = mb.pos.len() as u32;
                        mb.weld.insert(wkey, n);
                        remap.insert((bone, vi), n);
                        tri[k] = n;
                        mb.pos.push(p);
                        mb.nrm.push(nn);
                        if tg.is_some() {
                            mb.tan_ok = true;
                        }
                        mb.tan.push(tg.unwrap_or([1.0, 0.0, 0.0, 1.0]));
                        mb.col[0].push(ca);
                        mb.col[1].push(cb);
                        mb.ids.push(id);
                        // UV channels: pad to the widest geometry seen; a missing channel repeats
                        // the last present one (what the exporter writes for missing channels)
                        let n_sets = uvv.len().max(mb.uvs.len()).max(1);
                        let before = mb.pos.len() - 1;
                        while mb.uvs.len() < n_sets {
                            let fill = mb.uvs.last().cloned().unwrap_or_else(|| vec![[0.0, 0.0]; before]);
                            mb.uvs.push(fill);
                        }
                        for (c, set) in mb.uvs.iter_mut().enumerate() {
                            set.push(uvv.get(c).or(uvv.last()).copied().unwrap_or([0.0, 0.0]));
                        }
                    }
                    mb.tris.push((tri, mat));
                }
            }
        }
    }
}

/// Bone world poses (GTA space) from the local transforms, robust against bad parent links.
fn bone_worlds(bones: &[upfit_rage::drawable::Bone], rep: &mut ImportReport) -> Vec<(Quat, Vec3)> {
    let n = bones.len();
    let mut out: Vec<Option<(Quat, Vec3)>> = vec![None; n];
    fn rec(i: usize, b: &[upfit_rage::drawable::Bone], out: &mut [Option<(Quat, Vec3)>], depth: usize) -> (Quat, Vec3) {
        if let Some(w) = out[i] {
            return w;
        }
        let r = b[i].rotation;
        let q = Quat::from_xyzw(r[0], r[1], r[2], r[3]);
        let q = if q.length_squared() > 1e-8 && q.is_finite() { q.normalize() } else { Quat::IDENTITY };
        let t = Vec3::from(b[i].translation);
        let t = if t.is_finite() { t } else { Vec3::ZERO };
        let p = b[i].parent;
        let w = if p >= 0 && (p as usize) < b.len() && p as usize != i && depth < 256 {
            let (pq, pt) = rec(p as usize, b, out, depth + 1);
            ((pq * q).normalize(), pt + pq * t)
        } else {
            (q, t)
        };
        out[i] = Some(w);
        w
    }
    for i in 0..n {
        rec(i, bones, &mut out, 0);
    }
    if bones.iter().any(|b| (Vec3::from(b.scale) - Vec3::ONE).abs().max_element() > 1e-4) {
        rep.approx("bone scale", "", "bone scale is not stored (the exporter writes 1)");
    }
    out.into_iter().map(|w| w.unwrap_or((Quat::IDENTITY, Vec3::ZERO))).collect()
}

type ColInfo = (Option<Mesh>, Vec<u32>, f32, String);

/// Build the scene.
pub fn import(paths: &[PathBuf], options: &ImportOptions) -> Result<(Scene, ImportReport)> {
    import_with(paths, options, &crate::Progress::none())
}

/// [`import`] with progress and cancel.
pub fn import_with(paths: &[PathBuf], _options: &ImportOptions, progress: &crate::Progress) -> Result<(Scene, ImportReport)> {
    import_files(&companions(paths), &read_file, progress)
}

/// The import itself; `read` gets the bytes of a file.
pub(crate) fn import_files(files: &VehicleFiles, read: &dyn Fn(&Path) -> Result<Vec<u8>>, progress: &crate::Progress) -> Result<(Scene, ImportReport)> {
    let parse_yft = |p: &Path| parse_yft_bytes(p, &read(p)?);
    let parse_ytd = |p: &Path| parse_ytd_bytes(p, &read(p)?);
    let mut rep = ImportReport::default();
    let base = parse_yft(&files.yft)?;
    rep.files.push(files.yft.clone());
    let only_hi = stem_of(&files.yft).to_ascii_lowercase().ends_with("_hi");
    let hi = match &files.hi {
        Some(h) => match parse_yft(h) {
            Ok(y) => {
                rep.files.push(h.clone());
                Some(y)
            }
            // half a model is not an answer to a refusal: a locked _hi.yft stops the import
            Err(e @ (ImportError::Protected { .. } | ImportError::Unverified { .. })) => return Err(e),
            Err(e) => {
                rep.warn(format!("{e}: imported without L0 (the exporter will reuse L1 for _hi)"));
                None
            }
        },
        None => None,
    };
    let stem = stem_of(&files.yft);
    let name = if only_hi { stem[..stem.len() - 3].to_string() } else { stem.clone() };
    // corpus copies are named <pack>__<model>
    let name = name.rsplit("__").next().unwrap_or(&name).to_string();

    let d = base.fragment.drawable.as_ref().expect("checked in parse_yft");
    let bones = d.base.bones().to_vec();
    if bones.is_empty() {
        return Err(ImportError::Refused { path: files.yft.clone(), reason: "the fragment has no skeleton: not a vehicle".into() });
    }
    let skel = d.base.skeleton.as_ref().expect("bones exist");
    let world = bone_worlds(&bones, &mut rep);
    let mut b = Builder {
        rep,
        materials: Vec::new(),
        mat_key: HashMap::new(),
        meshes: BTreeMap::new(),
        child_drawable: vec![false; bones.len()],
        world: world.clone(),
        mixed_bone_tris: 0,
        multi_weight_verts: 0,
        binormal_files: Default::default(),
    };

    progress.step("geometry", 0.2)?;
    // ---- main drawable LODs
    let base_file = files.yft.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    for slot in 0..4 {
        let level = if only_hi {
            if slot == 0 {
                0
            } else {
                continue;
            }
        } else {
            slot as u8 + 1
        };
        b.add_models(&d.base, slot, level, None, &base_file);
    }
    if only_hi {
        b.rep.note("only a _hi.yft was given: its High LOD became L0; L1..L4 are empty (the exporter reuses L0 for them)");
    }
    let hname = files.hi.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(h) = &hi {
        let hd = h.fragment.drawable.as_ref().expect("checked");
        let hb = hd.base.bones();
        if hb.len() != bones.len() || hb.iter().zip(&bones).any(|(a, b)| a.name != b.name) {
            b.rep.warn("the _hi.yft skeleton differs from the base file: L0 geometry was matched by bone index".to_string());
        }
        b.add_models(&hd.base, 0, 0, None, &hname);
        for slot in 1..4 {
            let n: usize = hd.base.lod_models(slot).iter().map(|m| m.geometries.len()).sum();
            if n > 0 {
                b.rep.drop_item("LOD", format!("{hname} slot {slot}"), "a _hi.yft only feeds L0 (its High slot); lower slots of _hi are not imported");
            }
        }
    } else if !only_hi {
        b.rep.note("no _hi.yft: L0 is empty, the exporter reuses L1 for the _hi file");
    }

    progress.step("physics and collision", 0.5)?;
    // ---- physics: child drawables (wheels), collision, masses
    let tag_bone = |tag: u16| -> Option<usize> { skel.bone_by_tag(tag as u32).map(|i| i as usize).filter(|&i| i < bones.len()).or_else(|| bones.iter().position(|b| b.tag == tag)) };
    let mut col: BTreeMap<usize, ColInfo> = BTreeMap::new();
    let physics_lod = base.fragment.physics.as_ref().and_then(|g| g.lods[0].as_ref());
    if let Some(pl) = physics_lod {
        if base.fragment.physics.as_ref().is_some_and(|g| g.lods[1].is_some() || g.lods[2].is_some()) {
            b.rep.drop_item("physics LOD", "2/3", "only the first physics LOD is imported (vanilla vehicles use one)");
        }
        let comp = pl.archetype1.as_ref().and_then(|a| a.bound.as_ref()).or(pl.bound.as_ref());
        let comp_children = comp.map(|c| c.children()).unwrap_or(&[]);
        let hi_children = hi.as_ref().and_then(|h| h.fragment.physics.as_ref()).and_then(|g| g.lods[0].as_ref()).map(|l| l.children.as_slice()).unwrap_or(&[]);
        for (ci, child) in pl.children.iter().enumerate() {
            let Some(bone) = tag_bone(child.bone_tag) else {
                b.rep.drop_item("physics child", format!("#{ci} tag {}", child.bone_tag), "its bone tag is not in the skeleton");
                continue;
            };
            let bname = bones[bone].name.clone();
            // child drawables: base High/Med/Low(/VLow) -> L1..L4, _hi High -> L0
            if let Some(cd) = &child.drawable1 {
                if (0..4).any(|s| !cd.base.lod_models(s).is_empty()) {
                    if bname.starts_with("wheel_") {
                        b.child_drawable[bone] = true;
                    } else {
                        b.rep.approx("child drawable", bname.clone(), "geometry of a non-wheel physics child drawable is exported in the main model instead");
                    }
                    let mut cdb = cd.base.clone();
                    if cdb.shader_group.is_none() {
                        cdb.shader_group = d.base.shader_group.clone();
                    }
                    for slot in 0..4 {
                        if cdb.lod_models(slot).is_empty() || (only_hi && slot > 0) {
                            continue;
                        }
                        let level = if only_hi { 0 } else { slot as u8 + 1 };
                        if slot == 3 {
                            b.rep.approx("wheel LOD", bname.clone(), "child-drawable VLow imported as L4; the exporter writes wheels at High/Med/Low only");
                        }
                        b.add_models(&cdb, slot, level, Some(bone), &base_file);
                    }
                }
            }
            if child.drawable2.is_some() {
                b.rep.drop_item("damaged drawable", bname.clone(), "damaged-state child drawables are not imported");
            }
            if let (Some(hc), Some(h)) = (hi_children.get(ci), &hi) {
                if let Some(cd) = &hc.drawable1 {
                    if !cd.base.lod_models(0).is_empty() {
                        let mut cdb = cd.base.clone();
                        if cdb.shader_group.is_none() {
                            cdb.shader_group = h.fragment.drawable.as_ref().and_then(|x| x.base.shader_group.clone());
                        }
                        if bname.starts_with("wheel_") {
                            b.child_drawable[bone] = true;
                        }
                        b.add_models(&cdb, 0, 0, Some(bone), &hname);
                    }
                }
            }
            // collision bound of the child
            let mass = child.pristine_mass;
            if (child.damaged_mass - mass).abs() > 1e-3 {
                b.rep.approx("damaged mass", bname.clone(), "damaged mass is not stored (the exporter writes the pristine mass)");
            }
            let mut mesh: Option<Mesh> = None;
            let mut surf: Vec<u32> = Vec::new();
            let mut kind = String::from("none");
            if let Some(cc) = comp_children.get(ci) {
                let t = cc.transform1.unwrap_or([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
                let xf = |p: Vec3| -> Vec3 {
                    Vec3::new(t[3][0], t[3][1], t[3][2]) + Vec3::new(t[0][0], t[0][1], t[0][2]) * p.x + Vec3::new(t[1][0], t[1][1], t[1][2]) * p.y + Vec3::new(t[2][0], t[2][1], t[2][2]) * p.z
                };
                if let Some(bd) = &cc.bound {
                    let zm_inv = zm_world(world[bone].0, world[bone].1).inverse();
                    let to_local = |g: Vec3| zm_inv.transform_point3(from_gta(g));
                    let geom = match &bd.kind {
                        BoundKind::Geometry(g) => Some(g.as_ref()),
                        BoundKind::Bvh { geometry, .. } => Some(geometry.as_ref()),
                        _ => None,
                    };
                    if let Some(g) = geom {
                        kind = if matches!(bd.kind, BoundKind::Bvh { .. }) { "bvh".into() } else { "geometry".into() };
                        let c = Vec3::from(g.center_geom);
                        let verts: Vec<Vec3> = g.vertices().into_iter().map(|v| to_local(xf(c + Vec3::from(v)))).collect();
                        let mut idx = Vec::new();
                        let (mut other, mut odd_mat) = (0usize, 0usize);
                        for (pi, poly) in g.polygons.iter().enumerate() {
                            match poly {
                                BoundPolygon::Triangle { v, .. } if v.iter().all(|&k| (k as usize) < verts.len()) => {
                                    // the exporter reverses the winding (reflection): reverse back
                                    idx.extend_from_slice(&[v[0] as u32, v[2] as u32, v[1] as u32]);
                                    let mi = g.polygon_material_indices.get(pi).copied().unwrap_or(0) as usize;
                                    let w = g.materials.get(mi).copied().unwrap_or(0x74);
                                    let s = Surface::new((w & 0xFF) as u8, (((w >> 24) & 0xFF) | (((w >> 32) & 0xFF) << 8)) as u16);
                                    if s.record() != w {
                                        odd_mat += 1;
                                    }
                                    surf.push(if s.id == 0 { Surface::new(116, s.flags).word() } else { s.word() });
                                }
                                _ => other += 1,
                            }
                        }
                        if other > 0 {
                            b.rep.drop_item("collision primitives", bname.clone(), format!("{other} non-triangle collision polygon(s) (spheres / capsules / boxes / cylinders) not imported"));
                        }
                        if odd_mat > 0 {
                            b.rep.approx("collision material", bname.clone(), format!("{odd_mat} triangle(s) carry material bits beyond id + flags (procedural / room ids): dropped"));
                        }
                        if !idx.is_empty() {
                            mesh = Some(Mesh {
                                name: format!("{bname} [COL]"),
                                positions: verts.iter().map(|v| v.to_array()).collect(),
                                submeshes: vec![SubMesh { material: 0, start: 0, count: idx.len() as u32 }],
                                indices: idx,
                                ..Default::default()
                            });
                        }
                    } else if matches!(bd.kind, BoundKind::Box) && !bname.starts_with("wheel_") {
                        kind = "box".into();
                        let h = &bd.header;
                        let (mn, mx) = (Vec3::from(h.box_min), Vec3::from(h.box_max));
                        let corners: Vec<Vec3> = (0..8)
                            .map(|k| Vec3::new(if k & 1 != 0 { mx.x } else { mn.x }, if k & 2 != 0 { mx.y } else { mn.y }, if k & 4 != 0 { mx.z } else { mn.z }))
                            .map(|p| to_local(xf(p)))
                            .collect();
                        // 12 outward triangles in GTA winding, reversed for the scene
                        let gta: [[u32; 3]; 12] = [[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]];
                        let idx: Vec<u32> = gta.iter().flat_map(|t| [t[0], t[2], t[1]]).collect();
                        let id = if h.material_index == 0 { 116 } else { h.material_index };
                        surf = vec![Surface::new(id, 0).word(); 12];
                        mesh = Some(Mesh {
                            name: format!("{bname} [COL]"),
                            positions: corners.iter().map(|v| v.to_array()).collect(),
                            submeshes: vec![SubMesh { material: 0, start: 0, count: idx.len() as u32 }],
                            indices: idx,
                            ..Default::default()
                        });
                        if bname != "chassis_dummy" {
                            b.rep.approx("collision box", bname.clone(), "box bound imported as a 12-triangle [COL] mesh: the exporter writes it as a geometry bound");
                        }
                    } else {
                        kind = format!("{:?}", bd.header.bound_type).to_lowercase();
                        if !bname.starts_with("wheel_") {
                            b.rep.drop_item("collision shape", bname.clone(), format!("{kind} bound not imported (only its mass): the exporter builds a box from the part's mesh"));
                        }
                    }
                }
            }
            match col.get_mut(&bone) {
                Some(prev) => {
                    // several physics children on one bone: the exporter makes one child per
                    // part, so their bounds are merged into one [COL] mesh and masses summed
                    b.rep.approx("physics child", bname.clone(), "several physics children on this bone were merged into one (bounds merged, masses summed)");
                    prev.2 += mass;
                    if let Some(m) = mesh {
                        match &mut prev.0 {
                            Some(pm) => {
                                let off = pm.positions.len() as u32;
                                pm.positions.extend(m.positions);
                                pm.indices.extend(m.indices.iter().map(|i| i + off));
                                pm.submeshes[0].count = pm.indices.len() as u32;
                                prev.1.extend(surf);
                            }
                            None => {
                                prev.0 = Some(m);
                                prev.1 = surf;
                                prev.3 = kind;
                            }
                        }
                    }
                }
                None => {
                    col.insert(bone, (mesh, surf, mass, kind));
                }
            }
        }
        if !pl.groups.is_empty() {
            b.rep.approx(
                "physics groups",
                format!("{} groups", pl.groups.len()),
                "strength, damage health and force values are not stored: the exporter writes its own constants and rebuilds the group tree from the bone hierarchy",
            );
        }
        if pl.articulated_body.is_some() {
            b.rep.approx("articulated body", "", "rebuilt by the exporter from the joint limits");
        }
    } else {
        b.rep.warn("the fragment has no physics: no collision imported (the exporter builds boxes)".to_string());
    }
    if base.fragment.vehicle_glass_windows.is_some() {
        b.rep.approx("glass windows", "VehicleGlassWindows", "breakable-glass data is regenerated by the exporter from the glass parts, in a simple form; the original shatter maps are not kept");
    }
    if !base.fragment.lights.is_empty() {
        b.rep.drop_item("light attributes", format!("{} lights", base.fragment.lights.len()), "fragment light attributes are not exported by Upfit yet");
    }
    let extra_drawables = base.fragment.drawable_array.iter().flatten().count();
    if extra_drawables > 0 {
        b.rep.drop_item("extra drawables", format!("{extra_drawables}"), "the fragment's drawable array (alternate drawables) is not imported");
    }
    if base.fragment.drawable_cloth.is_some() || base.fragment.cloths_count > 0 {
        b.rep.drop_item("cloth", "", "cloth simulation drawables are not imported");
    }
    if b.mixed_bone_tris > 0 {
        b.rep.approx("skinning", format!("{} triangles", b.mixed_bone_tris), "triangles whose corners sit on different bones were given to the first corner's bone");
    }
    if b.multi_weight_verts > 0 {
        b.rep.approx("skinning", format!("{} vertices", b.multi_weight_verts), "blend weights other than one full bone are not stored (vehicles are rigid)");
    }
    if !b.binormal_files.is_empty() {
        b.rep.approx("vertex binormals", b.binormal_files.iter().cloned().collect::<Vec<_>>().join(", "), "binormals are not stored (the exporter writes its shader's layout)");
    }

    // ---- joints
    let mut joints: HashMap<usize, String> = HashMap::new();
    if let Some(j) = &d.base.joints {
        for rec in &j.rotation_limits {
            let bb = &rec.bytes;
            if bb.len() < 0x74 {
                continue;
            }
            let f = |o: usize| f32::from_le_bytes([bb[o], bb[o + 1], bb[o + 2], bb[o + 3]]);
            let tag = u32::from_le_bytes([bb[8], bb[9], bb[10], bb[11]]);
            let Some(bone) = tag_bone(tag as u16) else { continue };
            let mn = [f(0x5C), f(0x60), f(0x64)];
            let mx = [f(0x68), f(0x6C), f(0x70)];
            if (0..3).filter(|&k| (mx[k] - mn[k]).abs() > 1e-7).count() > 1 {
                b.rep.approx("joint", bones[bone].name.clone(), "the limit opens on several axes: only the first axis is kept");
            }
            let v = match upfit_scene::joint::JointLimit::from_radians(mn, mx) {
                Some(l) => l.format(),
                None => "none".into(),
            };
            joints.insert(bone, v);
        }
        // sliding parts
        for rec in &j.translation_limits {
            let bb = &rec.bytes;
            if bb.len() < 0x3C {
                continue;
            }
            let f = |o: usize| f32::from_le_bytes([bb[o], bb[o + 1], bb[o + 2], bb[o + 3]]);
            let Some(bone) = tag_bone(u16::from_le_bytes([bb[8], bb[9]])) else { continue };
            let (mn, mx) = ([f(0x20), f(0x24), f(0x28)], [f(0x30), f(0x34), f(0x38)]);
            if (0..3).filter(|&k| (mx[k] - mn[k]).abs() > 1e-7).count() > 1 {
                b.rep.approx("joint", bones[bone].name.clone(), "the slide opens along several axes: only the first axis is kept");
            }
            if joints.get(&bone).is_some_and(|v| v != "none") {
                b.rep.drop_item("joint translation limits", bones[bone].name.clone(), "the part turns and slides: only the rotation is kept");
                continue;
            }
            if let Some(l) = upfit_scene::joint::SlideLimit::from_metres(mn, mx) {
                joints.insert(bone, l.format());
            }
        }
    }

    progress.step("textures", 0.7)?;
    // ---- textures
    let mut textures: Vec<Texture> = Vec::new();
    let mut tex_index: HashMap<String, usize> = HashMap::new();
    let dict_name = format!("{name}.ytd");
    let mut add_dict = |dict: &upfit_rage::TextureDictionary, prefer: bool, rep: &mut ImportReport| {
        for t in &dict.textures {
            let key = t.name().to_ascii_lowercase();
            if let Some(&i) = tex_index.get(&key) {
                if prefer {
                    textures[i] = scene_texture(t, &dict_name, rep);
                }
                continue;
            }
            tex_index.insert(key, textures.len());
            textures.push(scene_texture(t, &dict_name, rep));
        }
    };
    if let Some(p) = &files.ytd {
        match parse_ytd(p) {
            Ok(y) => {
                b.rep.files.push(p.clone());
                add_dict(&y.dictionary, false, &mut b.rep);
            }
            Err(e) => b.rep.warn(format!("{e}: textures from it are missing")),
        }
    }
    if let Some(p) = &files.ytd_hi {
        match parse_ytd(p) {
            Ok(y) => {
                b.rep.files.push(p.clone());
                let n = y.dictionary.textures.len();
                add_dict(&y.dictionary, true, &mut b.rep);
                b.rep.note(format!("+hi.ytd: {n} full-size texture(s) replace their half-size base copies (the exporter splits them again)"));
            }
            Err(e) => b.rep.warn(format!("{e}: high-resolution textures from it are missing")),
        }
    }
    for dr in std::iter::once(d).chain(hi.as_ref().and_then(|h| h.fragment.drawable.as_ref())) {
        if let Some(txd) = dr.base.shader_group.as_ref().and_then(|g| g.texture_dictionary.as_ref()) {
            b.rep.note("a .yft embeds a texture dictionary: its textures were imported (the exporter writes them into the .ytd)");
            add_dict(txd, false, &mut b.rep);
        }
    }
    let mut unresolved = std::collections::BTreeSet::new();
    for m in &mut b.materials {
        for tr in &mut m.textures {
            tr.texture = tex_index.get(&tr.name.to_ascii_lowercase()).copied();
            if tr.texture.is_none() {
                unresolved.insert(tr.name.clone());
            }
        }
    }
    if !unresolved.is_empty() {
        b.rep.note(format!(
            "{} texture name(s) are not in the vehicle's own dictionaries (shared game dictionaries such as vehshare, or missing): kept as references: {}",
            unresolved.len(),
            unresolved.iter().take(12).cloned().collect::<Vec<_>>().join(", ")
        ));
    }

    progress.step("building the scene", 0.9)?;
    // ---- assemble the scene
    let mut scene = Scene { name: name.clone(), space: Space::ZModeler, ..Default::default() };
    scene.textures = textures;
    scene.materials = std::mem::take(&mut b.materials);
    let mut col_mat: Option<usize> = None;
    let layer = scene.add_node(Node::new("Layer 0", NodeKind::Layer), None);
    let root = scene.add_node(Node::new(name.clone(), NodeKind::Group), Some(layer));
    let nb = bones.len();
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); nb];
    let mut tops = Vec::new();
    for (i, bo) in bones.iter().enumerate() {
        let p = bo.parent;
        if p >= 0 && (p as usize) < nb && p as usize != i {
            kids[p as usize].push(i);
        } else {
            tops.push(i);
        }
    }
    if tops.len() != 1 {
        b.rep.warn(format!("the skeleton has {} root bones: the exporter inserts a synthetic chassis root", tops.len()));
    }
    let mut placed = vec![false; nb];
    let zm: Vec<Mat4> = world.iter().map(|(q, t)| zm_world(*q, *t)).collect();
    let tpl = templates();
    let mut lod_counts = [0usize; 5];
    let mut odd_names = Vec::new();
    let mut jointed = 0usize;
    let mut stack: Vec<(usize, usize, Option<usize>)> = tops.iter().rev().map(|&t| (t, root, None)).collect();
    while let Some((bi, parent_node, parent_bone)) = stack.pop() {
        if placed[bi] {
            continue;
        }
        placed[bi] = true;
        let bo = &bones[bi];
        let has_geom = (0..5u8).any(|l| b.meshes.contains_key(&(bi, l)));
        let colinfo = col.get(&bi);
        let has_col_mesh = colinfo.is_some_and(|c| c.0.is_some());
        let kind = if has_geom || has_col_mesh { NodeKind::Compound } else { NodeKind::Dummy };
        let nm = if b.child_drawable[bi] { format!("[{}]", bo.name) } else { bo.name.clone() };
        let normal = bo.name.trim().to_ascii_lowercase().replace(' ', "_");
        if normal != bo.name || (kind == NodeKind::Compound && upfit_export::rig::clean_name(&bo.name) != bo.name) {
            odd_names.push(bo.name.clone());
        }
        let mut node = Node::new(nm, kind);
        let parent_w = parent_bone.map(|p| zm[p]).unwrap_or(Mat4::IDENTITY);
        node.local = parent_w.inverse() * zm[bi];
        // bone tag / flags the exporter would not reproduce on its own
        let is_root = parent_bone.is_none() && Some(&bi) == tops.first();
        let rule_name = if kind == NodeKind::Dummy { normal.replace(['[', ']'], "") } else { upfit_export::rig::clean_name(&bo.name) };
        let tag_rule = if is_root { 0 } else { upfit_export::rig::bone_tag(&rule_name) };
        if bo.tag != tag_rule {
            node.props.push((upfit_scene::edit_rig::PROP_BONE_TAG.into(), bo.tag.to_string()));
        }
        let slides = joints.get(&bi).is_some_and(|j| j.starts_with("slide"));
        let has_joint = !slides && joints.get(&bi).is_some_and(|j| j != "none");
        let def = tpl.bone_flags(&bo.name).unwrap_or(if is_root { 0x1077 } else { 0x7 }) & !0x8;
        let expect = def | if slides { upfit_scene::joint::SLIDE_BONE_FLAGS } else if has_joint { 0x8 } else { 0 };
        if bo.flags != expect {
            node.props.push((upfit_scene::edit_rig::PROP_BONE_FLAGS.into(), format!("{:#x}", bo.flags)));
        }
        if let Some(j) = joints.get(&bi) {
            node.props.push((upfit_scene::joint::PROP_JOINT.into(), j.clone()));
            jointed += 1;
        } else if upfit_scene::joint::vanilla_default(&bo.name.to_ascii_lowercase()).is_some() {
            node.props.push((upfit_scene::joint::PROP_JOINT.into(), "none".into()));
        }
        let me = scene.add_node(node, Some(parent_node));
        let inv = zm[bi].inverse();
        for lvl in 0..5u8 {
            let Some(mb) = b.meshes.remove(&(bi, lvl)) else { continue };
            let (mesh, ids) = finish_mesh(mb, &format!("{}_L{lvl}", bo.name), inv);
            lod_counts[lvl as usize] += mesh.triangle_count();
            let mut sn = Node::new(format!("{}_L{lvl}", bo.name), NodeKind::Mesh);
            sn.lod = Some(LodSlot::from_mask(1 << lvl));
            if let Some(ids) = ids {
                sn.props.push((VERTEX_ID_PROP.into(), encode_runs(&ids)));
            }
            scene.meshes.push(mesh);
            sn.mesh = Some(scene.meshes.len() - 1);
            scene.add_node(sn, Some(me));
        }
        if let Some((cm, surf, mass, kind_s)) = col.get(&bi) {
            let mut cn = Node::new(format!("{} [COL]", bo.name), if cm.is_some() { NodeKind::Mesh } else { NodeKind::Dummy });
            cn.props.push(("Mass".into(), format!("{}", mass / ZMOD_MASS_SCALE)));
            cn.props.push(("upfit.import.bound".into(), kind_s.clone()));
            if let Some(m) = cm {
                let ci = *col_mat.get_or_insert_with(|| {
                    let mut m = Material::named("collision");
                    m.base_color = Some([0.9, 0.4, 0.1, 1.0]);
                    scene.materials.push(m);
                    scene.materials.len() - 1
                });
                let mut m = m.clone();
                for s in &mut m.submeshes {
                    s.material = ci;
                }
                cn.props.push((COL_SURFACE_PROP.into(), encode_runs(surf)));
                scene.meshes.push(m);
                cn.mesh = Some(scene.meshes.len() - 1);
            }
            if kind == NodeKind::Compound {
                cn.lod = Some(LodSlot::from_mask(32));
            }
            scene.add_node(cn, Some(me));
        }
        for &k in kids[bi].iter().rev() {
            stack.push((k, me, Some(bi)));
        }
    }
    let unplaced = placed.iter().filter(|p| !**p).count();
    if unplaced > 0 {
        b.rep.drop_item("bones", format!("{unplaced}"), "bones in a parent cycle were not placed");
    }
    if !b.meshes.is_empty() {
        b.rep.drop_item("geometry", format!("{} meshes", b.meshes.len()), "geometry of bones that could not be placed");
    }
    if !odd_names.is_empty() {
        b.rep.approx(
            "bone names",
            odd_names.join(", "),
            "names with upper case, spaces or an _L0.._L4 ending on a part are normalised by the exporter (lower case, no LOD suffix on parts)",
        );
    }
    let mut rep = b.rep;
    rep.counts.bones = nb;
    rep.note(format!(
        "{nb} bones, {} materials, {} textures, triangles per LOD L0..L4: {:?}, {} joint limit(s)",
        scene.materials.len(),
        scene.textures.len(),
        lod_counts,
        jointed
    ));
    Ok((scene, rep))
}

fn scene_texture(t: &RageTexture, dict: &str, rep: &mut ImportReport) -> Texture {
    let fmt = format_string(t.format);
    if fmt.is_none() {
        rep.drop_item("texture pixels", t.name().to_string(), format!("format {} is not supported by the exporter: kept as a name only", t.format.name()));
    } else if t.format == TextureFormat::A8R8G8B8 || t.format == TextureFormat::X8R8G8B8 || t.format == TextureFormat::A8B8G8R8 {
        rep.approx("texture", t.name().to_string(), "uncompressed texture: the exporter re-encodes it as BC1/BC3 (vanilla envelope)");
    }
    Texture {
        name: t.name().to_string(),
        dds: fmt.map(|_| t.to_dds()),
        width: t.width as u32,
        height: t.height as u32,
        mip_levels: t.levels as u32,
        format: fmt.map(str::to_string).unwrap_or_else(|| t.format.name()),
        dictionary: dict.to_string(),
        source_id: None,
    }
}

/// Run-length `count:hex` list (same text as the z3d importer's `encode_runs`).
pub fn encode_runs(v: &[u32]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < v.len() {
        let mut j = i;
        while j < v.len() && v[j] == v[i] {
            j += 1;
        }
        out.push(format!("{}:{:x}", j - i, v[i]));
        i = j;
    }
    out.join(",")
}

/// (mesh in the bone's local ZModeler frame, per-vertex IDs when an ID shader draws it)
fn finish_mesh(mb: MeshBuild, name: &str, inv: Mat4) -> (Mesh, Option<Vec<u32>>) {
    let n = mb.pos.len();
    let positions: Vec<[f32; 3]> = mb.pos.iter().map(|p| inv.transform_point3(from_gta(*p)).to_array()).collect();
    let normals: Vec<[f32; 3]> = mb
        .nrm
        .iter()
        .map(|v| {
            let t = inv.transform_vector3(from_gta(*v));
            if t.length_squared() > 1e-12 && t.is_finite() {
                t.normalize().to_array()
            } else {
                [0.0, 1.0, 0.0]
            }
        })
        .collect();
    let tangents = mb.tan_ok.then(|| {
        mb.tan
            .iter()
            .map(|t| {
                let v = inv.transform_vector3(from_gta(Vec3::new(t[0], t[1], t[2])));
                let v = if v.length_squared() > 1e-12 { v.normalize() } else { Vec3::X };
                // the reflection flips handedness (inverse of the exporter's -sign)
                [v.x, v.y, v.z, -t[3].signum()]
            })
            .collect()
    });
    let mut by_mat: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    for (t, m) in &mb.tris {
        // the exporter reverses triangles (reflection): reverse back
        by_mat.entry(*m).or_default().extend_from_slice(&[t[0], t[2], t[1]]);
    }
    let mut indices = Vec::new();
    let mut submeshes = Vec::new();
    for (m, idx) in by_mat {
        submeshes.push(SubMesh { material: m, start: indices.len() as u32, count: idx.len() as u32 });
        indices.extend(idx);
    }
    let ids = mb.any_id_shader.then(|| mb.ids.iter().map(|&x| x as u32).collect());
    let [c0, c1] = mb.col;
    let mesh = Mesh {
        name: name.to_string(),
        positions,
        normals: Some(normals),
        tangents,
        uvs: mb.uvs.into_iter().filter(|u| u.len() == n).collect(),
        colors: vec![c0, c1],
        indices,
        submeshes,
        source_id: None,
    };
    (mesh, ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_garbage_without_panicking() {
        let dir = std::env::temp_dir().join(format!("upfit_import_yft_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("bad.yft");
        std::fs::write(&p, b"this is not a resource at all......").unwrap();
        assert!(matches!(import(&[p.clone()], &ImportOptions::default()), Err(ImportError::Refused { .. })));
        std::fs::write(&p, b"RSC7").unwrap();
        assert!(matches!(import(&[p.clone()], &ImportOptions::default()), Err(ImportError::Malformed { .. })));
        let mut b = b"RSC7".to_vec();
        b.extend_from_slice(&162u32.to_le_bytes());
        b.extend_from_slice(&[0x10, 0, 0, 0, 0, 0, 0, 0]);
        b.extend(std::iter::repeat_n(0xAB, 300));
        std::fs::write(&p, &b).unwrap();
        assert!(import(&[p.clone()], &ImportOptions::default()).is_err());
        let mut t = b"RSC7".to_vec();
        t.extend_from_slice(&13u32.to_le_bytes());
        t.extend_from_slice(&[0; 32]);
        std::fs::write(&p, &t).unwrap();
        assert!(matches!(import(&[p.clone()], &ImportOptions::default()), Err(ImportError::Refused { .. })));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn companion_names() {
        let f = companions(&[PathBuf::from("x/car.yft"), PathBuf::from("x/car_hi.yft"), PathBuf::from("x/car+hi.ytd")]);
        assert_eq!(f.yft, PathBuf::from("x/car.yft"));
        assert_eq!(f.hi, Some(PathBuf::from("x/car_hi.yft")));
        assert_eq!(f.ytd_hi, Some(PathBuf::from("x/car+hi.ytd")));
    }
}
