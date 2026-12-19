//! Release integrity: `SHA256SUMS.txt` must carry a valid minisign signature from one of
//! [`PUBLIC_KEYS`], and each downloaded asset must match its line in that file.

/// minisign public keys (the `RW…` line of `minisign.pub`) trusted to sign releases.
/// Keep the previous key here for one release when rotating (see docs/RELEASING.md).
/// While this is empty the updater can still notify, but refuses to install anything.
pub const PUBLIC_KEYS: &[&str] = &[
    // C98A7DA17B2491A4 (Ed25519, created 2026-12-19)
    "RWSkkSR7oX2KySd61u9VlecvU6toC3DjYiZuhRgVakAIuaEBWkqWTcnw",
];

pub type Sha256Hash = [u8; 32];

/// Checks `sig` (contents of `SHA256SUMS.txt.minisig`) over `sums` against any key in `keys`.
pub fn verify_sums(sums: &[u8], sig: &str, keys: &[&str]) -> Result<(), String> {
    if keys.is_empty() {
        return Err("this build has no update signing key".into());
    }
    let signature = minisign_verify::Signature::decode(sig)
        .map_err(|e| format!("bad release signature: {e}"))?;
    for key in keys {
        let Ok(pk) = minisign_verify::PublicKey::from_base64(key) else { continue };
        // Legacy (non-prehashed) signatures are refused: current minisign never makes them.
        if pk.verify(sums, &signature, false).is_ok() {
            return Ok(());
        }
    }
    Err("release signature does not match a trusted key".into())
}

/// Finds `file_name` in a `sha256sum`-style listing (`<hex>  <name>` or `<hex> *<name>`).
/// Hex case is ignored: the Windows build writes upper case.
pub fn expected_hash(sums: &str, file_name: &str) -> Option<Sha256Hash> {
    sums.lines().find_map(|line| {
        let (hex, name) = line.trim().split_once(char::is_whitespace)?;
        let name = name.trim_start().trim_start_matches('*');
        (name == file_name).then(|| parse_hex(hex)).flatten()
    })
}

fn parse_hex(hex: &str) -> Option<Sha256Hash> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine;
    use blake2::{Blake2b512, Digest as _};
    use ed25519_dalek::{Signer, SigningKey};

    const KEY_ID: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

    fn keypair(seed: u8) -> (SigningKey, String) {
        let sk = SigningKey::from_bytes(&[seed; 32]);
        let mut pk = b"Ed".to_vec();
        pk.extend_from_slice(&KEY_ID);
        pk.extend_from_slice(sk.verifying_key().as_bytes());
        (sk, B64.encode(pk))
    }

    /// Builds a minisign (prehashed "ED") signature file the way `minisign -S` does.
    fn sign(sk: &SigningKey, msg: &[u8]) -> String {
        let digest = Blake2b512::digest(msg);
        let sig = sk.sign(&digest).to_bytes();
        let mut sig_blob = b"ED".to_vec();
        sig_blob.extend_from_slice(&KEY_ID);
        sig_blob.extend_from_slice(&sig);
        let trusted = "AirMedia test";
        let mut global = sig.to_vec();
        global.extend_from_slice(trusted.as_bytes());
        let global_sig = sk.sign(&global).to_bytes();
        format!(
            "untrusted comment: test\n{}\ntrusted comment: {trusted}\n{}\n",
            B64.encode(sig_blob),
            B64.encode(global_sig)
        )
    }

    const SUMS: &str = "ABCDEF0123456789abcdef0123456789ABCDEF0123456789abcdef0123456789  airmedia-v1.0.0-windows-x64-setup.exe\n\
        0000000000000000000000000000000000000000000000000000000000000001 *airmedia-v1.0.0-linux-x86_64.tar.gz\n";

    #[test]
    fn embedded_keys_parse() {
        assert!(!PUBLIC_KEYS.is_empty());
        for k in PUBLIC_KEYS {
            minisign_verify::PublicKey::from_base64(k).expect("valid minisign Ed25519 public key");
        }
    }

    #[test]
    fn accepts_valid_signature() {
        let (sk, pk) = keypair(7);
        let sig = sign(&sk, SUMS.as_bytes());
        assert!(verify_sums(SUMS.as_bytes(), &sig, &[&pk]).is_ok());
    }

    #[test]
    fn accepts_any_listed_key() {
        let (_, old) = keypair(1);
        let (sk, new) = keypair(2);
        let sig = sign(&sk, SUMS.as_bytes());
        assert!(verify_sums(SUMS.as_bytes(), &sig, &[&old, &new]).is_ok());
    }

    #[test]
    fn rejects_tampered_sums() {
        let (sk, pk) = keypair(7);
        let sig = sign(&sk, SUMS.as_bytes());
        let tampered = SUMS.replace("ABCDEF", "ABCDE0");
        assert!(verify_sums(tampered.as_bytes(), &sig, &[&pk]).is_err());
    }

    #[test]
    fn rejects_wrong_key_and_no_keys() {
        let (sk, _) = keypair(7);
        let (_, other) = keypair(8);
        let sig = sign(&sk, SUMS.as_bytes());
        assert!(verify_sums(SUMS.as_bytes(), &sig, &[&other]).is_err());
        assert!(verify_sums(SUMS.as_bytes(), &sig, &[]).is_err());
        assert!(verify_sums(SUMS.as_bytes(), "garbage", &[&other]).is_err());
    }

    #[test]
    fn finds_hashes_in_listing() {
        let h = expected_hash(SUMS, "airmedia-v1.0.0-windows-x64-setup.exe").unwrap();
        assert_eq!(h[0], 0xAB);
        assert_eq!(h[31], 0x89);
        let h = expected_hash(SUMS, "airmedia-v1.0.0-linux-x86_64.tar.gz").unwrap();
        assert_eq!(h[31], 1);
        assert!(expected_hash(SUMS, "airmedia-v1.0.0-windows-x64.zip").is_none());
        assert!(expected_hash("zz  x", "x").is_none());
    }
}
