//! Build a new archive from a folder: `cargo run -p upfit-rpf --example rpf_pack -- <folder> <new.rpf>`. A folder in it called
//! `vehicles.rpf` becomes an archive inside. Never replaces a file.

use std::path::Path;

use upfit_rpf::{ArchiveWriter, Content, Existing, Store};

fn add(w: &mut ArchiveWriter, folder: &Path, prefix: &str) -> Result<(), Box<dyn std::error::Error>> {
    for e in std::fs::read_dir(folder)? {
        let e = e?;
        let path = format!("{prefix}{}", e.file_name().into_string().map_err(|_| "a file name is not Unicode")?);
        if e.file_type()?.is_dir() {
            w.add_folder(&path)?;
            add(w, &e.path(), &format!("{path}/"))?;
        } else {
            w.add(&path, Content::File(e.path()), Store::Auto)?;
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, target] = &args[..] else { return Err("usage: rpf_pack <folder> <new.rpf>".into()) };
    let mut w = ArchiveWriter::new();
    add(&mut w, Path::new(folder), "")?;
    let done = w.write_to(target, Existing::Refuse)?;
    println!("{} files, {} bytes, read back and compared", done.files, done.bytes);
    Ok(())
}
