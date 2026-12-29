//! The signed package catalog.
//!
//! `repo.toml` is signed, but it only carries one hash per package. Versions, sizes and
//! dependencies came from `<package>.toml`, which nothing signed: a host could add a dependency
//! or blank the version, and `pkg` acted on it. `catalog.toml` holds the same fields for every
//! package, and `repo.toml` names its SHA-256, so the one signature covers both files.

use std::collections::BTreeMap;

use serde_derive::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::backend::Error;
use crate::package::{Package, Repository};
use crate::PackageName;

/// Every published package, by name.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Catalog {
    pub packages: BTreeMap<String, Package>,
}

impl Catalog {
    /// Parse `text` after checking it against the already verified `index`.
    pub(crate) fn verified(index: &Repository, text: &str) -> Result<Self, Error> {
        if index.catalog_sha256.is_empty() {
            return Err(Error::RepoCatalogMissing);
        }
        let actual = hex::encode(Sha256::digest(text.as_bytes()));
        if !actual.eq_ignore_ascii_case(&index.catalog_sha256) {
            return Err(Error::RepoCatalogMismatch {
                expected: index.catalog_sha256.clone(),
                actual,
            });
        }
        toml::from_str(text).map_err(Error::TomlRead)
    }

    /// The entry for `name`, if it agrees with the index about which bytes it describes.
    pub(crate) fn package(&self, index: &Repository, name: &PackageName) -> Result<Package, Error> {
        let (Some(entry), Some(hash)) = (
            self.packages.get(name.as_str()),
            index.packages.get(name.as_str()),
        ) else {
            return Err(Error::PackageNotInManifest(name.clone()));
        };
        // A metapackage has no archive. The index then carries its version, not a hash.
        let described = if entry.blake3.is_empty() {
            &entry.version
        } else {
            &entry.blake3
        };
        if entry.name != *name || !described.eq_ignore_ascii_case(hash) {
            return Err(Error::ManifestHashMismatch {
                package: name.clone(),
                expected: hash.clone(),
                actual: described.clone(),
            });
        }
        Ok(entry.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"
[packages."bash"]
name = "bash"
version = "5.2"
target = "x86_64-unknown-redox"
blake3 = "aa"
depends = ["ncursesw"]

[packages."icons.cursors"]
name = "icons.cursors"
target = "x86_64-unknown-redox"
version = "1"
"#;

    fn index(catalog_sha256: String, bash: &str) -> Repository {
        Repository {
            catalog_sha256,
            packages: [("bash", bash), ("icons.cursors", "1")]
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .into(),
            ..Default::default()
        }
    }

    fn sum(text: &str) -> String {
        hex::encode(Sha256::digest(text.as_bytes()))
    }

    fn name(s: &str) -> PackageName {
        PackageName::new(s).unwrap()
    }

    #[test]
    fn returns_packages_the_index_vouches_for() {
        let index = index(sum(TEXT), "AA");
        let catalog = Catalog::verified(&index, TEXT).unwrap();
        let bash = catalog.package(&index, &name("bash")).unwrap();
        assert_eq!(bash.depends, vec![name("ncursesw")]);
        // A name with a dot must stay one key, and a metapackage has no hash to compare.
        assert!(catalog.package(&index, &name("icons.cursors")).is_ok());
    }

    #[test]
    fn refuses_a_changed_or_unannounced_catalog() {
        let changed = TEXT.replace("ncursesw", "evil");
        assert!(matches!(
            Catalog::verified(&index(sum(TEXT), "aa"), &changed),
            Err(Error::RepoCatalogMismatch { .. })
        ));
        assert!(matches!(
            Catalog::verified(&index(String::new(), "aa"), TEXT),
            Err(Error::RepoCatalogMissing)
        ));
    }

    #[test]
    fn refuses_an_entry_that_disagrees_with_the_index() {
        let index = index(sum(TEXT), "bb");
        let catalog = Catalog::verified(&index, TEXT).unwrap();
        assert!(matches!(
            catalog.package(&index, &name("bash")),
            Err(Error::ManifestHashMismatch { .. })
        ));
        assert!(matches!(
            catalog.package(&index, &name("vim")),
            Err(Error::PackageNotInManifest(_))
        ));
    }
}
