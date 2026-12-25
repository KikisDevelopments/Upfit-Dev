//! # upfit-rage
//!
//! Clean-room reader for GTA V (PC, legacy/gen8) RAGE resources:
//!
//! * [`Yft`] - fragments (vehicles): full drawable geometry, skeleton, shader group, physics.
//! * [`Ydr`] - standalone drawables.
//! * [`Ytd`] - texture dictionaries (+ DDS export, + [`Ytd::write`]).
//! * [`Ybn`] - standalone bounds.
//!
//! Every parsed block keeps its virtual address and raw struct bytes and the reader records a
//! block map ([`reader::BlockSpan`]) so a byte-exact writer can be built on top (see README).
//!
//! See `README.md` for the format sources: written from the bytes of vanilla files, with the
//! CodeWalker C# source and XML used only as a development-time oracle.

#![forbid(unsafe_code)]

pub mod bounds;
pub mod common;
pub mod drawable;
pub mod error;
pub mod fragment;
pub mod graph;
pub mod lock;
pub mod reader;
pub mod rsc;
pub mod texture;
pub mod validate;
pub mod write;

use serde::Serialize;

pub use bounds::Bound;
pub use common::joaat;
pub use drawable::{Drawable, DrawableBase, Geometry, Model, Shader, ShaderGroup, Skeleton, VertexBuffer};
pub use error::{Error, Result};
pub use fragment::{FragDrawable, Fragment};
pub use reader::{BlockSpan, Coverage, Reader};
pub use rsc::{PageFlags, Resource, Rsc7Header};
pub use texture::{Texture, TextureDictionary, TextureFormat};

/// Resource versions found in vanilla PC files.
pub mod versions {
    pub const YFT: u32 = 162;
    pub const YDR: u32 = 165;
    pub const YTD: u32 = 13;
    pub const YBN: u32 = 43;
}

/// Root of every resource: the first byte of the system segment.
pub const ROOT: u64 = rsc::SYSTEM_BASE;

macro_rules! top_level {
    ($ty:ident, $field:ident, $inner:ty, $what:expr) => {
        impl $ty {
            /// Parse a complete RSC7 file.
            pub fn read(file: &[u8]) -> Result<Self> {
                Self::from_resource(Resource::from_bytes(file)?)
            }
            /// Parse an already-decoded resource.
            pub fn from_resource(resource: Resource) -> Result<Self> {
                let r = Reader::new(&resource);
                let $field = <$inner>::read(&r, ROOT)?;
                let spans = r.spans();
                Ok($ty { header: resource.header, $field, spans, resource })
            }
            /// Coverage of the resource by the blocks recorded while parsing.
            pub fn coverage(&self) -> Result<Coverage> {
                Ok(reader::coverage_from_spans(&self.resource, &self.spans))
            }
            /// Pretty JSON of the parsed structure (bulk data shown as lengths), for diffing.
            pub fn to_debug_json(&self) -> String {
                #[derive(Serialize)]
                struct Dbg<'a, T: Serialize> {
                    kind: &'static str,
                    header: &'a Rsc7Header,
                    system_size: usize,
                    graphics_size: usize,
                    blocks: usize,
                    root: &'a T,
                }
                serde_json::to_string_pretty(&Dbg {
                    kind: $what,
                    header: &self.header,
                    system_size: self.resource.system.len(),
                    graphics_size: self.resource.graphics.len(),
                    blocks: self.spans.len(),
                    root: &self.$field,
                })
                .unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
            }
        }
    };
}

/// A parsed `.yft` fragment.
#[derive(Clone, Debug)]
pub struct Yft {
    pub header: Rsc7Header,
    pub fragment: Fragment,
    /// Block map recorded while parsing.
    pub spans: Vec<BlockSpan>,
    /// The inflated source (kept for byte-exact rewriting of unparsed spans).
    pub resource: Resource,
}
top_level!(Yft, fragment, Fragment, "yft");

impl Yft {
    /// The main drawable (geometry + skeleton + shaders).
    pub fn drawable(&self) -> Option<&DrawableBase> {
        self.fragment.drawable.as_ref().map(|d| &d.base)
    }

    /// Block graph (every movable block + its pointer fields) of this fragment.
    pub fn block_graph(&self) -> Result<graph::BlockGraph> {
        graph::BlockGraph::from_fragment(&self.resource)
    }

    /// Non-zero source spans not claimed by any parsed block (carried raw by
    /// [`Yft::write_preserving`]), as `(address, length)`.
    pub fn unparsed_spans(&self) -> Result<Vec<(u64, u64)>> {
        let cov = self.coverage()?;
        let mut out = Vec::new();
        for (base, seg, segbytes) in [
            (rsc::SYSTEM_BASE, &cov.system, &self.resource.system),
            (rsc::GRAPHICS_BASE, &cov.graphics, &self.resource.graphics),
        ] {
            for &(a, b) in &seg.gaps {
                if segbytes[a as usize..b as usize].iter().any(|&x| x != 0) {
                    out.push((base + a, b - a));
                }
            }
        }
        Ok(out)
    }

    /// Address-preserving rewrite as an inflated resource: every walked block at its recorded
    /// address, unparsed non-zero spans carried raw. Equal to the source for unmodified input.
    pub fn write_preserving_resource(&self) -> Result<Resource> {
        let g = self.block_graph()?;
        graph::write_preserving(&self.resource, &g, &self.unparsed_spans()?)
    }

    /// Address-preserving rewrite as a complete RSC7 file.
    pub fn write_preserving(&self) -> Result<Vec<u8>> {
        Ok(self.write_preserving_resource()?.to_bytes())
    }

    /// Fresh page layout (block de-duplication, page packing, pointer relocation) as an
    /// inflated resource + statistics.
    pub fn write_resource(&self) -> Result<(Resource, graph::WriteStats)> {
        let g = self.block_graph()?;
        graph::write_fresh(&self.resource, &g, self.header.version)
    }

    /// Fresh page layout as a complete RSC7 file (header + raw DEFLATE).
    pub fn write(&self) -> Result<Vec<u8>> {
        Ok(self.write_resource()?.0.to_bytes())
    }
}

/// A parsed `.ydr` drawable.
#[derive(Clone, Debug)]
pub struct Ydr {
    pub header: Rsc7Header,
    pub drawable: Drawable,
    pub spans: Vec<BlockSpan>,
    pub resource: Resource,
}
top_level!(Ydr, drawable, Drawable, "ydr");

/// A parsed `.ytd` texture dictionary.
#[derive(Clone, Debug)]
pub struct Ytd {
    pub header: Rsc7Header,
    pub dictionary: TextureDictionary,
    pub spans: Vec<BlockSpan>,
    pub resource: Resource,
}
top_level!(Ytd, dictionary, TextureDictionary, "ytd");

/// A parsed `.ybn` bounds file.
#[derive(Clone, Debug)]
pub struct Ybn {
    pub header: Rsc7Header,
    pub bound: BoundRoot,
    pub spans: Vec<BlockSpan>,
    pub resource: Resource,
}

/// Wrapper so `.ybn` fits the common top-level API.
#[derive(Clone, Debug, Serialize)]
pub struct BoundRoot(pub Bound);
impl BoundRoot {
    pub fn read(r: &Reader, ptr: u64) -> Result<Self> {
        Ok(BoundRoot(Bound::read(r, ptr, 0)?))
    }
}
top_level!(Ybn, bound, BoundRoot, "ybn");
