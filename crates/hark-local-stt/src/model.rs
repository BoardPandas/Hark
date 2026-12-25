//! What a local model *is*: its files, their pinned sizes and SHA-512 digests,
//! and how to tell whether a copy on disk is complete and trustworthy.
//!
//! Pinned to immutable Hugging Face commit
//! `2bda32ec70b097a55adaa07d9a7173915b43cc78` (verified 2026-12-10 against the
//! 2026-07-21 baseline sizes and SHA-256 values, upgraded to CNSA 2.0 SHA-512
//! across every file including `tokens.txt`).

use crate::error::LocalSttError;
use std::path::{Path, PathBuf};

/// One file belonging to a model.
pub struct ModelFile {
    pub name: &'static str,
    pub bytes: u64,
    /// Mandatory pinned lowercase hex SHA-512 digest (128 hex chars, CNSA 2.0).
    pub sha512: &'static str,
}

/// A downloadable on-device model.
pub struct ModelSpec {
    /// Stable id; also the directory name under `<data_dir>/models/`.
    pub id: &'static str,
    /// Human-facing name for the Settings UI.
    pub display_name: &'static str,
    /// Licence of the *weights* (not the code), shown as attribution.
    pub licence: &'static str,
    /// Base URL; file names append directly.
    pub base_url: &'static str,
    pub files: &'static [ModelFile],
}

impl ModelSpec {
    /// Total download size in bytes.
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    pub fn url_for(&self, file: &ModelFile) -> String {
        format!("{}/{}", self.base_url, file.name)
    }

    /// Where this model's files live once downloaded.
    pub fn dir(&self) -> Result<PathBuf, LocalSttError> {
        hark_config::model_dir(self.id).ok_or(LocalSttError::NoDataDir)
    }

    /// Inspect a directory and classify what is there. Cheap (metadata only,
    /// no hashing) so the Settings page can call it freely.
    pub fn status_in(&self, dir: &Path) -> ModelStatus {
        let mut present = 0u64;
        let mut complete = true;
        for f in self.files {
            match std::fs::metadata(dir.join(f.name)) {
                Ok(m) if m.len() == f.bytes => present += f.bytes,
                _ => {
                    complete = false;
                    // A resumable partial counts toward progress.
                    if let Ok(m) = std::fs::metadata(part_path(&dir.join(f.name))) {
                        present += m.len().min(f.bytes);
                    }
                }
            }
        }
        if complete {
            ModelStatus::Ready
        } else if present == 0 {
            ModelStatus::NotDownloaded
        } else {
            ModelStatus::Partial {
                have_bytes: present,
            }
        }
    }

    /// Convenience: status at the model's canonical directory.
    pub fn status(&self) -> ModelStatus {
        match self.dir() {
            Ok(d) => self.status_in(&d),
            Err(_) => ModelStatus::NotDownloaded,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelStatus {
    NotDownloaded,
    /// Some bytes on disk; a Download resumes from here.
    Partial {
        have_bytes: u64,
    },
    /// Every file present at its exact pinned size.
    Ready,
}

impl ModelStatus {
    pub fn is_ready(self) -> bool {
        matches!(self, ModelStatus::Ready)
    }
}

/// The in-progress name for a file being downloaded. Renamed into place only
/// after the whole file is present and verified, so a half-written file is
/// never mistaken for a usable one.
pub fn part_path(final_path: &Path) -> PathBuf {
    let mut s = final_path.as_os_str().to_os_string();
    s.push(".part");
    PathBuf::from(s)
}

/// Parakeet TDT 0.6B v3, int8 ONNX: the pinned multilingual build (25
/// languages). It is not the newest Parakeet: the English-only v2 and
/// `parakeet-unified-en-0.6b` (2026-04) also exist. Keeping v3 was decided on
/// 2026-10-29 without an A/B test (Track B of
/// `intent/new-users-cannot-choose-a-transcription-setup/spec.md`); a switch
/// needs its own plan and a new pinned `ModelSpec`.
pub static PARAKEET_V3_INT8: ModelSpec = ModelSpec {
    id: "parakeet-tdt-0.6b-v3-int8",
    display_name: "Parakeet TDT 0.6B v3 (int8)",
    licence: "CC-BY-4.0 — NVIDIA",
    base_url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/2bda32ec70b097a55adaa07d9a7173915b43cc78",
    files: &[
        ModelFile {
            name: "encoder.int8.onnx",
            bytes: 652_184_281,
            sha512: "06acccfa13ba465a93b4811f460b460fbeefed791e1f36e2928459f0b1d88c70ca14cbc2822018467a36ecd941280c7a935f15993f99d4e9f2a96a4d848a7e3f",
        },
        ModelFile {
            name: "decoder.int8.onnx",
            bytes: 11_845_275,
            sha512: "b0356e7872b0191342d15da555c03ccd98ea4ad19501a150f182a9e43860259c963f0fcc5afc15285be5aa4e575546be116eeb0b853d23ce416a649ce11d9463",
        },
        ModelFile {
            name: "joiner.int8.onnx",
            bytes: 6_355_277,
            sha512: "38847e96910b527d403bff4f682d6639cb4c1ea3f423c0ced969518b157900e1bc5d0bd95d5fe95a61f1195f3ebd4e233b204194bb874dcabd5b7820c4d82af9",
        },
        ModelFile {
            name: "tokens.txt",
            bytes: 93_939,
            sha512: "1e04160b576a1157cccb2097845185bae93026545edc77637c3bb35840fd53403575971ee2bbcb9d5745140e9364ddea70eb68d2567a47009fbefcff0e1a31ce",
        },
    ],
};

/// Every model the app knows how to download.
pub static CATALOG: &[&ModelSpec] = &[&PARAKEET_V3_INT8];

/// Look a model up by the id stored in `[local_stt] model`.
pub fn find(id: &str) -> Result<&'static ModelSpec, LocalSttError> {
    CATALOG
        .iter()
        .copied()
        .find(|m| m.id == id)
        .ok_or_else(|| LocalSttError::UnknownModel(id.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_config_model_exists_in_the_catalog() {
        // The config default and the catalog must never drift apart, or a
        // fresh install offers a model it cannot download.
        let spec = find(hark_config::DEFAULT_MODEL).expect("default model is in the catalog");
        assert_eq!(spec.id, "parakeet-tdt-0.6b-v3-int8");
    }

    #[test]
    fn unknown_ids_are_rejected() {
        assert!(matches!(
            find("no-such-model"),
            Err(LocalSttError::UnknownModel(_))
        ));
    }

    #[test]
    fn total_is_the_sum_of_the_verified_file_sizes() {
        // Verified against Hugging Face 2026-07-21.
        assert_eq!(PARAKEET_V3_INT8.total_bytes(), 670_478_772);
    }

    #[test]
    fn urls_join_without_a_double_slash() {
        let f = &PARAKEET_V3_INT8.files[0];
        assert_eq!(
            PARAKEET_V3_INT8.url_for(f),
            "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/2bda32ec70b097a55adaa07d9a7173915b43cc78/encoder.int8.onnx"
        );
    }

    #[test]
    fn every_catalog_file_pins_a_full_sha512_digest() {
        for spec in CATALOG {
            for f in spec.files {
                assert_eq!(f.sha512.len(), 128, "{} sha512 length", f.name);
                assert!(
                    f.sha512
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                    "{} sha512 must be lowercase hex",
                    f.name
                );
            }
        }
    }

    /// Only the size matters, so set it instead of writing the bytes: the
    /// real files are 670 MB, which took Windows CI up to 38 s to write.
    fn write(path: &Path, len: usize) {
        let f = std::fs::File::create(path).unwrap();
        f.set_len(len as u64).unwrap();
    }

    #[test]
    fn an_empty_directory_is_not_downloaded() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            PARAKEET_V3_INT8.status_in(d.path()),
            ModelStatus::NotDownloaded
        );
    }

    #[test]
    fn every_file_at_its_exact_size_is_ready() {
        let d = tempfile::tempdir().unwrap();
        for f in PARAKEET_V3_INT8.files {
            write(&d.path().join(f.name), f.bytes as usize);
        }
        assert_eq!(PARAKEET_V3_INT8.status_in(d.path()), ModelStatus::Ready);
    }

    #[test]
    fn a_wrong_sized_file_is_never_ready() {
        // A truncated encoder must not read as a usable model just because
        // the file name exists.
        let d = tempfile::tempdir().unwrap();
        for f in PARAKEET_V3_INT8.files {
            write(&d.path().join(f.name), f.bytes as usize);
        }
        write(&d.path().join("tokens.txt"), 10);
        assert!(!PARAKEET_V3_INT8.status_in(d.path()).is_ready());
    }

    #[test]
    fn partial_files_report_the_bytes_already_on_disk() {
        let d = tempfile::tempdir().unwrap();
        // tokens.txt complete, plus 100 bytes of a resumable joiner.
        write(&d.path().join("tokens.txt"), 93_939);
        write(&d.path().join("joiner.int8.onnx.part"), 100);
        assert_eq!(
            PARAKEET_V3_INT8.status_in(d.path()),
            ModelStatus::Partial {
                have_bytes: 93_939 + 100
            }
        );
    }

    #[test]
    fn part_path_appends_rather_than_replacing_the_extension() {
        // `with_extension` would turn encoder.int8.onnx into encoder.int8.part
        // and collide across files; the suffix must be additive.
        assert_eq!(
            part_path(Path::new("/m/encoder.int8.onnx")),
            PathBuf::from("/m/encoder.int8.onnx.part")
        );
    }
}
