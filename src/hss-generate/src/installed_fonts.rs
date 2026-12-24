use hikari_fonts::{FontRequest, FontServiceEnvironment, FontServicePort};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

const DRAWN_TEXT: &str = "a";

/// The fonts that generators measure with, told apart by their files' content.
pub struct InstalledFonts {
    service: Arc<dyn FontServicePort>,
    environment: FontServiceEnvironment,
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
            .keys()
            .filter(|name| !known.contains_key(*name))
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
