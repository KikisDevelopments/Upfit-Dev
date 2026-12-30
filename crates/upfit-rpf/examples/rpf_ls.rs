//! List an archive: `cargo run -p upfit-rpf --example rpf_ls -- dlc.rpf`. Prints path, kind, stored and extracted size, position,
//! page flags and the SHA-256 of what `read` returns. Writes nothing to disk.

use sha2::{Digest, Sha256};
use upfit_rpf::{Archive, Kind};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: rpf_ls <archive.rpf>")?;
    let a = Archive::open(path)?;
    for e in a.entries().iter().filter(|e| e.is_file()) {
        let (kind, flags) = match e.kind {
            Kind::Resource { system_flags, graphics_flags } => ("resource", format!("{system_flags:08X} {graphics_flags:08X}")),
            Kind::Archive => ("archive", "-".into()),
            _ => ("binary", "-".into()),
        };
        let sum = match a.read(e) {
            Ok(b) => Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect(),
            Err(e) => format!("({e})"),
        };
        println!("{}\t{kind}\t{}\t{}\t{}\t{flags}\t{sum}", e.path, e.stored_size, e.size, e.offset);
    }
    let pack = a.find_vehicles();
    for v in &pack.vehicles {
        let has = |e: Option<&upfit_rpf::Entry>| e.map_or("-".to_owned(), |e| e.name().to_owned());
        println!("car {}: {} | {} | {}", v.name, has(v.hi), has(v.ytd), has(v.hi_ytd));
    }
    println!("{} meta files, {} mod parts", pack.metas.len(), pack.mod_parts.len());
    for p in a.problems() {
        println!("problem {}: {}", p.path, p.error);
    }
    Ok(())
}
