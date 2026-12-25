//! ZModeler3 `.z3d` project reader/writer - Rust port of the proven Python
//! reference decoder in `tools/z3d/` (z3d.py, polymesh.py, export_gltf.py).
//!
//! Layers:
//! * [`container`]: header + chunks, SBST zlib stream, DECL/DATA object graph;
//!   byte-exact write-back.
//! * typed decoders: [`polymesh`] (decode + encode), [`nodes`] (scene nodes,
//!   compound LOD slots, scene tree), [`material`], [`textures`] (+ DDS).
//! * [`project::Project`]: whole-file typed view (= Python `load_scene`).
//! * [`dump`]: JSON identical to `python tools/z3d/z3d.py dump`.
//! * [`to_scene`]: conversion into [`upfit_scene::Scene`].
//!
//! Format facts: docs/formats/z3d.md.
#![forbid(unsafe_code)]

pub mod container;
pub mod dump;
pub mod material;
pub mod nodes;
pub mod polymesh;
mod prim;
pub mod project;
pub mod textures;
pub mod to_scene;

pub use container::{Chunk, Obj, Sbst, Z3dFile};
pub use polymesh::PolyMesh;
pub use prim::{hex, latin1, latin1_bytes};
pub use project::Project;
pub use to_scene::project_to_scene;

#[derive(Debug, thiserror::Error)]
pub enum Z3dError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("truncated data at offset {0:#x}")]
    Truncated(usize),
    #[error("{0}")]
    Format(String),
    #[error("polymesh: {0}")]
    PolyMesh(String),
    #[error("{0}")]
    Limit(#[from] upfit_limits::LimitError),
}

pub type Result<T> = std::result::Result<T, Z3dError>;
