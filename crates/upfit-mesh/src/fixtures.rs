//! Small synthetic meshes / scenes for tests (here, in the CLI and in the app).

use glam::Vec3;
use glam::{Mat4, Quat};
use upfit_scene::{LodSlot, Material, Mesh, Node, NodeKind, Scene, SubMesh};

/// Unit cube (-1..1) as 6 sides x 4 render vertices = 24 vertices, 12 triangles, outward
/// winding (counter-clockwise seen from outside). Every side has its own flat normal (hard box
/// edges), its own UV square (UV seams everywhere), two colour sets and a tangent. Side 0 (+X,
/// faces 0-1) uses material 1 (sub-mesh 0), the other sides material 0 (sub-mesh 1).
pub fn cube_split() -> Mesh {
    let dirs = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z];
    let mut m = Mesh { name: "cube".into(), normals: Some(Vec::new()), tangents: Some(Vec::new()), uvs: vec![Vec::new(), Vec::new()], colors: vec![Vec::new(), Vec::new()], ..Default::default() };
    for (s, n) in dirs.iter().enumerate() {
        let u = if n.x.abs() > 0.5 { Vec3::Y } else { Vec3::X };
        let v = n.cross(u);
        let u = v.cross(*n);
        let base = m.positions.len() as u32;
        for (k, (a, b)) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].into_iter().enumerate() {
            let p = *n + u * a + v * b;
            m.positions.push(p.to_array());
            m.normals.as_mut().unwrap().push(n.to_array());
            m.tangents.as_mut().unwrap().push([u.x, u.y, u.z, 1.0]);
            m.uvs[0].push([(a + 1.0) * 0.5, (b + 1.0) * 0.5]);
            m.uvs[1].push([s as f32 * 0.1 + k as f32 * 0.01, 0.5]);
            m.colors[0].push([s as u8 * 40, k as u8 * 60, 7, 255]);
            m.colors[1].push([9, 9, s as u8, k as u8]);
        }
        m.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    m.submeshes = vec![SubMesh { material: 1, start: 0, count: 6 }, SubMesh { material: 0, start: 6, count: 30 }];
    m
}

/// A flat strip of `n` quads along +X in the XZ plane (normal +Y), 2 triangles per quad, with a
/// UV seam in the middle: the column of vertices at quad `n / 2` is duplicated (same position and
/// normal, different UV), so it is ONE logical column but two render columns. Vertex ids prop
/// (light ids) are attached by [`strip_scene`].
pub fn strip(n: usize) -> Mesh {
    let mut m = Mesh { name: "strip".into(), normals: Some(Vec::new()), uvs: vec![Vec::new()], colors: vec![Vec::new()], ..Default::default() };
    let seam = n / 2;
    // columns 0..=n; column `seam` exists twice
    let mut col_ids: Vec<[u32; 2]> = Vec::new(); // (left-side id, right-side id) per column, rows 0/1 packed as id, id+1
    for c in 0..=n {
        let mut make = |uoff: f32| {
            let id = m.positions.len() as u32;
            for r in 0..2 {
                m.positions.push([c as f32, 0.0, r as f32]);
                m.normals.as_mut().unwrap().push([0.0, 1.0, 0.0]);
                m.uvs[0].push([c as f32 * 0.1 + uoff, r as f32]);
                m.colors[0].push([c as u8, r as u8, 0, 255]);
            }
            id
        };
        let a = make(0.0);
        let b = if c == seam { make(0.5) } else { a };
        col_ids.push([a, b]);
    }
    for q in 0..n {
        let l = col_ids[q][1];
        let r = col_ids[q + 1][0];
        // (l,r) at z=0 -> ids l, r ; z=1 -> l+1, r+1 ; normal +Y: CCW seen from above (+Y)
        m.indices.extend([l, l + 1, r, r, l + 1, r + 1]);
    }
    let count = m.indices.len() as u32;
    m.submeshes = vec![SubMesh { material: 0, start: 0, count }];
    m
}

/// Scene with one mesh node per mesh under a group root (node 0 = root, nodes 1.. = meshes);
/// two materials. Node 1 gets an `upfit.vertex_ids` prop (id = vertex index % 5).
pub fn scene_with(meshes: Vec<Mesh>) -> Scene {
    let mut s = Scene { name: "fixture".into(), ..Default::default() };
    s.materials.push(Material::named("paint"));
    s.materials.push(Material::named("glass"));
    let root = s.add_node(Node::new("root", NodeKind::Group), None);
    for (k, m) in meshes.into_iter().enumerate() {
        let nv = m.positions.len();
        let mut n = Node::new(if m.name.is_empty() { format!("mesh{k}") } else { m.name.clone() }, NodeKind::Mesh);
        n.mesh = Some(s.meshes.len());
        if k == 0 {
            let ids: Vec<u32> = (0..nv as u32).map(|v| v % 5).collect();
            n.props.push((crate::build::VERTEX_ID_PROP.to_string(), upfit_scene::edit_collision::encode_runs(&ids)));
        }
        s.meshes.push(m);
        s.add_node(n, Some(root));
    }
    s
}

/// Cube scene (node 1 = cube).
pub fn cube_scene() -> Scene {
    scene_with(vec![cube_split()])
}

/// Strip scene (node 1 = strip of `n` quads).
pub fn strip_scene(n: usize) -> Scene {
    scene_with(vec![strip(n)])
}

fn scaled_cube(scale: Vec3, offset: Vec3) -> Mesh {
    let mut m = cube_split();
    for p in &mut m.positions {
        *p = (Vec3::from(*p) * scale + offset).to_array();
    }
    m
}

fn add_mesh(s: &mut Scene, name: &str, kind: NodeKind, mesh: Mesh, parent: Option<usize>, local: Mat4) -> usize {
    let mut n = Node::new(name, kind);
    n.mesh = Some(s.meshes.len());
    n.local = local;
    s.meshes.push(mesh);
    s.add_node(n, parent)
}

/// Synthetic vehicle for local-axis tests: chassis (rotated + scaled dummy) with: bonnet compound (L0, L1, [COL] slots + a handle dummy
/// child), a door with a hinge joint and a window child, a siren lens, two nodes sharing a mesh,
/// a wheel.
pub fn vehicle_scene() -> Scene {
    let mut s = Scene { name: "synthetic".into(), ..Default::default() };
    s.materials.push(Material::named("paint"));
    s.materials.push(Material::named("glass"));
    let mut ch = Node::new("chassis", NodeKind::Dummy);
    ch.local = Mat4::from_scale_rotation_translation(Vec3::splat(1.0), Quat::from_rotation_y(0.2), Vec3::new(0.1, 0.4, -0.3));
    let chassis = s.add_node(ch, None);
    // bonnet compound
    let mut b = Node::new("bonnet", NodeKind::Compound);
    b.local = Mat4::from_rotation_translation(Quat::from_rotation_x(-0.15), Vec3::new(0.0, 0.9, -1.4));
    let bonnet = s.add_node(b, Some(chassis));
    for (name, mask, scale) in [("bonnet_L0", 1u32, 1.0f32), ("bonnet_L1", 2, 0.98), ("bonnet [COL]", 32, 1.02)] {
        let i = add_mesh(&mut s, name, NodeKind::Mesh, scaled_cube(Vec3::new(0.8, 0.05, 0.6) * scale, Vec3::new(0.05, 0.1, -0.55)), Some(bonnet), Mat4::IDENTITY);
        s.nodes[i].lod = Some(LodSlot::from_mask(mask));
        if mask == 32 {
            s.nodes[i].props.push(("upfit.col_surfaces".into(), "12:00070000".into()));
        }
    }
    let mut h = Node::new("bonnet_handle", NodeKind::Dummy);
    h.local = Mat4::from_translation(Vec3::new(0.0, 0.12, -1.0));
    s.add_node(h, Some(bonnet));
    // door with a hinge and a window child
    let door = add_mesh(&mut s, "door_dside_f", NodeKind::Mesh, scaled_cube(Vec3::new(0.05, 0.5, 0.55), Vec3::new(0.0, 0.0, 0.55)), Some(chassis), Mat4::from_translation(Vec3::new(0.9, 0.6, -0.8)));
    s.nodes[door].props.push((upfit_scene::joint::PROP_JOINT.into(), "Z,-72,0".into()));
    add_mesh(&mut s, "window_lf", NodeKind::Mesh, scaled_cube(Vec3::new(0.01, 0.2, 0.4), Vec3::ZERO), Some(door), Mat4::from_translation(Vec3::new(-0.02, 0.6, 0.5)));
    // siren lens, rotated
    let si = add_mesh(&mut s, "siren1", NodeKind::Mesh, scaled_cube(Vec3::splat(0.04), Vec3::new(0.01, 0.0, 0.02)), Some(chassis), Mat4::from_rotation_translation(Quat::from_rotation_z(0.7), Vec3::new(0.3, 1.6, 0.0)));
    s.nodes[si].props.push(("upfit.light_id".into(), "0".into()));
    s.nodes[si].props.push(("upfit.vertex_ids".into(), "24:0".into()));
    // two nodes sharing one mesh
    let a = add_mesh(&mut s, "shared_a", NodeKind::Mesh, scaled_cube(Vec3::splat(0.1), Vec3::ZERO), Some(chassis), Mat4::from_translation(Vec3::new(-0.5, 1.0, 0.0)));
    let mut bn = Node::new("shared_b", NodeKind::Mesh);
    bn.mesh = s.nodes[a].mesh;
    bn.local = Mat4::from_translation(Vec3::new(0.5, 1.0, 0.0));
    s.add_node(bn, Some(chassis));
    add_mesh(&mut s, "wheel_lf", NodeKind::Mesh, scaled_cube(Vec3::new(0.1, 0.35, 0.35), Vec3::new(0.02, 0.01, 0.0)), Some(chassis), Mat4::from_translation(Vec3::new(0.8, 0.35, -1.3)));
    s
}

/// Flat `n` x `n` quad grid in the XZ plane (1 m per quad... `size` m total), normal +Y, one UV
/// island whose UVs are scaled down by `uv_scale` and sheared by `shear` (so an unwrap has
/// something to fix); 2 UV channels (channel 1 = a constant), one colour set, tangents (+X).
pub fn uv_grid(n: usize, size: f32, uv_scale: f32, shear: f32) -> Mesh {
    let mut m = Mesh { name: "grid".into(), normals: Some(Vec::new()), tangents: Some(Vec::new()), uvs: vec![Vec::new(), Vec::new()], colors: vec![Vec::new()], ..Default::default() };
    for j in 0..=n {
        for i in 0..=n {
            let (x, z) = (i as f32 / n as f32 * size, j as f32 / n as f32 * size);
            m.positions.push([x, 0.0, z]);
            m.normals.as_mut().unwrap().push([0.0, 1.0, 0.0]);
            m.tangents.as_mut().unwrap().push([1.0, 0.0, 0.0, 1.0]);
            m.uvs[0].push([(i as f32 / n as f32 + shear * j as f32 / n as f32) * uv_scale, j as f32 / n as f32 * uv_scale]);
            m.uvs[1].push([0.25, 0.75]);
            m.colors[0].push([i as u8, j as u8, 3, 255]);
        }
    }
    let w = (n + 1) as u32;
    for j in 0..n as u32 {
        for i in 0..n as u32 {
            let a = j * w + i;
            m.indices.extend([a, a + w, a + 1, a + 1, a + w, a + w + 1]);
        }
    }
    let count = m.indices.len() as u32;
    m.submeshes = vec![SubMesh { material: 0, start: 0, count }];
    m
}

/// Open cylinder around +Y: `seg` segments, `rows` rows, radius 0.5, height 1, outward normals,
/// ONE UV seam (column 0 exists twice: u = 0 and u = 1); 1 UV channel, one colour set.
pub fn uv_cylinder(seg: usize, rows: usize) -> Mesh {
    let mut m = Mesh { name: "cylinder".into(), normals: Some(Vec::new()), uvs: vec![Vec::new()], colors: vec![Vec::new()], ..Default::default() };
    for r in 0..=rows {
        for s in 0..=seg {
            let a = (s % seg) as f32 / seg as f32 * std::f32::consts::TAU;
            let (x, z) = (a.cos() * 0.5, a.sin() * 0.5);
            m.positions.push([x, r as f32 / rows as f32, z]);
            m.normals.as_mut().unwrap().push([a.cos(), 0.0, a.sin()]);
            m.uvs[0].push([s as f32 / seg as f32, r as f32 / rows as f32]);
            m.colors[0].push([9, 9, 9, 255]);
        }
    }
    let w = (seg + 1) as u32;
    for r in 0..rows as u32 {
        for s in 0..seg as u32 {
            let a = r * w + s;
            // outward: (a, a+w, a+1) seen from outside is counter-clockwise
            m.indices.extend([a, a + w, a + 1, a + 1, a + w, a + w + 1]);
        }
    }
    let count = m.indices.len() as u32;
    m.submeshes = vec![SubMesh { material: 0, start: 0, count }];
    m
}

