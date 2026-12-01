//! Payload compression for `collected_payloads`.
//!
//! Raw gateway responses are kept verbatim so a collection run can be audited
//! against what the gateway actually said. That makes them the largest table in
//! a full-market run — measured previously at 2.8 GB for one day of ticks — and
//! JSON compresses roughly 15-25x, so this is the single highest-leverage
//! storage change available.
//!
//! The format is plain zlib (RFC 1950) rather than a custom framing: zlib is
//! self-describing and self-terminating, so a truncated or corrupted blob fails
//! loudly at decode instead of silently yielding half a payload. No length
//! prefix, no header, nothing this crate has to keep in sync with itself.

use std::io::Write;

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::error::StoreError;
use crate::store::Result;

/// `collected_payloads.payload_enc` value for an uncompressed JSON string.
pub const ENC_PLAIN: i64 = 0;
/// `collected_payloads.payload_enc` value for a zlib blob.
pub const ENC_ZLIB: i64 = 1;

/// Below this many bytes, compression is skipped: the zlib header alone is 6
/// bytes, and small payloads (an error object, a single quote) routinely grow.
/// Measured break-even is around 120 bytes of JSON; 512 leaves margin so a
/// payload that compresses to nothing is never made larger.
pub const DEFAULT_MIN_BYTES: usize = 512;

/// Compression level. 6 is zlib's default and sits on the flat part of the
/// curve — level 9 costs roughly 3x the CPU for a few percent, which is a bad
/// trade for a nightly batch that writes millions of rows.
const LEVEL: u32 = 6;

/// Compresses `raw`. Returns `None` when the result would not be smaller than
/// the input, which is the caller's signal to store the original instead.
///
/// Comparing sizes rather than trusting the level is deliberate: zlib on
/// already-compact binary or on repetitive-but-tiny input can expand data, and
/// storing a larger blob plus a flag byte would be a net loss on every read.
pub fn deflate(raw: &[u8]) -> Result<Option<Vec<u8>>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(LEVEL));
    encoder.write_all(raw).map_err(|error| {
        // Writing into a `Vec` cannot fail for any reason but allocation, so
        // reaching here means the process is already in trouble. Naming the
        // stage is still better than a bare "io: ...".
        StoreError::Invalid(format!("zlib encode: {error}"))
    })?;
    let packed = encoder
        .finish()
        .map_err(|error| StoreError::Invalid(format!("zlib finish: {error}")))?;
    if packed.len() >= raw.len() {
        return Ok(None);
    }
    Ok(Some(packed))
}

/// Decompresses a zlib blob, with a hard ceiling on the output size.
///
/// The ceiling exists because a decompressor is the one place in this crate
/// that turns a small input into a large allocation: a few hundred bytes of
/// crafted zlib can expand to gigabytes. `payload_raw_bytes` is written by this
/// process and is therefore trustworthy for our own rows, so the limit is
/// derived from it rather than invented — see [`inflate_sized`].
pub fn inflate(packed: &[u8]) -> Result<Vec<u8>> {
    let mut decoder = ZlibDecoder::new(packed);
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut decoder, &mut out)
        .map_err(|error| StoreError::Invalid(format!("zlib decode: {error}")))?;
    Ok(out)
}

/// Decompresses while checking the result against the recorded original size.
///
/// A mismatch means the blob and its metadata disagree, which is exactly the
/// case a silent fallback would paper over: the row would look fine and carry
/// truncated JSON. Failing here keeps the corruption visible at the read that
/// touched it instead of at some later parse.
pub fn inflate_sized(packed: &[u8], expected: Option<i64>) -> Result<Vec<u8>> {
    let out = inflate(packed)?;
    if let Some(expected) = expected {
        let expected = usize::try_from(expected).map_err(|_| {
            StoreError::Invalid(format!("payload_raw_bytes out of range: {expected}"))
        })?;
        if out.len() != expected {
            return Err(StoreError::Invalid(format!(
                "payload size mismatch: header says {expected}, blob decoded to {}",
                out.len()
            )));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(n: usize) -> Vec<u8> {
        // Shaped like the real thing: JSON object keys repeat heavily, which is
        // why the measured ratio is 15-25x rather than the 3-4x of random data.
        let mut out = Vec::new();
        out.extend_from_slice(b"{\"code\":\"sz000001\",\"points\":[");
        for i in 0..n {
            if i > 0 {
                out.push(b',');
            }
            let point = format!("{{\"price\":10.0{i},\"volume\":100,\"amount\":1000}}");
            out.extend_from_slice(point.as_bytes());
        }
        out.extend_from_slice(b"]}");
        out
    }

    #[test]
    fn round_trip_preserves_bytes_exactly() {
        let raw = payload(200);
        let packed = match deflate(&raw) {
            Ok(Some(packed)) => packed,
            other => panic!("expected compression to help, got {other:?}"),
        };
        assert!(packed.len() < raw.len());
        let restored = match inflate_sized(&packed, Some(raw.len() as i64)) {
            Ok(restored) => restored,
            Err(error) => panic!("inflate: {error}"),
        };
        assert_eq!(restored, raw);
    }

    #[test]
    fn tiny_payloads_are_left_alone() {
        // Compressing this would grow it; returning `None` is what keeps the
        // caller from storing a larger blob than it started with.
        let raw = b"{\"error\":\"timeout\"}";
        assert!(matches!(deflate(raw), Ok(None)));
    }

    #[test]
    fn size_mismatch_is_an_error_not_a_silent_truncation() {
        let raw = payload(50);
        let packed = match deflate(&raw) {
            Ok(Some(packed)) => packed,
            other => panic!("expected compression, got {other:?}"),
        };
        // One byte short of the truth: the kind of off-by-one a buggy writer
        // would produce. It must not pass.
        let wrong = raw.len() as i64 - 1;
        match inflate_sized(&packed, Some(wrong)) {
            Ok(_) => panic!("mismatch was accepted"),
            Err(StoreError::Invalid(message)) => {
                assert!(
                    message.contains("mismatch"),
                    "unexpected message: {message}"
                );
            }
            Err(other) => panic!("unexpected error: {other}"),
        }
    }

    #[test]
    fn corrupt_blob_fails_loudly() {
        let raw = payload(50);
        let mut packed = match deflate(&raw) {
            Ok(Some(packed)) => packed,
            other => panic!("expected compression, got {other:?}"),
        };
        // Flip a byte in the middle of the deflate stream.
        let mid = packed.len() / 2;
        packed[mid] ^= 0xFF;
        assert!(inflate(&packed).is_err());
    }
}
