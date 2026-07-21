//! Deterministic digest and advisory-lock key computation.

use sha2::{Digest, Sha256};

use crate::error::StorageError;

/// Compute SHA-256 over arbitrary bytes, returning a 32-byte digest.
fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let result = hasher.finalize();
    let mut digest = [0u8; 32];
    digest.copy_from_slice(&result);
    digest
}

/// Compute a deterministic SHA-256 digest over the JSON serialization of a
/// complete public pack submission.
///
/// Protocol and pack-reference metadata therefore participate in idempotency
/// alongside the inner event envelope.
pub(crate) fn submission_digest(
    submission: &twin_domain_sdk::PackEventSubmission,
) -> Result<[u8; 32], StorageError> {
    let bytes =
        serde_json::to_vec(submission).map_err(|e| StorageError::Serialization(e.to_string()))?;
    Ok(sha256_bytes(&bytes))
}

/// Compute a stable `i64` advisory-lock key from a producer identifier and
/// idempotency key.
pub(crate) fn advisory_key(producer: &str, key: &str) -> i64 {
    let mut hasher = Sha256::new();
    hasher.update(producer.as_bytes());
    hasher.update(b"\x00");
    hasher.update(key.as_bytes());
    let result = hasher.finalize();
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&result[..8]);
    i64::from_be_bytes(bytes)
}

/// Compute a stable `i64` advisory-lock key from a space UUID (as raw bytes).
pub(crate) fn space_advisory_key(space: &[u8]) -> i64 {
    let result = sha256_bytes(space);
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&result[..8]);
    i64::from_be_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_produces_32_bytes() {
        assert_eq!(sha256_bytes(b"hello").len(), 32);
    }

    #[test]
    fn sha256_is_deterministic() {
        assert_eq!(sha256_bytes(b"hello"), sha256_bytes(b"hello"));
        assert_ne!(sha256_bytes(b"hello"), sha256_bytes(b"world"));
    }

    #[test]
    fn advisory_key_is_deterministic() {
        assert_eq!(
            advisory_key("producer-1", "key-1"),
            advisory_key("producer-1", "key-1")
        );
    }

    #[test]
    fn advisory_key_differs_by_producer() {
        assert_ne!(
            advisory_key("producer-1", "key-1"),
            advisory_key("producer-2", "key-1")
        );
    }

    #[test]
    fn advisory_key_differs_by_key() {
        assert_ne!(
            advisory_key("producer-1", "key-1"),
            advisory_key("producer-1", "key-2")
        );
    }

    #[test]
    fn space_advisory_key_is_deterministic() {
        assert_eq!(space_advisory_key(&[1; 16]), space_advisory_key(&[1; 16]));
        assert_ne!(space_advisory_key(&[1; 16]), space_advisory_key(&[2; 16]));
    }
}
