//! Pure-Rust Ed25519 (RFC 8032) manifest signature verification, SHA-256, and Git-blob SHA-1
//! utilities (`slipsurface.patch.signing` & `slipsurface.patch.core`).

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use ssiq_core::TRUSTED_PUBLIC_KEYS;

use crate::{ExchangeError, Result};

/// Compute lowercase hex SHA-256 digest of `data` (`slipsurface.patch.core.sha256_of`).
pub fn sha256_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

/// Compute lowercase hex Git blob SHA-1 digest (`"blob <len>\0" + data`)
/// (`slipsurface.patch.core.git_blob_sha_bytes`).
pub fn git_blob_sha_bytes(data: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("blob {}\0", data.len()).as_bytes());
    hasher.update(data);
    hex::encode(hasher.finalize())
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
pub fn verify_manifest(manifest: &[u8], signature_hex: &str, keys: Option<&[&str]>) -> Result<bool> {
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
}
