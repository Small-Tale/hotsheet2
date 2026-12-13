use sha2::{Digest, Sha256};

/// Sign a synthetic GitHub payload with the fixture's short secret.
pub fn signature(secret: &[u8], payload: &[u8]) -> String {
    let mut key = [0_u8; 64];
    key[..secret.len()].copy_from_slice(secret);
    let mut inner = Sha256::new();
    for byte in key {
        inner.update([byte ^ 0x36]);
    }
    inner.update(payload);
    let mut outer = Sha256::new();
    for byte in key {
        outer.update([byte ^ 0x5c]);
    }
    outer.update(inner.finalize());
    format!("sha256={:x}", outer.finalize())
}
