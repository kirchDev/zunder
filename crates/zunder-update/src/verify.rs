use crate::{Client, Error, Product, Transport, Version, client::METADATA};
use flate2::bufread::GzDecoder;
use minisign_verify::{PublicKey, Signature};
use sha2::{Digest, Sha256};
use std::{io::Read, time::Duration};

pub(crate) const MAX_BINARY: usize = 64 * 1024 * 1024;
const SUMS: &str = "SHA256SUMS";

pub(crate) fn digest(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        write!(hex, "{b:02x}").unwrap();
    }
    hex
}

pub struct Verified {
    pub(crate) product: Product,
    pub(crate) version: Version,
    pub(crate) binary: Vec<u8>,
}
impl Verified {
    pub fn executable(&self) -> &[u8] {
        &self.binary
    }
}

/// A bad signature and an authentic asset from another release are distinct
/// failures for clients that report the verification steps individually.
#[derive(Debug, PartialEq, Eq)]
pub enum AssetError {
    Checksum,
    Signature,
    OtherRelease(String),
}

/// Verify a detached minisign signature against the tool's pinned key and
/// bind the bytes to the expected binary, release tag and filename. Return
/// the computed SHA-256 for clients that check the manifest afterwards.
/// Supplying a manifest digest checks it first. This does not verify the
/// manifest itself or make the bytes safe to extract.
pub fn verify_asset(
    key: &PublicKey,
    bin: &str,
    tag: &str,
    file: &str,
    bytes: &[u8],
    signature: &[u8],
    expected_digest: Option<&str>,
) -> Result<String, AssetError> {
    let hash = digest(bytes);
    if expected_digest.is_some_and(|expected| !hash.eq_ignore_ascii_case(expected)) {
        return Err(AssetError::Checksum);
    }
    let sig = std::str::from_utf8(signature)
        .ok()
        .and_then(|s| Signature::decode(s).ok())
        .ok_or(AssetError::Signature)?;
    key.verify(bytes, &sig, false)
        .map_err(|_| AssetError::Signature)?;
    let comment = sig.trusted_comment();
    if !comment_matches(comment, bin, tag, file, &hash) {
        return Err(AssetError::OtherRelease(comment.to_owned()));
    }
    Ok(hash)
}

/// Files already fetched by installers or tools that use a release mirror.
/// The caller pins the public key and selects the version independently.
pub struct SignedRelease<'a> {
    pub manifest: &'a [u8],
    pub manifest_signature: &'a [u8],
    pub archive: &'a [u8],
    pub archive_signature: &'a [u8],
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReleaseError {
    TooLarge,
    Signature(AssetError),
    Checksum,
    Archive,
}

impl Product {
    /// Apply the network updater's bounds, signature bindings and archive
    /// rules to a previously downloaded set of files.
    pub fn verify_release(
        &self,
        version: &Version,
        key: &PublicKey,
        files: SignedRelease<'_>,
    ) -> Result<Verified, ReleaseError> {
        if files.archive.len() > MAX_BINARY
            || [
                files.manifest,
                files.manifest_signature,
                files.archive_signature,
            ]
            .iter()
            .any(|b| b.len() > METADATA)
        {
            return Err(ReleaseError::TooLarge);
        }
        let tag = format!("{}{version}", self.prefix);
        let name = format!("{}-{}.tar.gz", self.bin, self.target);
        let verify = |file: &str, data: &[u8], signature: &[u8]| {
            verify_asset(key, &self.bin, &tag, file, data, signature, None)
                .map_err(ReleaseError::Signature)
        };
        verify(SUMS, files.manifest, files.manifest_signature)?;
        let hash = verify(&name, files.archive, files.archive_signature)?;
        self.unpack_verified(version, &name, &hash, files.manifest, files.archive)
    }

    fn unpack_verified(
        &self,
        version: &Version,
        name: &str,
        hash: &str,
        sums: &[u8],
        archive: &[u8],
    ) -> Result<Verified, ReleaseError> {
        checksum(sums, name, hash).map_err(|_| ReleaseError::Checksum)?;
        let binary = unpack(archive, &self.executable()).ok_or(ReleaseError::Archive)?;
        Ok(Verified {
            binary,
            product: self.clone(),
            version: version.clone(),
        })
    }
}

impl<T: Transport> Client<'_, T> {
    /// Supply the tool's pinned minisign public key, never one from the response.
    pub fn download(&mut self, version: &Version, key: &str) -> Result<Verified, Error> {
        let key = PublicKey::from_base64(key).map_err(|_| Error::InvalidIdentity)?;
        let p = self.product;
        let tag = format!("{}{version}", p.prefix);
        let name = format!("{}-{}.tar.gz", p.bin, p.target);
        let base = format!("https://github.com/{}/releases/download/{tag}", p.repo);
        let deadline = self.transport.now() + Duration::from_secs(120);
        let mut signed = |file: &str, limit| -> Result<_, Error> {
            let bytes = self.read(format!("{base}/{file}"), limit, deadline)?;
            let raw = self.read(format!("{base}/{file}.sig"), METADATA, deadline)?;
            let hash = verify_asset(&key, &p.bin, &tag, file, &bytes, &raw, None)
                .map_err(|_| Error::Signature(file.into()))?;
            Ok((bytes, hash))
        };
        let (sums, _) = signed(SUMS, METADATA)?;
        let (archive, hash) = signed(&name, MAX_BINARY)?;
        p.unpack_verified(version, &name, &hash, &sums, &archive)
            .map_err(|e| match e {
                ReleaseError::Checksum => Error::Checksum,
                _ => Error::Archive,
            })
    }
}

impl Product {
    pub(crate) fn executable(&self) -> String {
        if self.target.split('-').any(|s| s == "windows") {
            format!("{}.exe", self.bin)
        } else {
            self.bin.clone()
        }
    }
}

fn comment_matches(comment: &str, bin: &str, tag: &str, file: &str, hash: &str) -> bool {
    comment == format!("{bin} tag={tag} file={file} sha256={hash}")
}

fn checksum(bytes: &[u8], name: &str, digest: &str) -> Result<(), Error> {
    let mut found = false;
    for line in std::str::from_utf8(bytes)
        .map_err(|_| Error::Checksum)?
        .lines()
    {
        let (hash, file) = line.split_once([' ', '\t']).ok_or(Error::Checksum)?;
        let file = file.trim_start_matches([' ', '\t']);
        let file = file.strip_prefix('*').unwrap_or(file);
        if hash.len() != 64
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            || file.is_empty()
            || file.contains(['/', '\\', '*'])
            || file.contains(char::is_whitespace)
        {
            return Err(Error::Checksum);
        }
        if file == name {
            if found || !hash.eq_ignore_ascii_case(digest) {
                return Err(Error::Checksum);
            }
            found = true;
        }
    }
    found.then_some(()).ok_or(Error::Checksum)
}

// Inspect raw entries so extension records cannot override a checked name.
// Consume the gzip trailer and reject hidden members after tar's end marker.
fn unpack(input: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut tar = tar::Archive::new(GzDecoder::new(input));
    let mut binary = Vec::new();
    {
        let mut entries = tar.entries().ok()?.raw(true);
        let mut entry = entries.next()?.ok()?;
        let h = entry.header();
        if !h.entry_type().is_file()
            || h.path_bytes().as_ref() != name.as_bytes()
            || h.mode().ok()? & 0o111 == 0
            || !(1..=MAX_BINARY as u64).contains(&entry.size())
        {
            return None;
        }
        entry.read_to_end(&mut binary).ok()?;
        if binary.len() as u64 != entry.size() {
            return None;
        }
    }
    let mut gzip = tar.into_inner();
    let mut tail = Vec::new();
    (&mut gzip)
        .take((METADATA + 1) as u64)
        .read_to_end(&mut tail)
        .ok()?;
    // bsdtar can pad the signed gzip stream to the next 20-record block.
    // Only that exact zero fill is padding. A second stream is never valid.
    const BLOCK: usize = 20 * 512;
    let padding = gzip.into_inner();
    let complete = padding.is_empty()
        || (input.len().is_multiple_of(BLOCK)
            && padding.len() < BLOCK
            && padding.iter().all(|b| *b == 0));
    (complete
        && (1024..=METADATA).contains(&tail.len())
        && (binary.len() + tail.len()).is_multiple_of(512)
        && tail.iter().all(|b| *b == 0))
    .then_some(binary)
}

#[cfg(test)]
mod conformance;
