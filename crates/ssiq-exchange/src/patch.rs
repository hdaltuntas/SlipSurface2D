//! Pure-Rust Ed25519 (RFC 8032) manifest signature verification, SHA-256 & Git-blob SHA-1 hashing,
//! delta update planning (`RETIRED_FILES` & user-file preservation), HTTPS manifest checking, and
//! atomic signed `.zip` delta archive application with rollback (`slipsurface.patch` & `slipsurface.updates`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use indexmap::IndexMap;
use serde_json::Value;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use ssiq_core::patch::{EXCLUDED_DIRS, KEEP_UNLISTED_PREFIXES, SIGNATURE_SUFFIX};
use ssiq_core::{
    is_managed, is_safe_relpath, parse_version, DeltaKind, FileDelta, Manifest, ReleaseInfo,
    UpdatePlan, APP_VERSION, REPOSITORY, RETIRED_FILES, TRUSTED_PUBLIC_KEYS,
};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::{ExchangeError, Result};

/// Maximum byte size accepted when downloading a remote `manifest.json` (10 MiB).
pub const MAX_REMOTE_MANIFEST_BYTES: usize = 10 * 1024 * 1024;
/// Maximum total decompressed payload size accepted from an update `.zip` archive (256 MiB).
pub const MAX_ARCHIVE_EXTRACTED_BYTES: u64 = 256 * 1024 * 1024;
/// Default HTTPS timeout for manifest downloads (seconds).
pub const DEFAULT_HTTP_TIMEOUT_SECS: u64 = 15;
/// GitHub latest published release API endpoint.
pub const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/hdaltuntas/SlipSurfaceIQ-LE/releases/latest";
/// GitHub latest release web page fallback URL.
pub const LATEST_RELEASE_PAGE_URL: &str =
    "https://github.com/hdaltuntas/SlipSurfaceIQ-LE/releases/latest";

const HASH_CHUNK_SIZE: usize = 1 << 16;

/// Compute lowercase hex SHA-256 digest of `data` (`slipsurface.patch.core.sha256_of`).
pub fn sha256_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

/// Compute lowercase hex SHA-256 digest of a file on disk (`slipsurface.patch.core.sha256_of`).
pub fn sha256_file(path: impl AsRef<Path>) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; HASH_CHUNK_SIZE];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Compute lowercase hex Git blob SHA-1 digest (`"blob <len>\0" + data`)
/// (`slipsurface.patch.core.git_blob_sha_bytes`).
pub fn git_blob_sha_bytes(data: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("blob {}\0", data.len()).as_bytes());
    hasher.update(data);
    hex::encode(hasher.finalize())
}

/// Compute lowercase hex Git blob SHA-1 digest of a file on disk (`slipsurface.patch.core.git_blob_sha_of`).
pub fn git_blob_sha_file(path: impl AsRef<Path>) -> Result<String> {
    let data = fs::read(path)?;
    Ok(git_blob_sha_bytes(&data))
}

/// Hash a local file relative to `root`, using Git blob SHA-1 when `expected_hash.len() == 40`
/// and SHA-256 otherwise, with CRLF -> LF normalization fallback when `expected_hash` is provided
/// (`slipsurface.patch.core.local_hash`).
pub fn local_hash(root: &Path, relpath: &str, expected_hash: &str) -> Result<Option<String>> {
    if !is_safe_relpath(relpath) {
        return Err(ExchangeError::Update(format!(
            "Unsafe relative path '{relpath}'"
        )));
    }
    let full = join_relpath(root, relpath);
    if !full.is_file() {
        return Ok(None);
    }
    let use_git_sha1 = expected_hash.len() == 40;
    let digest = if use_git_sha1 {
        git_blob_sha_file(&full)?
    } else {
        sha256_file(&full)?
    };
    if !expected_hash.is_empty() && digest != expected_hash {
        let data = fs::read(&full)?;
        if data.windows(2).any(|w| w == b"\r\n") {
            let lf_data = replace_crlf_with_lf(&data);
            let lf_digest = if use_git_sha1 {
                git_blob_sha_bytes(&lf_data)
            } else {
                sha256_bytes(&lf_data)
            };
            if lf_digest == expected_hash {
                return Ok(Some(expected_hash.to_string()));
            }
        }
    }
    Ok(Some(digest))
}

fn replace_crlf_with_lf(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if i + 1 < data.len() && data[i] == b'\r' && data[i + 1] == b'\n' {
            out.push(b'\n');
            i += 2;
        } else {
            out.push(data[i]);
            i += 1;
        }
    }
    out
}

/// Derive a 32-byte Ed25519 public key from a 32-byte private seed (`slipsurface.patch.signing.public_key`).
pub fn public_key_from_seed(seed: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(seed).verifying_key().to_bytes()
}

/// Sign `message` with a 32-byte Ed25519 private seed (`slipsurface.patch.signing.sign`).
pub fn sign_manifest(seed: &[u8; 32], message: &[u8]) -> [u8; 64] {
    SigningKey::from_bytes(seed).sign(message).to_bytes()
}

/// Verify a 64-byte Ed25519 `signature` over `message` against a 32-byte `public_key`
/// (`slipsurface.patch.signing.verify`).
pub fn verify_ed25519(public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
    let Ok(pk_arr) = <[u8; 32]>::try_from(public_key) else {
        return false;
    };
    let Ok(sig_arr) = <[u8; 64]>::try_from(signature) else {
        return false;
    };
    let Ok(vk) = VerifyingKey::from_bytes(&pk_arr) else {
        return false;
    };
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(message, &sig).is_ok()
}

/// Verify `manifest` bytes against hex-encoded `signature_hex` using `keys` (defaults to `TRUSTED_PUBLIC_KEYS`)
/// (`slipsurface.patch.signing.verify_manifest`).
pub fn verify_manifest(
    manifest: &[u8],
    signature_hex: &str,
    keys: Option<&[&str]>,
) -> Result<bool> {
    let trusted = keys.unwrap_or(TRUSTED_PUBLIC_KEYS);
    let sig_bytes = hex::decode(signature_hex.trim())
        .map_err(|_| ExchangeError::Signature("signature is not hexadecimal".to_string()))?;
    if sig_bytes.len() != 64 {
        return Ok(false);
    }
    for key_hex in trusted {
        let Ok(pk_bytes) = hex::decode(key_hex.trim()) else {
            continue;
        };
        if pk_bytes.len() == 32 && verify_ed25519(&pk_bytes, manifest, &sig_bytes) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Deterministic canonical UTF-8 JSON signing payload for a `Manifest` (sorted keys).
pub fn canonical_manifest_bytes(manifest: &Manifest) -> Result<Vec<u8>> {
    validate_manifest_paths(manifest)?;
    let sorted_files: BTreeMap<&str, &str> = manifest
        .files
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let mut root = BTreeMap::new();
    root.insert(
        "files",
        serde_json::to_value(sorted_files)
            .map_err(|e| ExchangeError::Signature(e.to_string()))?,
    );
    if let Some(ref h) = manifest.hash {
        root.insert("hash", Value::String(h.clone()));
    }
    if let Some(ref r) = manifest.git_ref {
        root.insert("ref", Value::String(r.clone()));
    }
    root.insert("version", Value::String(manifest.version.clone()));
    serde_json::to_vec_pretty(&root).map_err(|e| ExchangeError::Signature(e.to_string()))
}

/// Sign a `Manifest` struct over its canonical JSON payload, returning lowercase hex signature.
pub fn sign_manifest_struct(seed: &[u8; 32], manifest: &Manifest) -> Result<String> {
    let payload = canonical_manifest_bytes(manifest)?;
    Ok(hex::encode(sign_manifest(seed, &payload)))
}

/// Verify a `Manifest` struct's canonical JSON payload against `signature_hex` and `keys`.
pub fn verify_manifest_struct(
    manifest: &Manifest,
    signature_hex: &str,
    keys: Option<&[&str]>,
) -> Result<bool> {
    let payload = canonical_manifest_bytes(manifest)?;
    verify_manifest(&payload, signature_hex, keys)
}

/// Validate that `manifest` has a non-empty version and that every path in `manifest.files`
/// is free of path traversal (`..`, `.`, `\`, drive letters `:`, or leading `/`).
pub fn validate_manifest_paths(manifest: &Manifest) -> Result<()> {
    if manifest.version.trim().is_empty() {
        return Err(ExchangeError::Update(
            "manifest version must not be empty".to_string(),
        ));
    }
    for rel in manifest.files.keys() {
        if !is_safe_relpath(rel) {
            return Err(ExchangeError::Update(format!(
                "refusing unsafe relative path in manifest: '{rel}'"
            )));
        }
    }
    Ok(())
}

/// Scan `root` for all managed files and build a `Manifest` inventory (`slipsurface.patch.core.write_manifest`).
pub fn build_local_manifest(root: &Path, version: &str) -> Result<Manifest> {
    let local_files = list_local_managed_files(root)?;
    let mut files = IndexMap::with_capacity(local_files.len());
    for (rel, full_path) in local_files {
        files.insert(rel, sha256_file(&full_path)?);
    }
    Ok(Manifest {
        version: version.trim().trim_start_matches('v').to_string(),
        git_ref: None,
        hash: None,
        files,
    })
}

/// Build and write `manifest.json` for `root` at `dest` (`slipsurface.patch.core.write_manifest`).
pub fn write_manifest(root: &Path, dest: &Path, version: &str) -> Result<Manifest> {
    let manifest = build_local_manifest(root, version)?;
    let bytes = canonical_manifest_bytes(&manifest)?;
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    fs::write(dest, bytes)?;
    Ok(manifest)
}

/// Compute a delta `UpdatePlan` comparing local installation `root` against `manifest`
/// (`slipsurface.patch.core.plan_against_local`).
///
/// - Rejects any path-traversal key (`..`, absolute `/`, drive `:`, backslash `\`) in `manifest.files`.
/// - Compares managed files in `manifest.files` against `local_hash` (CRLF-tolerant) -> `changed` / `new`.
/// - Marks unlisted managed local files for `removed`, EXCEPT user files under `examples/` and `docs/`,
///   which are only removed when their digest matches a retired shipped file in `RETIRED_FILES`.
pub fn plan_update(root: &Path, manifest: &Manifest) -> Result<UpdatePlan> {
    plan_update_with_version(root, APP_VERSION, manifest, None)
}

/// Compute a delta `UpdatePlan` with an explicit `from_version` and optional `running_manifest`.
pub fn plan_update_with_version(
    root: &Path,
    from_version: &str,
    manifest: &Manifest,
    running_manifest: Option<&Manifest>,
) -> Result<UpdatePlan> {
    validate_manifest_paths(manifest)?;

    let mut target_files: BTreeMap<&str, &str> = BTreeMap::new();
    for (rel, digest) in &manifest.files {
        if is_managed(rel) {
            target_files.insert(rel.as_str(), digest.as_str());
        }
    }

    let mut changed = Vec::new();
    let mut new = Vec::new();
    let mut removed = Vec::new();

    for (&rel, &digest) in &target_files {
        match local_hash(root, rel, digest)? {
            None => new.push(FileDelta {
                relpath: rel.to_string(),
                kind: DeltaKind::New,
                old_hash: String::new(),
                new_hash: digest.to_string(),
            }),
            Some(local) if local != digest => changed.push(FileDelta {
                relpath: rel.to_string(),
                kind: DeltaKind::Changed,
                old_hash: local,
                new_hash: digest.to_string(),
            }),
            _ => {}
        }
    }

    let shipped_hashes = build_shipped_hashes(running_manifest);
    for (rel, full_path) in list_local_managed_files(root)? {
        if target_files.contains_key(rel.as_str()) {
            continue;
        }
        if KEEP_UNLISTED_PREFIXES.iter().any(|p| rel.starts_with(p)) {
            let is_unmodified_retired = match shipped_hashes.get(rel.as_str()) {
                Some(hashes) => {
                    let mut matched = false;
                    for h in hashes {
                        if local_hash(root, &rel, h)?.as_deref() == Some(h.as_str()) {
                            matched = true;
                            break;
                        }
                    }
                    matched
                }
                None => false,
            };
            if !is_unmodified_retired {
                continue;
            }
        }
        removed.push(FileDelta {
            relpath: rel,
            kind: DeltaKind::Removed,
            old_hash: sha256_file(&full_path)?,
            new_hash: String::new(),
        });
    }

    Ok(UpdatePlan {
        from_version: from_version.trim().trim_start_matches('v').to_string(),
        to_version: manifest.version.trim().trim_start_matches('v').to_string(),
        changed,
        new,
        removed,
    })
}

fn build_shipped_hashes(running_manifest: Option<&Manifest>) -> HashMap<&str, HashSet<String>> {
    let mut map: HashMap<&str, HashSet<String>> = HashMap::with_capacity(RETIRED_FILES.len());
    for &(rel, hashes) in RETIRED_FILES {
        let entry = map.entry(rel).or_default();
        for &h in hashes {
            entry.insert(h.to_string());
        }
    }
    if let Some(running) = running_manifest {
        for (rel, digest) in &running.files {
            if is_managed(rel) {
                map.entry(rel.as_str())
                    .or_default()
                    .insert(digest.clone());
            }
        }
    }
    map
}

fn list_local_managed_files(root: &Path) -> Result<Vec<(String, PathBuf)>> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut results: Vec<(String, PathBuf)> = Vec::new();
    let walker = WalkDir::new(root).into_iter().filter_entry(|entry| {
        if entry.depth() == 0 {
            return true;
        }
        if entry.file_type().is_dir() {
            if let Some(name) = entry.file_name().to_str() {
                if name == ".update-backup" || EXCLUDED_DIRS.contains(&name) {
                    return false;
                }
            }
        }
        true
    });

    for entry in walker {
        let entry = entry.map_err(|e| ExchangeError::Update(e.to_string()))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(rel_path) = entry.path().strip_prefix(root) else {
            continue;
        };
        let Some(rel_posix) = path_to_posix(rel_path) else {
            continue;
        };
        if is_managed(&rel_posix) {
            results.push((rel_posix, entry.path().to_path_buf()));
        }
    }
    results.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(results)
}

fn path_to_posix(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            std::path::Component::Normal(os) => parts.push(os.to_str()?),
            _ => return None,
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn join_relpath(root: &Path, relpath: &str) -> PathBuf {
    let mut out = root.to_path_buf();
    for part in relpath.split('/') {
        out.push(part);
    }
    out
}

/// Download raw bytes over HTTP/HTTPS with `ureq`, enforcing timeout and `max_bytes` size cap.
pub fn fetch_remote_bytes_capped(
    url: &str,
    timeout_secs: u64,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let parsed = url::Url::parse(url)
        .map_err(|e| ExchangeError::Update(format!("Invalid URL '{url}': {e}")))?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err(ExchangeError::Update(format!(
            "Unsupported URL scheme '{}' for {url}",
            parsed.scheme()
        )));
    }

    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(timeout_secs))
        .build();
    let user_agent = format!("SlipSurface2D/{APP_VERSION}");
    let mut request = agent.get(url).set("User-Agent", &user_agent);
    if parsed.host_str() == Some("api.github.com") {
        request = request.set("Accept", "application/vnd.github+json");
    }

    let response = match request.call() {
        Ok(resp) => resp,
        Err(ureq::Error::Status(404, _)) => {
            return Err(ExchangeError::Update(format!("HTTP 404 for {url}")));
        }
        Err(ureq::Error::Status(code, _)) => {
            return Err(ExchangeError::Update(format!("HTTP {code} for {url}")));
        }
        Err(ureq::Error::Transport(err)) => {
            return Err(ExchangeError::Update(err.to_string()));
        }
    };

    let mut buf = Vec::new();
    response
        .into_reader()
        .take((max_bytes + 1) as u64)
        .read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(ExchangeError::Update(format!(
            "Response from {url} exceeds {max_bytes} byte limit"
        )));
    }
    Ok(buf)
}

/// Query GitHub's latest published release endpoint (`slipsurface.updates.fetch_latest`).
pub fn fetch_latest_release(api_url: Option<&str>) -> Result<ReleaseInfo> {
    let target_url = api_url.unwrap_or(LATEST_RELEASE_API_URL);
    let raw = match fetch_remote_bytes_capped(target_url, 8, 2 * 1024 * 1024) {
        Ok(b) => b,
        Err(ExchangeError::Update(msg)) if msg.contains("HTTP 404") => {
            return Err(ExchangeError::Update("no published release".to_string()));
        }
        Err(e) => return Err(e),
    };
    let val: Value = serde_json::from_slice(&raw)
        .map_err(|_| ExchangeError::Update("invalid response".to_string()))?;
    let obj = val
        .as_object()
        .ok_or_else(|| ExchangeError::Update("invalid response".to_string()))?;

    let tag = obj.get("tag_name").and_then(Value::as_str).unwrap_or("");
    if parse_version(tag).is_none() {
        return Err(ExchangeError::Update(format!(
            "unrecognised release tag '{tag}'"
        )));
    }
    let raw_html = obj.get("html_url").and_then(Value::as_str).unwrap_or("");
    let expected_prefix = format!("https://github.com/{REPOSITORY}/");
    let safe_url = if raw_html.starts_with(&expected_prefix) {
        raw_html.to_string()
    } else {
        LATEST_RELEASE_PAGE_URL.to_string()
    };
    let notes = obj
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let published = obj
        .get("published_at")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(10)
        .collect::<String>();

    Ok(ReleaseInfo {
        version: tag.trim().trim_start_matches('v').to_string(),
        url: safe_url,
        notes,
        published,
    })
}

/// Fetch and validate a remote `manifest.json` via `ureq` with timeout and 10 MiB size cap.
pub fn fetch_remote_manifest(url: &str) -> Result<Manifest> {
    let raw = fetch_remote_bytes_capped(url, DEFAULT_HTTP_TIMEOUT_SECS, MAX_REMOTE_MANIFEST_BYTES)?;
    let manifest: Manifest = serde_json::from_slice(&raw)
        .map_err(|e| ExchangeError::Update(format!("invalid manifest JSON from {url}: {e}")))?;
    validate_manifest_paths(&manifest)?;
    Ok(manifest)
}

/// Fetch a remote `manifest.json` AND its detached `<url>.sig` Ed25519 signature, verifying
/// signature validity and anti-rollback `expected_version` before returning `(Manifest, raw_bytes)`.
pub fn fetch_verified_remote_manifest(
    url: &str,
    expected_version: Option<&str>,
    trusted_keys: Option<&[&str]>,
) -> Result<(Manifest, Vec<u8>)> {
    let raw = fetch_remote_bytes_capped(url, DEFAULT_HTTP_TIMEOUT_SECS, MAX_REMOTE_MANIFEST_BYTES)?;
    let keys = trusted_keys.unwrap_or(TRUSTED_PUBLIC_KEYS);
    if !keys.is_empty() {
        let sig_url = format!("{url}{SIGNATURE_SUFFIX}");
        let sig_bytes = fetch_remote_bytes_capped(&sig_url, DEFAULT_HTTP_TIMEOUT_SECS, 4096)?;
        let sig_text = String::from_utf8_lossy(&sig_bytes);
        if !verify_manifest(&raw, &sig_text, Some(keys))? {
            return Err(ExchangeError::Signature(format!(
                "manifest signature for {url} is not valid"
            )));
        }
    }

    let manifest: Manifest = serde_json::from_slice(&raw)
        .map_err(|e| ExchangeError::Update(format!("invalid manifest JSON from {url}: {e}")))?;
    validate_manifest_paths(&manifest)?;

    if let Some(want_raw) = expected_version {
        let want = want_raw.trim().trim_start_matches(['v', 'V']);
        let stated = manifest.version.trim().trim_start_matches(['v', 'V']);
        if stated != want {
            return Err(ExchangeError::Update(format!(
                "manifest is for version {}, not {want}",
                if stated.is_empty() { "unknown" } else { stated }
            )));
        }
    }

    Ok((manifest, raw))
}

/// Package a signed delta update `.zip` archive containing `manifest.json`, `manifest.json.sig`,
/// and the provided `(relpath, bytes)` entries.
pub fn build_signed_update_zip(
    manifest: &Manifest,
    files: &[(&str, &[u8])],
    signing_seed: &[u8; 32],
) -> Result<Vec<u8>> {
    validate_manifest_paths(manifest)?;
    let manifest_bytes = canonical_manifest_bytes(manifest)?;
    let sig_hex = hex::encode(sign_manifest(signing_seed, &manifest_bytes));

    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));

    writer
        .start_file("manifest.json", opts)
        .map_err(|e| ExchangeError::Update(e.to_string()))?;
    writer.write_all(&manifest_bytes)?;

    writer
        .start_file("manifest.json.sig", opts)
        .map_err(|e| ExchangeError::Update(e.to_string()))?;
    writer.write_all(sig_hex.as_bytes())?;

    for &(rel, content) in files {
        if !is_safe_relpath(rel) || !is_managed(rel) {
            return Err(ExchangeError::Update(format!(
                "refusing to package unmanaged or unsafe path '{rel}'"
            )));
        }
        writer
            .start_file(rel, opts)
            .map_err(|e| ExchangeError::Update(e.to_string()))?;
        writer.write_all(content)?;
    }

    let cursor = writer
        .finish()
        .map_err(|e| ExchangeError::Update(e.to_string()))?;
    Ok(cursor.into_inner())
}

/// Verify and apply a delta update `.zip` archive to `root` (`slipsurface.patch.core.apply_update`).
///
/// Security & atomicity guarantees:
/// 1. Validates all paths in `manifest` and inside `zip_bytes` (rejecting `..`, `\`, `:`, leading `/`).
/// 2. When `trusted_keys` (defaulting to `TRUSTED_PUBLIC_KEYS`) is non-empty, requires a valid
///    Ed25519 signature in `manifest.json.sig` inside the archive matching `manifest` BEFORE extracting
///    or touching `root`.
/// 3. Extracts every required `changed` / `new` file into an isolated staging `TempDir` and verifies
///    its SHA-256 (or Git blob SHA-1) matches `delta.new_hash` before touching `root`.
/// 4. Backs up replaced and removed files into `root/.update-backup/<from>-to-<to>[-N]/` and rolls
///    back all modified, created, and deleted files if any filesystem write/delete fails.
pub fn apply_update_archive(
    root: &Path,
    zip_bytes: &[u8],
    manifest: &Manifest,
    trusted_keys: Option<&[&str]>,
) -> Result<UpdatePlan> {
    apply_update_archive_internal(root, zip_bytes, manifest, None, trusted_keys, None)
}

/// Verify and apply a delta update `.zip` archive with an explicit detached `signature_hex`
/// (verified over `manifest.json` in the archive if present, otherwise over `canonical_manifest_bytes(manifest)`).
pub fn apply_update_archive_with_sig(
    root: &Path,
    zip_bytes: &[u8],
    manifest: &Manifest,
    signature_hex: &str,
    trusted_keys: Option<&[&str]>,
) -> Result<UpdatePlan> {
    apply_update_archive_internal(
        root,
        zip_bytes,
        manifest,
        Some(signature_hex),
        trusted_keys,
        None,
    )
}

pub(crate) type InstallHook<'a> = &'a mut dyn FnMut(usize, &str) -> std::io::Result<()>;

pub(crate) fn apply_update_archive_internal(
    root: &Path,
    zip_bytes: &[u8],
    manifest: &Manifest,
    detached_sig_hex: Option<&str>,
    trusted_keys: Option<&[&str]>,
    mut on_before_install_op: Option<InstallHook<'_>>,
) -> Result<UpdatePlan> {
    validate_manifest_paths(manifest)?;

    let mut archive = ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| ExchangeError::Update(format!("invalid zip archive: {e}")))?;

    // 1. Inspect archive index, reject zip-slip paths, and locate optional manifest.json / manifest.json.sig
    let mut entry_map: HashMap<String, usize> = HashMap::with_capacity(archive.len());
    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|e| ExchangeError::Update(format!("zip entry error: {e}")))?;
        let raw_name = entry.name();
        if entry.is_dir() {
            let trimmed = raw_name.trim_end_matches('/');
            if !trimmed.is_empty() && !is_safe_relpath(trimmed) {
                return Err(ExchangeError::Update(format!(
                    "unsafe directory path in zip archive: '{raw_name}'"
                )));
            }
            continue;
        }
        if !is_safe_relpath(raw_name) {
            return Err(ExchangeError::Update(format!(
                "unsafe file path in zip archive: '{raw_name}'"
            )));
        }
        entry_map.insert(raw_name.to_string(), idx);
    }

    // 2. Cryptographic Ed25519 verification before touching disk
    let keys = trusted_keys.unwrap_or(TRUSTED_PUBLIC_KEYS);
    let zip_manifest_bytes = match entry_map.get("manifest.json") {
        Some(&idx) => Some(read_zip_entry_capped(
            &mut archive,
            idx,
            MAX_REMOTE_MANIFEST_BYTES as u64,
        )?),
        None => None,
    };

    if let Some(ref raw_m_bytes) = zip_manifest_bytes {
        let zip_manifest: Manifest = serde_json::from_slice(raw_m_bytes).map_err(|e| {
            ExchangeError::Signature(format!("archive manifest.json is not valid JSON: {e}"))
        })?;
        validate_manifest_paths(&zip_manifest)?;
        let v_a = zip_manifest.version.trim().trim_start_matches('v');
        let v_b = manifest.version.trim().trim_start_matches('v');
        if v_a != v_b || zip_manifest.files != manifest.files {
            return Err(ExchangeError::Signature(
                "archive manifest.json does not match target manifest".to_string(),
            ));
        }
    }

    if !keys.is_empty() {
        let sig_hex = match detached_sig_hex {
            Some(s) => s.to_string(),
            None => {
                let &sig_idx = entry_map.get("manifest.json.sig").ok_or_else(|| {
                    ExchangeError::Signature(
                        "signed update required, but manifest.json.sig is missing from archive"
                            .to_string(),
                    )
                })?;
                let sig_raw = read_zip_entry_capped(&mut archive, sig_idx, 4096)?;
                String::from_utf8(sig_raw).map_err(|_| {
                    ExchangeError::Signature("manifest.json.sig is not valid UTF-8".to_string())
                })?
            }
        };

        let signed_payload = match zip_manifest_bytes {
            Some(bytes) => bytes,
            None => canonical_manifest_bytes(manifest)?,
        };

        if !verify_manifest(&signed_payload, &sig_hex, Some(keys))? {
            return Err(ExchangeError::Signature(
                "manifest Ed25519 signature verification failed".to_string(),
            ));
        }
    }

    // 3. Plan update against local root
    let plan = plan_update(root, manifest)?;
    for d in plan
        .changed
        .iter()
        .chain(plan.new.iter())
        .chain(plan.removed.iter())
    {
        if !is_managed(&d.relpath) {
            return Err(ExchangeError::Update(format!(
                "refusing to update unmanaged path '{}'",
                d.relpath
            )));
        }
    }

    if plan.total() == 0 {
        return Ok(plan);
    }

    // 4. Extract all changed & new files into an isolated staging TempDir and verify every digest
    let staging = tempfile::Builder::new()
        .prefix("slipsurface-update-")
        .tempdir()?;
    let downloads: Vec<&FileDelta> = plan.changed.iter().chain(plan.new.iter()).collect();
    let mut total_extracted: u64 = 0;

    for delta in &downloads {
        let &entry_idx = entry_map.get(&delta.relpath).ok_or_else(|| {
            ExchangeError::Update(format!(
                "update archive is missing required file '{}'",
                delta.relpath
            ))
        })?;
        let remaining_budget = MAX_ARCHIVE_EXTRACTED_BYTES.saturating_sub(total_extracted);
        let bytes = read_zip_entry_capped(&mut archive, entry_idx, remaining_budget)?;
        total_extracted += bytes.len() as u64;

        let staged_path = join_relpath(staging.path(), &delta.relpath);
        if let Some(parent) = staged_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&staged_path, &bytes)?;

        let digest = local_hash(staging.path(), &delta.relpath, &delta.new_hash)?
            .unwrap_or_default();
        if !delta.new_hash.is_empty() && digest != delta.new_hash {
            return Err(ExchangeError::Update(format!(
                "hash mismatch for {}",
                delta.relpath
            )));
        }
    }

    // 5. Back up existing files that will be replaced or removed
    fs::create_dir_all(root)?;
    let backup = allocate_backup_dir(root, &plan);
    for delta in downloads.iter().copied().chain(plan.removed.iter()) {
        let local = join_relpath(root, &delta.relpath);
        if local.is_file() {
            let saved = join_relpath(&backup, &delta.relpath);
            if let Some(parent) = saved.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&local, &saved)?;
        }
    }

    // 6. Apply staged updates & removals, rolling back everything from backup if any operation fails
    let install_result: std::io::Result<()> = (|| {
        let mut op_idx = 0usize;
        for delta in &downloads {
            if let Some(ref mut hook) = on_before_install_op {
                hook(op_idx, &delta.relpath)?;
            }
            op_idx += 1;

            let src = join_relpath(staging.path(), &delta.relpath);
            let dest = join_relpath(root, &delta.relpath);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            if fs::rename(&src, &dest).is_err() {
                fs::copy(&src, &dest)?;
            }
        }
        for delta in &plan.removed {
            if let Some(ref mut hook) = on_before_install_op {
                hook(op_idx, &delta.relpath)?;
            }
            op_idx += 1;

            let local = join_relpath(root, &delta.relpath);
            if local.is_file() {
                fs::remove_file(&local)?;
            }
        }
        Ok(())
    })();

    if let Err(io_err) = install_result {
        rollback_from_backup(root, &backup, &plan);
        return Err(ExchangeError::Io(io_err));
    }

    Ok(plan)
}

fn read_zip_entry_capped(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    index: usize,
    max_bytes: u64,
) -> Result<Vec<u8>> {
    let entry = archive
        .by_index(index)
        .map_err(|e| ExchangeError::Update(format!("zip read error: {e}")))?;
    let name = entry.name().to_string();
    let mut buf = Vec::new();
    entry.take(max_bytes + 1).read_to_end(&mut buf)?;
    if (buf.len() as u64) > max_bytes {
        return Err(ExchangeError::Update(format!(
            "zip entry '{name}' exceeds decompressed size limit ({max_bytes} bytes)"
        )));
    }
    Ok(buf)
}

fn allocate_backup_dir(root: &Path, plan: &UpdatePlan) -> PathBuf {
    let base_root = root.join(".update-backup");
    let base_name = format!("{}-to-{}", plan.from_version, plan.to_version);
    let mut candidate = base_root.join(&base_name);
    let mut n = 1u32;
    while candidate.exists() {
        n += 1;
        candidate = base_root.join(format!("{base_name}-{n}"));
    }
    candidate
}

fn rollback_from_backup(root: &Path, backup: &Path, plan: &UpdatePlan) {
    for delta in &plan.changed {
        let local = join_relpath(root, &delta.relpath);
        let saved = join_relpath(backup, &delta.relpath);
        if saved.is_file() {
            if let Some(parent) = local.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::copy(&saved, &local);
        }
    }
    for delta in &plan.new {
        let local = join_relpath(root, &delta.relpath);
        let saved = join_relpath(backup, &delta.relpath);
        if saved.is_file() {
            let _ = fs::copy(&saved, &local);
        } else if local.is_file() {
            let _ = fs::remove_file(&local);
        }
    }
    for delta in &plan.removed {
        let local = join_relpath(root, &delta.relpath);
        let saved = join_relpath(backup, &delta.relpath);
        if saved.is_file() {
            if let Some(parent) = local.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::copy(&saved, &local);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ed25519_rfc8032_test_vector_and_configured_trusted_key() {
        // Exact RFC 8032 vector from tests/test_patch.py::test_ed25519_rfc8032_vector
        let seed_vec =
            hex::decode("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")
                .unwrap();
        let seed: [u8; 32] = seed_vec.try_into().unwrap();
        let pubkey = public_key_from_seed(&seed);
        assert_eq!(
            hex::encode(pubkey),
            "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
        );
        let sig = sign_manifest(&seed, b"");
        assert_eq!(
            hex::encode(sig),
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        );
        assert!(verify_ed25519(&pubkey, b"", &sig));
        assert!(!verify_ed25519(&pubkey, b"x", &sig));

        // Verify configured TRUSTED_PUBLIC_KEYS decode to valid 32-byte Ed25519 points
        for key_hex in TRUSTED_PUBLIC_KEYS {
            let bytes: [u8; 32] = hex::decode(key_hex).unwrap().try_into().unwrap();
            assert!(VerifyingKey::from_bytes(&bytes).is_ok());
        }

        // Verify git_blob_sha_bytes matches git hash-object format
        assert_eq!(
            git_blob_sha_bytes(b"what is up, doc?"),
            "bd9dbf5aae1a3862dd1526723246b20206e5fc37"
        );
    }

    #[test]
    fn apply_update_archive_rolls_back_on_simulated_install_failure() {
        let seed = [7u8; 32];
        let pubkey_hex = hex::encode(public_key_from_seed(&seed));
        let trusted = [pubkey_hex.as_str()];

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("slipsurface")).unwrap();
        fs::write(root.join("main.py"), b"old_main").unwrap();
        fs::write(root.join("slipsurface/drop.py"), b"drop_me").unwrap();

        let mut files = IndexMap::new();
        files.insert("main.py".to_string(), sha256_bytes(b"new_main"));
        files.insert("slipsurface/added.py".to_string(), sha256_bytes(b"added_body"));
        let manifest = Manifest {
            version: "2026.8.0".to_string(),
            git_ref: None,
            hash: None,
            files,
        };

        let zip_bytes = build_signed_update_zip(
            &manifest,
            &[
                ("main.py", b"new_main"),
                ("slipsurface/added.py", b"added_body"),
            ],
            &seed,
        )
        .unwrap();

        // Fail right before the 2nd install operation (after main.py was already overwritten!)
        let mut fail_on_second = |op_idx: usize, _rel: &str| -> std::io::Result<()> {
            if op_idx == 1 {
                Err(std::io::Error::other("simulated disk write failure"))
            } else {
                Ok(())
            }
        };

        let err = apply_update_archive_internal(
            root,
            &zip_bytes,
            &manifest,
            None,
            Some(&trusted),
            Some(&mut fail_on_second),
        )
        .unwrap_err();
        assert!(err.to_string().contains("simulated disk write failure"));

        // Verify atomic rollback restored main.py, kept drop.py, and left no added.py
        assert_eq!(fs::read(root.join("main.py")).unwrap(), b"old_main");
        assert_eq!(
            fs::read(root.join("slipsurface/drop.py")).unwrap(),
            b"drop_me"
        );
        assert!(!root.join("slipsurface/added.py").exists());
    }
}
