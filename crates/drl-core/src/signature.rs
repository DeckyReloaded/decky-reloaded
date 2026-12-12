//! Signed releases (docs/design/installer.md, "Signed releases"). A release has `SHA256SUMS` (`<sha256>  <file>` lines)
//! and `SHA256SUMS.sig`, an Ed25519 signature of that file made offline with the maintainer's key, never in CI. The
//! public key is built in; an update is only taken when the signature is right and every file matches its line.

use std::collections::HashMap;

use graviola::signing::eddsa::Ed25519VerifyingKey;

pub const SUMS: &str = "SHA256SUMS";
pub const SIGNATURE: &str = "SHA256SUMS.sig";

/// The release key, as `openssl pkey -pubout` writes it. The installer has the same key (a test checks it).
pub const RELEASE_KEY: &str = include_str!("../../../dist/release-key.pem");

fn from_pem(pem: &str) -> Result<Ed25519VerifyingKey, String> {
    let body: String = pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    let der = data_encoding::BASE64.decode(body.trim().as_bytes());
    let der = der.map_err(|_| "the release key is not readable")?;
    Ed25519VerifyingKey::from_spki_der(&der)
        .map_err(|_| "the release key is not an Ed25519 key".into())
}

/// The checksums of a release by file name, when `signature` is the signature of `sums` with `key` (PEM; outside tests
/// `RELEASE_KEY`).
pub fn signed_sums(
    key: &str,
    sums: &[u8],
    signature: &[u8],
) -> Result<HashMap<String, String>, String> {
    from_pem(key)?
        .verify(signature, sums)
        .map_err(|_| "the release is not signed with DeckyReloaded's key")?;
    let sums = std::str::from_utf8(sums).map_err(|_| "SHA256SUMS is not text")?;
    let lines = sums
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let (sum, name) = line
                .split_once(char::is_whitespace)
                .ok_or("SHA256SUMS is not readable")?;
            let name = name.trim_start().trim_start_matches('*'); // `*`: sha256sum's binary mode
            let is_sum = sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit());
            if !is_sum || name.is_empty() {
                return Err("SHA256SUMS is not readable");
            }
            Ok((name.to_owned(), sum.to_ascii_lowercase()))
        });
    lines.collect::<Result<_, _>>().map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use graviola::signing::eddsa::Ed25519SigningKey;

    use super::*;

    #[test]
    fn the_built_in_key_is_readable() {
        from_pem(RELEASE_KEY).unwrap();
    }

    #[test]
    fn only_the_signed_sums_are_taken() {
        let signer = Ed25519SigningKey::generate().unwrap();
        let mut der = [0; 64];
        let der = signer.public_key().to_spki_der(&mut der).unwrap();
        let pem = format!(
            "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n",
            data_encoding::BASE64.encode(der)
        );
        let sums = format!(
            "{}  decky-reloaded-x86_64.tar.gz\n{} *python-1-x86_64.tar.gz\n",
            "A".repeat(64),
            "b".repeat(64)
        );
        let signature = signer.sign(sums.as_bytes());
        let taken = signed_sums(&pem, sums.as_bytes(), &signature).unwrap();
        assert_eq!(taken["decky-reloaded-x86_64.tar.gz"], "a".repeat(64));
        assert_eq!(taken["python-1-x86_64.tar.gz"], "b".repeat(64));
        assert!(signed_sums(&pem, format!("{sums}x").as_bytes(), &signature).is_err());
        assert!(signed_sums(&pem, sums.as_bytes(), &signature[1..]).is_err());
        let unsigned = format!("{} decky-reloaded-x86_64.tar.gz\n", "a".repeat(63));
        assert!(signed_sums(&pem, unsigned.as_bytes(), &signer.sign(unsigned.as_bytes())).is_err());
        assert!(signed_sums(RELEASE_KEY, sums.as_bytes(), &signature).is_err());
    }
}
