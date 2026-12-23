use hikari_fonts::{FontRequest, FontServiceEnvironment, FontServicePort};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Arc;

const DRAWN_TEXT: &str = "a";

/// The fonts that generators measure with, told apart by their files' content.
pub struct InstalledFonts {
    service: Arc<dyn FontServicePort>,
    environment: FontServiceEnvironment,
}

impl InstalledFonts {
    /// `environment` is the one that text is measured in.
    pub fn new(service: Arc<dyn FontServicePort>, environment: FontServiceEnvironment) -> Self {
        Self {
            service,
            environment,
        }
    }

    /// A digest for each of `names` that is an installed family. One that is a font for sure also
    /// has one when another font stands in for it.
    pub(crate) fn digests(&self, names: &BTreeMap<String, bool>) -> BTreeMap<String, [u8; 32]> {
        let faces = [(false, false), (true, false), (false, true), (true, true)];
        let requests: Vec<FontRequest> = names
            .keys()
            .flat_map(|name| {
                faces.map(|(bold, italic)| FontRequest {
                    family: name.clone(),
                    bold,
                    italic,
                    text: DRAWN_TEXT.to_owned(),
                })
            })
            .collect();
        let Ok(report) = self.service.resolve(&self.environment, &requests) else {
            return BTreeMap::new();
        };
        let mut digests: BTreeMap<String, Sha256> = BTreeMap::new();
        for answer in &report.requests {
            let family = &answer.request.family;
            if !answer.requested_family_found && names.get(family) != Some(&true) {
                continue;
            }
            let digest = digests.entry(family.clone()).or_default();
            for face in answer.faces.iter().filter_map(|at| report.faces.get(*at)) {
                digest.update(format!("{} {}\n", face.sha256, face.face_index));
            }
        }
        let digests = digests.into_iter();
        digests
            .map(|(family, digest)| (family, digest.finalize().into()))
            .collect()
    }
}
