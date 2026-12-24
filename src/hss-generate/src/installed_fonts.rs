use hikari_fonts::sfnt::font_names;
use hikari_fonts::{FontRequest, FontServiceEnvironment, FontServicePort};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

const DRAWN_TEXT: &str = "a";

/// The fonts that generators measure with, told apart by their files' content.
pub struct InstalledFonts {
    service: Arc<dyn FontServicePort>,
    environment: FontServiceEnvironment,
    names: OnceLock<HashSet<String>>,
    known: Mutex<BTreeMap<String, Family>>,
    missing: Mutex<BTreeSet<String>>,
}

struct Family {
    is_found: bool,
    digest: [u8; 32],
}

impl InstalledFonts {
    /// `environment` is the one that text is measured in.
    pub fn new(service: Arc<dyn FontServicePort>, environment: FontServiceEnvironment) -> Self {
        Self {
            service,
            environment,
            names: OnceLock::new(),
            known: Mutex::default(),
            missing: Mutex::default(),
        }
    }

    /// The families that the last file writes its text in and no font has, so that another font stands in for them.
    pub fn missing(&self) -> BTreeSet<String> {
        let missing = self.missing.lock().unwrap_or_else(PoisonError::into_inner);
        missing.clone()
    }

    /// A digest for each of `names` that is an installed family. One that is a font for sure also
    /// has one when another font stands in for it. `written_in` are the families of the file's text.
    pub(crate) fn digests(
        &self,
        names: &BTreeMap<String, bool>,
        written_in: &BTreeSet<String>,
    ) -> BTreeMap<String, [u8; 32]> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let new: Vec<&String> = names
            .iter()
            .filter(|(name, _)| !known.contains_key(*name) && !name.contains([',', '\r', '\n']))
            .filter(|(name, is_font)| **is_font || self.is_like_a_font(name))
            .map(|(name, _)| name)
            .collect();
        if !new.is_empty() {
            known.extend(self.families(&new));
        }
        let is_missing = |name: &&String| known.get(*name).is_some_and(|family| !family.is_found);
        let missing = written_in.iter().filter(is_missing).cloned().collect();
        *self.missing.lock().unwrap_or_else(PoisonError::into_inner) = missing;
        names
            .iter()
            .filter_map(|(name, is_font)| {
                let family = known.get(name)?;
                (family.is_found || *is_font).then(|| (name.clone(), family.digest))
            })
            .collect()
    }

    /// Whether `text` is the name of a font, or starts with a family as full names do ("Arial Bold").
    fn is_like_a_font(&self, text: &str) -> bool {
        let names = self.names.get_or_init(|| {
            let installed = self.service.system_faces().into_iter();
            let installed = installed.flat_map(|mut face| {
                face.families.push(face.postscript_name);
                face.families
            });
            let own = self.environment.attachments.iter();
            let own = own.flat_map(|font| font_names(&font.bytes));
            installed
                .chain(own)
                .map(|name| name.to_lowercase())
                .collect()
        });
        let text = text.to_lowercase();
        let ends = text.match_indices(' ').map(|(at, _)| at);
        ends.chain([text.len()])
            .any(|end| names.contains(&text[..end]))
    }

    fn families(&self, names: &[&String]) -> BTreeMap<String, Family> {
        let faces = [(false, false), (true, false), (false, true), (true, true)];
        let requests: Vec<FontRequest> = names
            .iter()
            .flat_map(|name| {
                faces.map(|(bold, italic)| FontRequest {
                    family: (*name).clone(),
                    bold,
                    italic,
                    text: DRAWN_TEXT.to_owned(),
                })
            })
            .collect();
        let Ok(report) = self.service.resolve(&self.environment, &requests) else {
            return BTreeMap::new();
        };
        let mut families: BTreeMap<String, (bool, Sha256)> = BTreeMap::new();
        for answer in &report.requests {
            let family = families.entry(answer.request.family.clone()).or_default();
            family.0 |= answer.requested_family_found;
            for face in answer.faces.iter().filter_map(|at| report.faces.get(*at)) {
                let face = format!("{} {}\n", face.sha256, face.face_index);
                family.1.update(face);
            }
        }
        let families = families.into_iter();
        families
            .map(|(name, (is_found, digest))| {
                let digest = digest.finalize().into();
                (name, Family { is_found, digest })
            })
            .collect()
    }
}
