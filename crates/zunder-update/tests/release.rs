use flate2::{Compression, write::GzEncoder};
use minisign::{KeyAlgorithm, KeyPair};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, io::Cursor, time::Instant};
use zunder_update::*;

const NAME: &str = "demo-x86_64-unknown-linux-musl.tar.gz";
fn product() -> Product {
    Product::new("kirchDev/demo", "demo", "x86_64-unknown-linux-musl", "v").unwrap()
}
fn keys() -> KeyPair {
    KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap()
}
fn archive(names: &[&str], data: &[u8]) -> Vec<u8> {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for name in names {
        let mut h = tar::Header::new_gnu();
        h.set_mode(0o755);
        h.set_size(data.len() as u64);
        h.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        h.set_cksum();
        tar.append(&h, data).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

#[derive(Clone)]
struct Server(HashMap<String, Vec<u8>>);
impl Transport for Server {
    type Body = Cursor<Vec<u8>>;
    fn get(&mut self, url: &str, _: Instant) -> Result<Response<Self::Body>, Error> {
        let body = if url == "https://api.github.com/repos/kirchDev/demo/releases/latest" {
            br#"{"tag_name":"v2.0.0"}"#.to_vec()
        } else {
            let file = url
                .strip_prefix("https://github.com/kirchDev/demo/releases/download/")
                .unwrap()
                .split_once('/')
                .unwrap()
                .1;
            self.0.get(file).ok_or(Error::Transport)?.clone()
        };
        Ok(Response::Ok {
            length: Some(body.len() as u64),
            body: Cursor::new(body),
        })
    }
}
fn signed(keys: &KeyPair, tar: &[u8], sums: &str, tag: &str) -> Server {
    signed_asset(keys, tar, sums, tag, NAME)
}
fn signed_asset(keys: &KeyPair, tar: &[u8], sums: &str, tag: &str, asset: &str) -> Server {
    let mut files = HashMap::new();
    for (name, data) in [(asset, tar), ("SHA256SUMS", sums.as_bytes())] {
        let comment = format!("demo tag={tag} file={name} sha256={}", hex(data));
        let sig = minisign::sign(Some(&keys.pk), &keys.sk, data, Some(&comment), None).unwrap();
        files.insert(name.into(), data.to_vec());
        files.insert(format!("{name}.sig"), sig.to_string().into_bytes());
    }
    Server(files)
}
fn release(key: &KeyPair, files: &[&str]) -> Server {
    let tar = archive(files, b"new");
    signed(
        key,
        &tar,
        &format!("{} *{NAME}\r\n", hex(&tar).to_uppercase()),
        "v2.0.0",
    )
}
#[test]
fn only_the_verified_root_executable_survives() {
    let signer = keys();
    let fetch = |server| {
        Client::new(&product(), server).download(&"2.0.0".parse().unwrap(), &signer.pk.to_base64())
    };
    let good = release(&signer, &["demo"]);
    assert_eq!(fetch(good.clone()).unwrap().executable(), b"new");
    assert!(fetch(release(&keys(), &["demo"])).is_err());
    for names in [
        vec!["demo", "helper"],
        vec!["../demo"],
        vec!["/demo"],
        vec!["helper"],
        vec![],
    ] {
        assert!(fetch(release(&signer, &names)).is_err());
    }
    let tar = &good.0[NAME];
    let hash = hex(tar);
    let line = format!("{hash}  {NAME}\n");
    let wrong = "0".repeat(64);
    for sums in [
        format!("{hash}  other"),
        line.repeat(2),
        format!("{line}{hash} *{NAME}"),
        format!("{line}{wrong} *{NAME}"),
        format!("{wrong}  {NAME}"),
        format!("SHA256 ({NAME}) = {hash}"),
    ] {
        assert!(fetch(signed(&signer, tar, &sums, "v2.0.0")).is_err());
    }
    for file in ["SHA256SUMS.sig".to_string(), format!("{NAME}.sig")] {
        let mut bad = good.clone();
        bad.0.insert(
            file.clone(),
            signed(
                &signer,
                tar,
                std::str::from_utf8(&good.0["SHA256SUMS"]).unwrap(),
                "v1.0.0",
            )
            .0[&file]
                .clone(),
        );
        assert!(fetch(bad).is_err());
    }
    for file in good.0.keys() {
        let mut bad = good.clone();
        bad.0.get_mut(file).unwrap().truncate(3);
        assert!(fetch(bad).is_err());
    }
    let mut changed = good.clone();
    changed
        .0
        .get_mut("SHA256SUMS")
        .unwrap()
        .retain(|&b| b != b'\r');
    assert!(fetch(changed).is_err());
}
fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(unix)]
fn installed(p: &Product, key: &KeyPair, dir: &std::path::Path) -> Installation {
    use std::{fs, os::unix::fs::PermissionsExt};
    let tar = archive(&["demo"], b"old");
    let server = signed(key, &tar, &format!("{}  {NAME}", hex(&tar)), "v1.0.0");
    let old = Client::new(p, server)
        .download(&"1.0.0".parse().unwrap(), &key.pk.to_base64())
        .unwrap();
    let bin = dir.join("demo");
    fs::write(&bin, old.executable()).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(dir.join(".demo.receipt"), old.receipt(dir).unwrap()).unwrap();
    Installation::new(
        dir,
        BuildIdentity::release("1.0.0", Some("1.0.0")).unwrap(),
        b"old",
    )
    .unwrap()
}
#[cfg(unix)]
#[test]
fn detect_requires_trusted_current_evidence_even_in_a_writable_directory() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let p = product();
    let install = installed(&p, &keys(), dir.path());
    let receipt = dir.path().join(".demo.receipt");
    let detect = |owner| p.detect(&install, owner).unwrap();
    assert_eq!(detect(Ownership::Unmanaged), Kind::Standalone);
    assert_eq!(detect(Ownership::Managed), Kind::Conflict);
    assert_eq!(detect(Ownership::Unknown), Kind::Unknown);
    fs::set_permissions(&receipt, fs::Permissions::from_mode(0o666)).unwrap();
    assert!(p.detect(&install, Ownership::Unmanaged).is_err());
    fs::set_permissions(&receipt, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&receipt, "stale").unwrap();
    assert_eq!(detect(Ownership::Unmanaged), Kind::Conflict);
    fs::remove_file(&receipt).unwrap();
    assert_eq!(detect(Ownership::Unmanaged), Kind::Receiptless);
    assert_eq!(detect(Ownership::Managed), Kind::Managed);
    fs::write(dir.path().join("demo"), "changed").unwrap();
    assert_eq!(detect(Ownership::Unmanaged), Kind::Conflict);
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o775)).unwrap();
    assert!(p.detect(&install, Ownership::Unmanaged).is_err());
}

#[cfg(unix)]
#[test]
fn explicit_update_rechecks_ownership_and_installs_only_a_verified_pair() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let p = product();
    let key = keys();
    let install = installed(&p, &key, dir.path());
    let receipt = dir.path().join(".demo.receipt");
    let bin = dir.path().join("demo");
    let before = fs::read(&receipt).unwrap();
    let public = key.pk.to_base64();
    let server = release(&key, &["demo"]);
    let mut client = Client::new(&p, server.clone());
    let unmanaged = || Ownership::Unmanaged;
    assert!(
        client
            .self_update(&install, &public, || Ownership::Managed)
            .is_err()
    );
    let mut calls = 0;
    assert!(
        client
            .self_update(&install, &public, || {
                calls += 1;
                if calls < 3 {
                    Ownership::Unmanaged
                } else {
                    Ownership::Managed
                }
            })
            .is_err()
    );
    for bad in [release(&keys(), &["demo"]), release(&key, &["../demo"])] {
        assert!(
            Client::new(&p, bad)
                .self_update(&install, &public, unmanaged)
                .is_err()
        );
    }
    assert_eq!(fs::read(&bin).unwrap(), b"old");
    assert_eq!(fs::read(&receipt).unwrap(), before);
    fs::remove_file(&receipt).unwrap();
    assert!(client.self_update(&install, &public, unmanaged).is_err());
    assert!(!receipt.exists());
    fs::write(&receipt, &before).unwrap();
    assert_eq!(
        client.self_update(&install, &public, unmanaged).unwrap(),
        Update::Updated
    );
    assert_eq!(fs::read(&bin).unwrap(), b"new");
    let new = Installation::new(
        dir.path(),
        BuildIdentity::release("2.0.0", Some("2.0.0")).unwrap(),
        b"new",
    )
    .unwrap();
    assert_eq!(p.detect(&new, unmanaged()).unwrap(), Kind::Standalone);
    assert_eq!(
        client.self_update(&new, &public, unmanaged).unwrap(),
        Update::Current
    );
    assert!(client.self_update(&install, &public, unmanaged).is_err());
}

#[cfg(unix)]
#[test]
fn transition_requires_tool_specific_proof_and_warns_without_issuing_a_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let p = product();
    let key = keys();
    let install = installed(&p, &key, dir.path());
    let receipt = dir.path().join(".demo.receipt");
    std::fs::remove_file(&receipt).unwrap();
    let public = key.pk.to_base64();
    let mut client = Client::new(&p, release(&key, &["demo"]));
    let mut stderr = Vec::new();
    for proof in [
        Ownership::Managed,
        Ownership::Conflict,
        Ownership::Unknown,
        Ownership::Unmanaged,
    ] {
        assert!(
            client
                .legacy_update(&install, &public, || proof, &mut stderr)
                .is_err()
        );
    }
    assert_eq!(
        client
            .legacy_update(
                &install,
                &public,
                || Ownership::LegacyStandalone,
                &mut stderr
            )
            .unwrap(),
        Update::Updated
    );
    assert!(String::from_utf8(stderr).unwrap().contains("reinstall"));
    assert!(!receipt.exists());
    assert_eq!(std::fs::read(dir.path().join("demo")).unwrap(), b"new");
}

#[cfg(windows)]
#[test]
fn unsupported_replacement_does_not_touch_the_installation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("demo.exe");
    std::fs::write(&path, b"old").unwrap();
    let p = Product::new("kirchDev/demo", "demo", "x86_64-pc-windows-msvc", "v").unwrap();
    let install = Installation::new(
        dir.path(),
        BuildIdentity::release("1.0.0", Some("1.0.0")).unwrap(),
        b"old",
    )
    .unwrap();
    let mut client = Client::new(&p, Server(HashMap::new()));
    assert!(matches!(
        client.legacy_update(&install, "", || panic!("unsupported"), std::io::sink()),
        Err(Error::Unsupported)
    ));
    assert_eq!(std::fs::read(path).unwrap(), b"old");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn manager_evidence_never_creates_any_installation_files() {
    let dir = tempfile::tempdir().unwrap();
    let p = product();
    let key = keys();
    let install = installed(&p, &key, dir.path());
    let mut client = Client::new(&p, Server(HashMap::new()));
    assert!(matches!(
        client.self_update(&install, "", || Ownership::Managed),
        Err(Error::Ownership)
    ));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[cfg(unix)]
#[test]
fn the_legacy_directory_exception_requires_fresh_tool_proof() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let key = keys();
    let p = product();
    let install = installed(&p, &key, dir.path());
    let public = key.pk.to_base64();
    let mut client = Client::new(&p, release(&key, &["demo"]));
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o775)).unwrap();
    let approved = || Ownership::LegacyStandalone;
    assert!(client.self_update(&install, &public, approved).is_err());
    fs::remove_file(dir.path().join(".demo.receipt")).unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o777)).unwrap();
    assert!(
        client
            .legacy_update(&install, &public, approved, std::io::sink())
            .is_err()
    );
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o775)).unwrap();
    for lost_at in [2, 3] {
        let mut n = 0;
        assert!(
            client
                .legacy_update(
                    &install,
                    &public,
                    || {
                        n += 1;
                        if n < lost_at {
                            approved()
                        } else {
                            Ownership::Unknown
                        }
                    },
                    std::io::sink()
                )
                .is_err()
        );
        assert_eq!(n, lost_at);
    }
    assert_eq!(fs::read(dir.path().join("demo")).unwrap(), b"old");
    assert_eq!(
        client
            .legacy_update(&install, &public, approved, std::io::sink())
            .unwrap(),
        Update::Updated
    );
}

#[cfg(unix)]
#[test]
fn every_bad_release_leaves_both_installation_profiles_untouched() {
    use std::fs;
    let key = keys();
    let p = product();
    let valid = release(&key, &["demo"]);
    let tar = &valid.0[NAME];
    let hash = hex(tar);
    let mut rejected = vec![
        release(&keys(), &["demo"]),
        release(&key, &["../demo"]),
        release(&key, &["demo", "extra"]),
        signed(&key, tar, &format!("{hash}  {NAME}"), "v2.0.1"),
    ];
    for sums in [
        format!("{hash}  other"),
        format!("{hash}  {NAME}\n{hash} *{NAME}"),
        format!("SHA256 ({NAME}) = {hash}"),
        format!("{}  {NAME}", "0".repeat(64)),
    ] {
        rejected.push(signed(&key, tar, &sums, "v2.0.0"))
    }
    for file in valid.0.keys() {
        let mut bad = valid.clone();
        bad.0.remove(file);
        rejected.push(bad);
    }
    for legacy in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let install = installed(&p, &key, dir.path());
        let receipt = dir.path().join(".demo.receipt");
        if legacy {
            fs::remove_file(&receipt).unwrap()
        }
        let before = fs::read(&receipt).ok();
        for server in &rejected {
            let mut client = Client::new(&p, server.clone());
            let public = key.pk.to_base64();
            let result = if legacy {
                client.legacy_update(
                    &install,
                    &public,
                    || Ownership::LegacyStandalone,
                    std::io::sink(),
                )
            } else {
                client.self_update(&install, &public, || Ownership::Unmanaged)
            };
            assert!(result.is_err());
            assert_eq!(fs::read(dir.path().join("demo")).unwrap(), b"old");
            assert_eq!(fs::read(&receipt).ok(), before);
        }
    }
}

#[test]
fn windows_requires_the_exe_suffix_and_the_expected_target() {
    let key = keys();
    let p = Product::new("kirchDev/demo", "demo", "x86_64-pc-windows-msvc", "v").unwrap();
    let name = "demo-x86_64-pc-windows-msvc.tar.gz";
    for path in ["demo", "demo.exe"] {
        let tar = archive(&[path], b"new");
        let sums = format!("{}  {name}", hex(&tar));
        let server = signed_asset(&key, &tar, &sums, "v2.0.0", name);
        let download =
            Client::new(&p, server).download(&"2.0.0".parse().unwrap(), &key.pk.to_base64());
        assert_eq!(download.is_ok(), path == "demo.exe");
    }
}

#[cfg(unix)]
#[test]
fn late_or_short_reads_never_reach_the_installed_pair() {
    struct Short(Server, bool);
    impl Transport for Short {
        type Body = Cursor<Vec<u8>>;
        fn get(&mut self, url: &str, deadline: Instant) -> Result<Response<Self::Body>, Error> {
            let response = self.0.get(url, deadline)?;
            if url.ends_with(NAME) {
                if self.1 {
                    return Err(Error::Timeout);
                }
                if let Response::Ok {
                    body,
                    length: Some(len),
                } = response
                {
                    return Ok(Response::Ok {
                        body,
                        length: Some(len + 1),
                    });
                }
            }
            Ok(response)
        }
    }
    let key = keys();
    let p = product();
    let dir = tempfile::tempdir().unwrap();
    let installed = installed(&p, &key, dir.path());
    let receipt = dir.path().join(".demo.receipt");
    let before = std::fs::read(&receipt).unwrap();
    for late in [true, false] {
        let mut client = Client::new(&p, Short(release(&key, &["demo"]), late));
        let result = client.self_update(&installed, &key.pk.to_base64(), || Ownership::Unmanaged);
        assert!(matches!(
            (late, result),
            (true, Err(Error::Timeout)) | (false, Err(Error::Truncated))
        ));
        assert_eq!(std::fs::read(&receipt).unwrap(), before);
        assert_eq!(std::fs::read(dir.path().join("demo")).unwrap(), b"old");
    }
}

#[cfg(any(unix, windows))]
#[test]
fn old_process_finishes_while_a_new_launch_uses_the_verified_image() {
    use std::{
        fs,
        process::{Command, Stdio},
    };
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let name = if cfg!(windows) { "demo.exe" } else { "demo" };
    let target = if cfg!(windows) {
        "x86_64-pc-windows-msvc"
    } else {
        "x86_64-unknown-linux-musl"
    };
    let asset = format!("demo-{target}.tar.gz");
    let product = Product::new("kirchDev/demo", "demo", target, "v").unwrap();
    let key = keys();
    let public = key.pk.to_base64();
    let make = |version: &str, body: &str| {
        let src = dir.join("fixture.rs");
        let out = dir.join(format!("fixture{}", std::env::consts::EXE_SUFFIX));
        fs::write(&src, body).unwrap();
        assert!(
            Command::new("rustc")
                .arg(src)
                .arg("-o")
                .arg(&out)
                .status()
                .unwrap()
                .success()
        );
        let tar = archive(&[name], &fs::read(out).unwrap());
        signed_asset(
            &key,
            &tar,
            &format!("{}  {asset}", hex(&tar)),
            version,
            &asset,
        )
    };
    let prior = make(
        "v1.0.0",
        r#"fn main() {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        println!("old");
    }"#,
    );
    let release = make("v2.0.0", r#"fn main() { println!("new"); }"#);
    let old = Client::new(&product, prior)
        .download(&"1.0.0".parse().unwrap(), &public)
        .unwrap();
    let bin = dir.join(name);
    fs::write(&bin, old.executable()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(
        dir.join(format!(".{name}.receipt")),
        old.receipt(dir).unwrap(),
    )
    .unwrap();
    let install = Installation::new(
        dir,
        BuildIdentity::release("1.0.0", Some("1.0.0")).unwrap(),
        old.executable(),
    )
    .unwrap();
    let mut child = Command::new(&bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut client = Client::new(&product, release);
    let result = client.self_update(&install, &public, || Ownership::Unmanaged);
    let fresh = Command::new(&bin).stdin(Stdio::null()).output().unwrap();
    drop(child.stdin.take());
    let first = child.wait_with_output().unwrap();
    assert_eq!(result.unwrap(), Update::Updated);
    assert!(first.status.success() && fresh.status.success());
    assert_eq!(first.stdout, b"old\n");
    assert_eq!(fresh.stdout, b"new\n");
    #[cfg(windows)]
    if dir.join(".demo.exe.committed").exists() {
        assert_eq!(
            client
                .self_update(&install, &public, || Ownership::Unmanaged)
                .unwrap(),
            Update::Completed
        );
        assert!(!dir.join(".demo.exe.committed").exists());
    }
}

#[cfg(unix)]
#[test]
fn the_update_uses_the_checked_directory_after_an_alias_is_retargeted() {
    use std::{fs, os::unix::fs::symlink};
    let temp = tempfile::tempdir().unwrap();
    let real = temp.path().join("real");
    let other = temp.path().join("other");
    let alias = temp.path().join("alias");
    fs::create_dir(&real).unwrap();
    fs::create_dir(&other).unwrap();
    symlink(&real, &alias).unwrap();
    let p = product();
    let key = keys();
    let install = installed(&p, &key, &alias);
    fs::remove_file(&alias).unwrap();
    symlink(&other, &alias).unwrap();
    let mut client = Client::new(&p, release(&key, &["demo"]));
    assert_eq!(
        client
            .self_update(&install, &key.pk.to_base64(), || Ownership::Unmanaged)
            .unwrap(),
        Update::Updated
    );
    assert_eq!(fs::read(real.join("demo")).unwrap(), b"new");
    assert_eq!(fs::read_dir(other).unwrap().count(), 0);
}

#[test]
fn signed_tar_block_padding_cannot_hide_a_second_member() {
    let signer = keys();
    let fetch = |data: &[u8]| {
        let server = signed(&signer, data, &format!("{}  {NAME}", hex(data)), "v2.0.0");
        Client::new(&product(), server).download(&"2.0.0".parse().unwrap(), &signer.pk.to_base64())
    };
    let original = archive(&["demo"], b"new");
    let mut padded = original.clone();
    padded.resize(10240, 0);
    assert_eq!(fetch(&original).unwrap().executable(), b"new");
    assert_eq!(fetch(&padded).unwrap().executable(), b"new");
    padded[10239] = 1;
    assert!(matches!(fetch(&padded), Err(Error::Archive)));
    let mut joined = original.repeat(2);
    joined.resize(10240, 0);
    assert!(matches!(fetch(&joined), Err(Error::Archive)));
}

#[test]
fn mirror_assets_require_both_signatures_for_the_selected_release() {
    let signer = keys();
    let p = product();
    let files = release(&signer, &["demo"]).0;
    let key = minisign_verify::PublicKey::from_base64(&signer.pk.to_base64()).unwrap();
    let verify = |tag: &str, archive_sig: &[u8], sums_sig: &[u8]| {
        p.verify_release(
            &tag.parse().unwrap(),
            &key,
            SignedRelease {
                manifest: &files["SHA256SUMS"],
                manifest_signature: sums_sig,
                archive: &files[NAME],
                archive_signature: archive_sig,
            },
        )
    };
    let sig = &files[&format!("{NAME}.sig")];
    let sums = &files["SHA256SUMS.sig"];
    assert_eq!(verify("2.0.0", sig, sums).unwrap().executable(), b"new");
    assert!(matches!(
        verify("1.0.0", sig, sums),
        Err(ReleaseError::Signature(AssetError::OtherRelease(_)))
    ));
    assert!(matches!(
        verify("2.0.0", b"", sums),
        Err(ReleaseError::Signature(AssetError::Signature))
    ));
    assert!(matches!(
        verify("2.0.0", sig, b""),
        Err(ReleaseError::Signature(AssetError::Signature))
    ));
}

#[cfg(unix)]
#[test]
fn an_explicit_selection_still_requires_the_installed_pair_and_product() {
    let dir = tempfile::tempdir().unwrap();
    let p = product();
    let key = keys();
    let install = installed(&p, &key, dir.path());
    let public = key.pk.to_base64();
    let fetch = || {
        Client::new(&p, release(&key, &["demo"]))
            .download(&"2.0.0".parse().unwrap(), &public)
            .unwrap()
    };
    let other = Product::new("other/demo", "demo", "x86_64-unknown-linux-musl", "v").unwrap();
    assert!(matches!(
        other.apply_verified(&install, fetch(), false, || Ownership::Unmanaged),
        Err(Error::InvalidIdentity)
    ));
    assert!(matches!(
        p.apply_verified(&install, fetch(), false, || Ownership::Managed),
        Err(Error::Ownership)
    ));
    assert_eq!(
        p.recover(&install, || Ownership::Unmanaged).unwrap(),
        Update::Current
    );
    assert_eq!(
        p.apply_verified(&install, fetch(), false, || Ownership::Unmanaged)
            .unwrap(),
        Update::Updated
    );
    let next = Installation::new(
        dir.path(),
        BuildIdentity::release("2.0.0", Some("2.0.0")).unwrap(),
        b"new",
    )
    .unwrap();
    assert_eq!(
        p.detect(&next, Ownership::Unmanaged).unwrap(),
        Kind::Standalone
    );
    let downgrade = || {
        let tar = archive(&["demo"], b"old");
        let files = signed(&key, &tar, &format!("{}  {NAME}", hex(&tar)), "v1.0.0");
        Client::new(&p, files)
            .download(&"1.0.0".parse().unwrap(), &public)
            .unwrap()
    };
    assert!(matches!(
        p.apply_verified(&next, downgrade(), false, || Ownership::Unmanaged),
        Err(Error::InvalidIdentity)
    ));
    assert_eq!(
        p.apply_verified(&next, downgrade(), true, || Ownership::Unmanaged)
            .unwrap(),
        Update::Updated
    );
    assert_eq!(
        p.detect(&install, Ownership::Unmanaged).unwrap(),
        Kind::Standalone
    );
}
