//! Signed releases (docs/design/installer.md, "Signed releases"). A release has `SHA256SUMS` (`<sha256>  <file>` lines)
//! and `SHA256SUMS.sig`, an Ed25519 signature of that file made offline with one of my keys, never in
//! CI. The public keys are built in; an update is only taken when the signature is by one of them and every file matches
//! its line.

use std::collections::HashMap;

use graviola::signing::eddsa::Ed25519VerifyingKey;

pub const SUMS: &str = "SHA256SUMS";
pub const SIGNATURE: &str = "SHA256SUMS.sig";

/// The release keys, each as `openssl pkey -pubout` writes it: one in use, and room for a spare in case that one is lost.
/// The installer has the same ones (a test checks it).
pub const RELEASE_KEY: &str = include_str!("../../../dist/release-key.pem");

fn from_pem(pem: &str) -> Result<Vec<Ed25519VerifyingKey>, String> {
    let keys = pem.split("-----BEGIN PUBLIC KEY-----").skip(1).map(|key| {
        let (body, _) = key
            .split_once("-----END PUBLIC KEY-----")
            .ok_or("a release key has no end")?;
        let body: String = body.split_whitespace().collect();
        let der = data_encoding::BASE64.decode(body.as_bytes());
        let der = der.map_err(|_| "a release key is not readable")?;
        Ed25519VerifyingKey::from_spki_der(&der).map_err(|_| "a release key is not an Ed25519 key")
    });
    keys.collect::<Result<_, &str>>().map_err(Into::into)
}

/// The checksums of a release by file name, when `signature` is the signature of `sums` with one of `keys` (PEM; outside
/// tests `RELEASE_KEY`).
pub fn signed_sums(
    keys: &str,
    sums: &[u8],
    signature: &[u8],
) -> Result<HashMap<String, String>, String> {
    if !from_pem(keys)?
        .iter()
        .any(|key| key.verify(signature, sums).is_ok())
    {
        return Err("the release is not signed with DeckyReloaded's key".into());
    }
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

    fn pem(signer: &Ed25519SigningKey) -> String {
        let mut der = [0; 64];
        let der = signer.public_key().to_spki_der(&mut der).unwrap();
        format!(
            "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n",
            data_encoding::BASE64.encode(der)
        )
    }

    #[test]
    fn the_built_in_keys_are_readable() {
        assert!(!from_pem(RELEASE_KEY).unwrap().is_empty());
    }

    #[test]
    fn a_signature_with_any_of_the_keys_is_taken() {
        let [first, spare, other] = [0; 3].map(|_| Ed25519SigningKey::generate().unwrap());
        let keys = pem(&first) + &pem(&spare);
        let sums = format!("{}  file\n", "a".repeat(64));
        let taken = |keys: &str, signer: &Ed25519SigningKey| {
            signed_sums(keys, sums.as_bytes(), &signer.sign(sums.as_bytes())).is_ok()
        };
        assert!(taken(&keys, &first));
        assert!(taken(&keys, &spare));
        assert!(!taken(&keys, &other));
        assert!(!taken(&pem(&first), &spare));
        assert!(!taken("", &first));
    }

    #[test]
    fn only_the_signed_sums_are_taken() {
        let signer = Ed25519SigningKey::generate().unwrap();
        let pem = pem(&signer);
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
