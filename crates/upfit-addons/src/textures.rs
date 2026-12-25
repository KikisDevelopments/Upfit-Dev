//! Texture bytes for scripts. The app hands scripts a document without texture bytes
//! (`Scene::clone_without_textures`); a [`TextureBook`] beside it lets them read colours and lets a
//! library insert recognise textures the model already has. Clones share the bytes.

use std::sync::{Arc, OnceLock};

use upfit_project::BlobHash;
use upfit_scene::{Scene, Texture};

#[derive(Debug)]
struct Entry {
    name: String,
    size: (u32, u32),
    format: String,
    dds: Option<Vec<u8>>,
    hash: OnceLock<BlobHash>,
    /// where the bytes were copied from, and a sample of them
    from: (usize, usize),
    probe: u64,
}

fn origin(t: &Texture) -> (usize, usize) {
    t.dds.as_ref().map_or((0, 0), |d| (d.as_ptr() as usize, d.len()))
}

/// 64 places of the file: enough to notice that a buffer was reused for another texture.
fn probe(t: &Texture) -> u64 {
    let Some(d) = &t.dds else { return 0 };
    let step = (d.len() / 64).max(1);
    d.iter().step_by(step).fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
}

impl Entry {
    fn fits(&self, t: &Texture) -> bool {
        self.name.eq_ignore_ascii_case(&t.name) && self.size == (t.width, t.height) && self.format == t.format
    }
}

/// The texture files of one document, in the order of `Scene::textures`.
#[derive(Debug, Clone, Default)]
pub struct TextureBook(Arc<Vec<Arc<Entry>>>);

impl TextureBook {
    /// Copies every texture's bytes once.
    pub fn of(scene: &Scene) -> TextureBook {
        TextureBook::default().update(scene)
    }

    /// The book for `scene` now: only new or changed textures are copied, so calling it for every
    /// document revision is cheap. `scene` must be the full document (with bytes).
    pub fn update(&self, scene: &Scene) -> TextureBook {
        let mut changed = self.0.len() != scene.textures.len();
        let list: Vec<Arc<Entry>> = scene
            .textures
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let (from, p) = (origin(t), probe(t));
                let same = |e: &&Arc<Entry>| e.from == from && e.probe == p && e.fits(t);
                if let Some(e) = self.0.get(i).filter(same) {
                    return e.clone();
                }
                changed = true;
                if let Some(e) = self.0.iter().find(same) {
                    return e.clone();
                }
                Arc::new(Entry { name: t.name.clone(), size: (t.width, t.height), format: t.format.clone(), dds: t.dds.clone(), hash: OnceLock::new(), from, probe: p })
            })
            .collect();
        if changed {
            TextureBook(Arc::new(list))
        } else {
            self.clone()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|e| e.dds.is_none())
    }

    /// Texture `i` of a document; scripts may have added or removed some, so name, size and format
    /// must fit.
    fn entry(&self, i: usize, t: &Texture) -> Option<&Entry> {
        self.0.get(i).filter(|e| e.fits(t)).or_else(|| self.0.iter().find(|e| e.fits(t))).map(|e| &**e)
    }

    pub(crate) fn bytes(&self, i: usize, t: &Texture) -> Option<&[u8]> {
        self.entry(i, t)?.dds.as_deref()
    }

    pub(crate) fn hash(&self, i: usize, t: &Texture) -> Option<BlobHash> {
        let e = self.entry(i, t)?;
        let d = e.dds.as_ref()?;
        Some(*e.hash.get_or_init(|| BlobHash::of(d)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tex(name: &str, b: u8) -> Texture {
        Texture { name: name.into(), dds: Some(vec![b; 200]), width: 4, height: 4, mip_levels: 1, format: "DXT5".into(), dictionary: String::new(), source_id: None }
    }

    #[test]
    fn only_changed_textures_are_copied() {
        let mut s = Scene { textures: vec![tex("a", 1), tex("b", 2)], ..Default::default() };
        let one = TextureBook::of(&s);
        assert!(Arc::ptr_eq(&one.0, &one.update(&s).0), "nothing changed, nothing copied");
        s.textures.push(tex("c", 3));
        s.textures[1].dds = Some(vec![9; 200]);
        let two = one.update(&s);
        assert!(Arc::ptr_eq(&one.0[0], &two.0[0]) && !Arc::ptr_eq(&one.0[1], &two.0[1]));
        let bare = s.clone_without_textures();
        assert_eq!(two.bytes(1, &bare.textures[1]), Some(&[9u8; 200][..]));
        assert_eq!(two.hash(2, &bare.textures[2]), Some(BlobHash::of(&[3; 200])));
        // found by name when the numbers shifted; another size is another texture
        assert_eq!(two.bytes(0, &bare.textures[2]), Some(&[3u8; 200][..]));
        assert!(two.bytes(0, &Texture { width: 8, ..bare.textures[0].clone() }).is_none());
        assert!(TextureBook::of(&bare).is_empty() && !two.is_empty());
    }
}
