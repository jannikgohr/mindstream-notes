use sha2::{Digest, Sha256};

/// sha256 of an asset's bytes, lowercase hex. The dedup key, paired with the
/// share scope.
pub fn content_hash(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        // Writing into a String is infallible; the Result only exists to
        // satisfy the fmt::Write trait.
        let _ = write!(out, "{byte:02x}");
    }
    out
}
