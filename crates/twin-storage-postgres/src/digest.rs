//! Deterministic digest and advisory-lock key computation.

use sha2::{Digest, Sha256};
use time::OffsetDateTime;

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

fn canonical_decimal(input: &str) -> String {
    let (negative, unsigned) = input
        .strip_prefix('-')
        .map_or((false, input), |value| (true, value));
    let (mantissa, exponent) =
        unsigned
            .split_once(['e', 'E'])
            .map_or((unsigned, 0_i64), |(value, exponent)| {
                (
                    value,
                    exponent
                        .parse::<i64>()
                        .expect("serde_json emits a bounded numeric exponent"),
                )
            });
    let (integer, fraction) = mantissa
        .split_once('.')
        .map_or((mantissa, ""), |parts| parts);
    let mut digits = format!("{integer}{fraction}");
    let mut decimal_exponent =
        exponent - i64::try_from(fraction.len()).expect("JSON number length fits i64");
    let first_nonzero = digits.find(|character| character != '0');
    let Some(first_nonzero) = first_nonzero else {
        return "0".into();
    };
    digits.drain(..first_nonzero);
    while digits.ends_with('0') {
        digits.pop();
        decimal_exponent += 1;
    }
    format!(
        "{}{digits}e{decimal_exponent}",
        if negative { "-" } else { "" }
    )
}

fn push_len_prefixed(output: &mut Vec<u8>, bytes: &[u8]) {
    output.extend_from_slice(
        &u64::try_from(bytes.len())
            .expect("JSON identity component length fits u64")
            .to_be_bytes(),
    );
    output.extend_from_slice(bytes);
}

fn write_canonical_jsonb(value: &serde_json::Value, output: &mut Vec<u8>) {
    match value {
        serde_json::Value::Null => output.push(b'n'),
        serde_json::Value::Bool(value) => output.push(if *value { b't' } else { b'f' }),
        serde_json::Value::Number(number) => {
            output.push(b'd');
            push_len_prefixed(output, canonical_decimal(&number.to_string()).as_bytes());
        }
        serde_json::Value::String(value) => {
            output.push(b's');
            push_len_prefixed(output, value.as_bytes());
        }
        serde_json::Value::Array(values) => {
            output.push(b'a');
            output.extend_from_slice(
                &u64::try_from(values.len())
                    .expect("JSON array length fits u64")
                    .to_be_bytes(),
            );
            for value in values {
                write_canonical_jsonb(value, output);
            }
        }
        serde_json::Value::Object(values) => {
            output.push(b'o');
            output.extend_from_slice(
                &u64::try_from(values.len())
                    .expect("JSON object length fits u64")
                    .to_be_bytes(),
            );
            let mut entries: Vec<_> = values.iter().collect();
            entries.sort_unstable_by(|left, right| left.0.as_bytes().cmp(right.0.as_bytes()));
            for (key, value) in entries {
                push_len_prefixed(output, key.as_bytes());
                write_canonical_jsonb(value, output);
            }
        }
    }
}

/// Hash a JSON value according to the structural equality relevant to
/// PostgreSQL `JSONB`, including decimal-number equality (`1 == 1.0`) and
/// object-key order independence.
pub(crate) fn canonical_jsonb_digest(value: &serde_json::Value) -> [u8; 32] {
    let mut canonical = Vec::new();
    write_canonical_jsonb(value, &mut canonical);
    sha256_bytes(&canonical)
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

/// Canonicalize an instant to the precision and representation used by
/// PostgreSQL `TIMESTAMPTZ` through SQLx. OffsetDateTime's serde form retains
/// the caller's offset and nanoseconds, while PostgreSQL stores UTC
/// microseconds; deterministic projection identities must follow the latter.
pub(crate) fn postgres_timestamp_micros(value: Option<OffsetDateTime>) -> Option<i64> {
    value.map(|timestamp| {
        // SQLx encodes `TIMESTAMPTZ` as whole microseconds from PostgreSQL's
        // 2000-01-01 epoch. Division truncates toward zero; using the Unix
        // epoch would differ for pre-2000 sub-microsecond instants.
        const POSTGRES_EPOCH_NANOS: i128 = 946_684_800_i128 * 1_000_000_000;
        i64::try_from((timestamp.unix_timestamp_nanos() - POSTGRES_EPOCH_NANOS) / 1_000)
            .expect("OffsetDateTime microseconds fit in i64")
    })
}

/// Return the exact UTC value that a SQLx/PostgreSQL `TIMESTAMPTZ` round-trip
/// exposes for an input instant.
pub(crate) fn postgres_timestamp_value(value: Option<OffsetDateTime>) -> Option<OffsetDateTime> {
    postgres_timestamp_micros(value).map(|micros| {
        OffsetDateTime::from_unix_timestamp(946_684_800).expect("PostgreSQL epoch")
            + time::Duration::microseconds(micros)
    })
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
    fn postgres_timestamp_identity_uses_utc_microsecond_precision() {
        let utc = OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("timestamp");
        let offset = utc.to_offset(time::UtcOffset::from_hms(9, 0, 0).expect("offset"));
        assert_eq!(
            postgres_timestamp_micros(Some(utc)),
            postgres_timestamp_micros(Some(offset))
        );
        assert_eq!(
            postgres_timestamp_micros(Some(utc)),
            postgres_timestamp_micros(Some(utc + time::Duration::nanoseconds(999)))
        );
        let pg_epoch = OffsetDateTime::from_unix_timestamp(946_684_800).expect("PostgreSQL epoch");
        assert_eq!(
            postgres_timestamp_micros(Some(pg_epoch - time::Duration::nanoseconds(500))),
            postgres_timestamp_micros(Some(pg_epoch)),
            "pre-epoch truncation must match SQLx's PostgreSQL-epoch encoding"
        );
        assert_eq!(
            postgres_timestamp_value(Some(pg_epoch - time::Duration::nanoseconds(500))),
            Some(pg_epoch)
        );
    }

    #[test]
    fn canonical_jsonb_identity_matches_numeric_and_object_equality() {
        assert_eq!(
            canonical_jsonb_digest(&serde_json::json!({"a": 1, "b": [1.2, -0.0]})),
            canonical_jsonb_digest(&serde_json::json!({"b": [1.20, 0], "a": 1.0}))
        );
        assert_ne!(
            canonical_jsonb_digest(&serde_json::json!([1, 2])),
            canonical_jsonb_digest(&serde_json::json!([2, 1]))
        );
        assert_ne!(
            canonical_jsonb_digest(&serde_json::json!("1")),
            canonical_jsonb_digest(&serde_json::json!(1))
        );
    }

    #[test]
    fn space_advisory_key_is_deterministic() {
        assert_eq!(space_advisory_key(&[1; 16]), space_advisory_key(&[1; 16]));
        assert_ne!(space_advisory_key(&[1; 16]), space_advisory_key(&[2; 16]));
    }
}
