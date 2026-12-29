use super::*;

const LINUX: &str = "gitignore-sync-x86_64-unknown-linux-musl.tar.gz";
const WINDOWS: &str = "forgemap-x86_64-pc-windows-msvc.tar.gz";
const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OTHER: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

fn archive(names: &[&str]) -> Vec<u8> {
    use flate2::{Compression, write::GzEncoder};

    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for name in names {
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o755);
        header.set_size(4);
        tar.append_data(&mut header, name, &b"demo"[..]).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

macro_rules! release_cases {
    ($name:ident, $bin:literal, $tag:literal, $asset:expr, $executable:literal) => {
        mod $name {
            use super::*;

            #[test]
            fn archive_single_executable() {
                let bytes = archive(&[$executable]);
                let actual = unpack(&bytes, $executable);
                assert_eq!(
                    actual.as_deref(),
                    Some(&b"demo"[..]),
                    "expected executable bytes"
                );
            }

            #[test]
            fn archive_extra_member() {
                let bytes = archive(&[$executable, "helper"]);
                assert_eq!(unpack(&bytes, $executable), None, "expected rejection");
            }

            fn check_sum(input: String, digest: &str, expected: bool) {
                let actual = checksum(input.as_bytes(), $asset, digest);
                assert!(
                    matches!(
                        (expected, &actual),
                        (true, Ok(())) | (false, Err(Error::Checksum))
                    ),
                    "expected match={expected} for {} with {digest}, got {actual:?} for {input:?}",
                    $asset
                );
            }

            #[test]
            fn checksum_one_match() {
                check_sum(
                    format!("{OTHER}  other.tar.gz\n{HASH}  {}\n", $asset),
                    HASH,
                    true,
                );
            }

            #[test]
            fn checksum_normalized() {
                check_sum(
                    format!("{} *{}\r\n", HASH.to_ascii_uppercase(), $asset),
                    HASH,
                    true,
                );
            }

            #[test]
            fn checksum_different_digest() {
                check_sum(format!("{HASH}  {}\n", $asset), OTHER, false);
            }

            #[test]
            fn checksum_missing() {
                check_sum(format!("{HASH}  other.tar.gz\n"), HASH, false);
            }

            #[test]
            fn checksum_duplicate() {
                let name = $asset;
                let upper = HASH.to_ascii_uppercase();
                check_sum(format!("{HASH}  {name}\n{upper} *{name}\r\n"), HASH, false);
            }

            fn check_comment(file: &str, digest: &str, stated_file: &str, expected: bool) {
                let payload = format!("{} tag={} file={stated_file} sha256={digest}", $bin, $tag);
                let actual = comment_matches(&payload, $bin, $tag, file, digest);
                assert_eq!(
                    actual, expected,
                    "expected match={expected} for {file}, got {actual} for {payload}"
                );
            }

            #[test]
            fn trusted_comment_archive() {
                check_comment($asset, HASH, $asset, true);
            }

            #[test]
            fn trusted_comment_sums() {
                check_comment("SHA256SUMS", OTHER, "SHA256SUMS", true);
            }

            #[test]
            fn trusted_comment_wrong_file() {
                check_comment($asset, HASH, "SHA256SUMS", false);
            }
        }
    };
}

release_cases!(forgemap, "forgemap", "v0.27.0", WINDOWS, "forgemap.exe");
release_cases!(
    gitignore_sync,
    "gitignore-sync",
    "v0.13.0",
    LINUX,
    "gitignore-sync"
);
