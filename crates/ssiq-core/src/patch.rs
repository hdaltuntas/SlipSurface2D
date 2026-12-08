//! Delta patch, signed release manifest, and version metadata (`slipsurface.patch` & `slipsurface.updates`).
//!
//! Pure data models and path/manifest validation rules live here in `ssiq-core`; cryptographic
//! Ed25519 signature verification, SHA-256 / Git-blob SHA-1 hashing, and HTTPS fetching live in
//! `ssiq-exchange::patch`.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Canonical GitHub repository (`slipsurface.updates.REPOSITORY`).
pub const REPOSITORY: &str = "hdaltuntas/SlipSurfaceIQ-LE";

/// Hex-encoded Ed25519 public keys trusted for release manifest verification (`slipsurface.patch.signing`).
pub const TRUSTED_PUBLIC_KEYS: &[&str] = &[
    "f1d1ef21730d3d5f099f4054e4738b611c9f722ef138dd8e67ec54793e9016d4",
];

pub const SIGNATURE_SUFFIX: &str = ".sig";
pub const SECRET_ENV: &str = "MANIFEST_SIGNING_KEY";

pub const MANAGED_PREFIXES: &[&str] = &["slipsurface/", "examples/", "docs/", "crates/"];
pub const MANAGED_FILES: &[&str] = &[
    "main.py",
    "Cargo.toml",
    "Cargo.lock",
    "README.md",
    "RELEASE_NOTES.md",
    "LICENSE",
    "requirements.txt",
    "requirements.lock",
    "requirements-dev.txt",
    "pyproject.toml",
];
pub const EXCLUDED_DIRS: &[&str] = &[
    ".git",
    ".venv",
    "venv",
    "target",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
];
pub const KEEP_UNLISTED_PREFIXES: &[&str] = &["examples/", "docs/"];

/// Shipped files from older releases that were later retired (`slipsurface.patch.retired.RETIRED_FILES`).
pub const RETIRED_FILES: &[(&str, &[&str])] = &[
    (
        "examples/anchored_cut.slp.json",
        &["bea9697da59073495a6c7564d36b5b7c48d4cd1db4a4738dacdb47dce0a4dea6"],
    ),
    (
        "examples/ankrajli_yarma.slp.json",
        &["bfde342825fbbab7e31197b1dd1b03da118491f43467b2ac12b3da327e7dcd36"],
    ),
    (
        "examples/arai_tagyo_layered_circular.slp.json",
        &["748b78f3fd330dc39051e7fde7cd91d3c9870133865c52271af738e074778f1e"],
    ),
    (
        "examples/arai_tagyo_layered_noncircular.slp.json",
        &["0fee217c5fcedd995bfda9a34457599bd3b19e095e806395966d9ad81ac62e8a"],
    ),
    (
        "examples/basit_sev.slp.json",
        &["ca311e62f2143b138861e7022f3bf24758e5f604f523c210e1677d35af882e95"],
    ),
    (
        "examples/borges_cardoso_case2.slp.json",
        &[
            "18756cf6c78f69e2cc51739c12bafb2e9c4de6375f4fdd94f525df9b59b6e7fe",
            "99b64a43b9a0bb6a46849718d68af41d934e67207ff0f18629994a0f2e4518ba",
        ],
    ),
    (
        "examples/civili_puskurtme_betonlu_yarma.slp.json",
        &["0f82fe6e75743dee3d214bc70dbeea29eca9ae158647157ca3fe1f5002c61bd2"],
    ),
    (
        "examples/gerilme_catlakli_sev.slp.json",
        &["a9f26413d68a7578615e25ab6341840486b34c35d540c9aac9c74cdfc7aa1601"],
    ),
    (
        "examples/katmanli_yass.slp.json",
        &["b6a22c138be88242e128438ae37e535087c05935dc58272c77daab68c8eb7a35"],
    ),
    (
        "examples/layered_water_table.slp.json",
        &["32868c7f56cfdeb47f7289628039ea579856e3c7ae2f8593a444056f86332c5c"],
    ),
    (
        "examples/power_law.slp.json",
        &[
            "7d9821c13e98f5ff35a08c52e8a72412f91dba58eb63f2bd36e0017ae98f63c4",
            "f4b646607498c77030e83ab80d33e9590082b1533c61ad4ec305d545e482ff05",
        ],
    ),
    (
        "examples/scripted_slope.py",
        &[
            "d7741df8acd629df0989d5e2401798c26633e388b94e1c85abcb942b0083b358",
            "e4d80dcc5f0cb4d45d88a52d97fb9580f874cca84456ac7011712cdd5cf060e1",
        ],
    ),
    (
        "examples/seismic.slp.json",
        &[
            "9b95ea4d244110960225255c7650f1b4a7599c1142804dde939c91bac802e996",
            "d94452395efe8255ad9ee005fb3cf535364f2f0a231f1d48650bf8058540a141",
        ],
    ),
    (
        "examples/simple_slope.slp.json",
        &["216ca80e9e1c7a57faaf5fb57f26348327069521b48ddd9f6c87524ea2009d91"],
    ),
    (
        "examples/soil_nail_shotcrete.slp.json",
        &["e0d769d0e9d1f2f1fa4345501e564e41450924513b3fa11164ae208ddb104938"],
    ),
    (
        "examples/tension_crack.slp.json",
        &["c2f6ddb04ec3deed5b04c6bbafb37bc7749e807a64f5262e645b04d3d2cbf52b"],
    ),
    (
        "examples/undrained_clay.slp.json",
        &[
            "368fdc3fd73448d3e0a5c0547b7daae2f8d88dfe5d380b7b3374c07a788347d6",
            "c1c6dbed826f04caeff2dab9909bf40fc3fb8f698fb4c19e16ee15a4559b42a3",
        ],
    ),
];

/// Validate a plain relative POSIX path inside the application root (`is_safe_relpath`).
pub fn is_safe_relpath(relpath: &str) -> bool {
    if relpath.is_empty()
        || relpath.contains('\\')
        || relpath.contains(':')
        || relpath.starts_with('/')
    {
        return false;
    }
    relpath
        .split('/')
        .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Whether a repository file is part of the updatable application (`slipsurface.patch.core.is_managed`).
pub fn is_managed(relpath: &str) -> bool {
    if !is_safe_relpath(relpath) {
        return false;
    }
    if relpath
        .split('/')
        .any(|part| EXCLUDED_DIRS.contains(&part))
    {
        return false;
    }
    MANAGED_FILES.contains(&relpath)
        || MANAGED_PREFIXES.iter().any(|p| relpath.starts_with(p))
}

/// Parse `"2026.7.1"` or `"v2026.7.1"` into `(year, minor, patch)` (`slipsurface.updates.parse_version`).
pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let trimmed = text.trim();
    let stripped = trimmed.strip_prefix('v').unwrap_or(trimmed);
    let mut parts = stripped.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// True if `candidate` is strictly newer than `current` (`slipsurface.updates.is_newer`).
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(new_v), Some(cur_v)) => new_v > cur_v,
        _ => false,
    }
}

/// Published release metadata (`slipsurface.updates.ReleaseInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub version: String,
    pub url: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub published: String,
}

/// Release file inventory (`manifest.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: String,
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    #[serde(default)]
    pub files: IndexMap<String, String>,
}

/// File delta category (`"changed"`, `"new"`, `"removed"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeltaKind {
    Changed,
    New,
    Removed,
}

/// Single file difference between two manifests (`slipsurface.patch.core.FileDelta`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDelta {
    pub relpath: String,
    pub kind: DeltaKind,
    #[serde(default)]
    pub old_hash: String,
    #[serde(default)]
    pub new_hash: String,
}

/// Complete delta update plan (`slipsurface.patch.core.UpdatePlan`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePlan {
    pub from_version: String,
    pub to_version: String,
    #[serde(default)]
    pub changed: Vec<FileDelta>,
    #[serde(default)]
    pub new: Vec<FileDelta>,
    #[serde(default)]
    pub removed: Vec<FileDelta>,
}

impl UpdatePlan {
    pub fn total(&self) -> usize {
        self.changed.len() + self.new.len() + self.removed.len()
    }

    pub fn download_count(&self) -> usize {
        self.changed.len() + self.new.len()
    }

    pub fn summary(&self) -> String {
        format!(
            "{} → {}: {} changed, {} new, {} removed",
            self.from_version,
            self.to_version,
            self.changed.len(),
            self.new.len(),
            self.removed.len()
        )
    }
}

/// Diff two release manifests into `(changed, added, removed)` (`slipsurface.patch.core.diff_manifests`).
pub fn diff_manifests(old: &Manifest, new: &Manifest) -> (Vec<FileDelta>, Vec<FileDelta>, Vec<FileDelta>) {
    let mut changed = Vec::new();
    let mut added = Vec::new();
    let mut removed = Vec::new();

    for (rel, digest) in &new.files {
        match old.files.get(rel) {
            None => added.push(FileDelta {
                relpath: rel.clone(),
                kind: DeltaKind::New,
                old_hash: String::new(),
                new_hash: digest.clone(),
            }),
            Some(old_digest) if old_digest != digest => changed.push(FileDelta {
                relpath: rel.clone(),
                kind: DeltaKind::Changed,
                old_hash: old_digest.clone(),
                new_hash: digest.clone(),
            }),
            _ => {}
        }
    }

    for (rel, digest) in &old.files {
        if !new.files.contains_key(rel) {
            removed.push(FileDelta {
                relpath: rel.clone(),
                kind: DeltaKind::Removed,
                old_hash: digest.clone(),
                new_hash: String::new(),
            });
        }
    }

    (changed, added, removed)
}
