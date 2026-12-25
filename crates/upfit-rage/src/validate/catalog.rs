//! The vanilla vehicle-shader catalogue as a lookup table for the validator.
//!
//! Source of truth: `docs/dev/reports/raw/shader_catalog.json` (written by `examples/shader_catalog.rs`
//! over the 1548 vanilla `.yft`). `tools/gen_shader_rules.py` reduces it to
//! `crates/upfit-rage/data/shader_rules.json`, which is embedded here with `include_str!` and
//! parsed once on first use. The test `catalog_in_sync` checks the reduction against the catalogue.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

const DATA: &str = include_str!("../../data/shader_rules.json");

#[derive(Debug, Deserialize)]
pub struct Catalog {
    pub source_sha256: String,
    pub files: u32,
    /// Shaders of the game's shader set that no vanilla vehicle uses (rule 19/R13).
    pub not_in_vanilla: Vec<String>,
    pub runtime_params: Vec<String>,
    pub shaders: Vec<ShaderRule>,
    #[serde(skip)]
    by_hash: HashMap<u32, usize>,
}

#[derive(Debug, Deserialize)]
pub struct ParamRule {
    pub name: String,
    pub hash: u32,
    /// 0 = texture, n = n float4 registers.
    #[serde(rename = "type")]
    pub data_type: u8,
    /// Entry byte +1 (sampler slot / register index) when vanilla is constant.
    pub u1: Option<u8>,
    /// Texture params: instances with an empty slot / all instances.
    #[serde(default)]
    pub empty: u32,
    #[serde(default)]
    pub instances: u32,
    /// Vector params: per-component min / max over the corpus.
    #[serde(default)]
    pub min: Vec<f64>,
    #[serde(default)]
    pub max: Vec<f64>,
    #[serde(default)]
    pub distinct: Option<u32>,
    /// Every distinct vanilla vector, when the catalogue lists all of them.
    #[serde(default)]
    pub set: Option<Vec<Vec<f64>>>,
}

#[derive(Debug, Deserialize)]
pub struct AlphaRule {
    pub min: u8,
    pub max: u8,
    pub distinct: u32,
    pub set: Option<Vec<u8>>,
}

#[derive(Debug, Deserialize)]
pub struct ShaderRule {
    pub name: String,
    pub hash: u32,
    pub params: Vec<ParamRule>,
    pub tex_count: Vec<u8>,
    pub param_sizes: Vec<[u16; 2]>,
    /// (bucket, render-bucket mask, allowed .sps hashes)
    pub buckets: Vec<(u8, u32, Vec<u32>)>,
    pub sps: Vec<(u32, String)>,
    pub decls: Vec<u16>,
    pub strides: Vec<u16>,
    pub alpha: Option<AlphaRule>,
    pub lod_base: [u32; 4],
    pub lod_hi: u32,
    pub geoms: u32,
    pub instances: u32,
}

impl ShaderRule {
    pub fn param(&self, hash: u32) -> Option<&ParamRule> {
        self.params.iter().find(|p| p.hash == hash)
    }
    pub fn sps_name(&self, hash: u32) -> Option<&str> {
        self.sps.iter().find(|s| s.0 == hash).map(|s| s.1.as_str())
    }
    pub fn bucket_list(&self) -> String {
        self.buckets.iter().map(|b| b.0.to_string()).collect::<Vec<_>>().join("/")
    }
}

impl Catalog {
    pub fn get() -> &'static Catalog {
        static C: OnceLock<Catalog> = OnceLock::new();
        C.get_or_init(|| {
            let mut c: Catalog = serde_json::from_str(DATA).expect("embedded shader_rules.json");
            c.by_hash = c.shaders.iter().enumerate().map(|(i, s)| (s.hash, i)).collect();
            c
        })
    }
    pub fn shader(&self, name_hash: u32) -> Option<&ShaderRule> {
        self.by_hash.get(&name_hash).map(|&i| &self.shaders[i])
    }
    pub fn unused_name(&self, name_hash: u32) -> Option<&str> {
        self.not_in_vanilla.iter().find(|n| crate::common::joaat(n) == name_hash).map(|s| s.as_str())
    }
    pub fn is_runtime_param(&self, name: &str) -> bool {
        self.runtime_params.iter().any(|r| r.eq_ignore_ascii_case(name))
    }
}

/// Vertex-declaration bits (RAGE fixed order).
pub const SEM_NAMES: [&str; 16] =
    ["P", "BW", "BI", "N", "C0", "C1", "UV0", "UV1", "UV2", "UV3", "UV4", "UV5", "UV6", "UV7", "T", "Bn"];

pub fn decl_names(flags: u16) -> String {
    (0..16).filter(|i| flags & (1 << i) != 0).map(|i| SEM_NAMES[i]).collect::<Vec<_>>().join("+")
}
