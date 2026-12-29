#![cfg(unix)]
use std::io::Read;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};
use tempfile::tempdir;
use zunder_update::{Response, Transport};

const HOST: &str = "x86_64-unknown-linux-musl";
const CLI: &str = env!("CARGO_BIN_EXE_zunder");

fn pack(root: &Path) -> Command {
    let mut cmd = Command::new(CLI);
    cmd.current_dir(root).args([
        "pack",
        "demo",
        "out",
        "--version",
        "0.1.0",
        "--tag",
        "v0.1.0",
        "--assets",
        "assets",
        "--target",
        HOST,
    ]);
    cmd
}

fn fixture(root: &Path, bytes: &[u8]) {
    let mut release =
        zunder_testing::Release::serve("kirchDev/demo", "demo", HOST, "v", "0.1.0", bytes).unwrap();
    assert!(
        Command::new(CLI)
            .current_dir(root)
            .args(["new", "demo", "--public-key", release.public_key()])
            .status()
            .unwrap()
            .success()
    );
    fs::create_dir(root.join("assets")).unwrap();
    for file in ["SHA256SUMS".to_string(), format!("demo-{HOST}.tar.gz")] {
        for name in [file.clone(), format!("{file}.sig")] {
            let url = format!("https://github.com/kirchDev/demo/releases/download/v0.1.0/{name}");
            let Response::Ok { mut body, .. } = (&mut release)
                .get(
                    &url,
                    std::time::Instant::now() + std::time::Duration::from_secs(3),
                )
                .unwrap()
            else {
                panic!()
            };
            let mut data = vec![];
            body.read_to_end(&mut data).unwrap();
            fs::write(root.join("assets").join(name), data).unwrap();
        }
    }
}

#[test]
fn signed_native_package() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fixture(root, b"verified bytes");
    let result = pack(root).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    let file = root.join("out/npm/linux-x64/bin/demo");
    assert_eq!(fs::read(&file).unwrap(), b"verified bytes");
    assert_eq!(
        fs::metadata(file).unwrap().permissions().mode() & 0o777,
        0o755
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("out/npm/linux-x64/package.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["name"], "@kirchdev/demo-linux-x64");
    assert_eq!(manifest["version"], "0.1.0");
    assert_eq!(manifest["os"][0], "linux");
    assert_eq!(manifest["cpu"][0], "x64");
    assert!(root.join("out/inventory.json").exists());
    assert!(!pack(root).status().unwrap().success());
}

fn run(cmd: &mut Command) -> String {
    let result = cmd.output().unwrap();
    assert!(result.status.success(), "{cmd:?} {result:?}");
    String::from_utf8(result.stdout).unwrap()
}

#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn offline_launcher() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fixture(root,b"#!/bin/sh\nprintf '%s|%s|%s\\n' \"$1\" \"$2\" \"$DEMO_NPM_BIN\"; cat; echo message >&2; exit 7\n");
    run(&mut pack(root));
    run(Command::new("bash")
        .current_dir(root)
        .args(["-ec", include_str!("npm.sh")]));
}

use flate2::{Compression, write::GzEncoder};
use minisign::{KeyAlgorithm, KeyPair};
use sha2::{Digest, Sha256};

fn hash(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn signed(root: &Path, keys: &KeyPair, bin: &str, tag: &str, file: &str, data: &[u8]) {
    fs::write(root.join(file), data).unwrap();
    let comment = format!("{bin} tag={tag} file={file} sha256={}", hash(data));
    let sig = minisign::sign(Some(&keys.pk), &keys.sk, data, Some(&comment), None).unwrap();
    fs::write(root.join(format!("{file}.sig")), sig.to_string()).unwrap();
}

const TARGETS: [&str; 5] = [
    HOST,
    "aarch64-unknown-linux-musl",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-pc-windows-msvc",
];
fn release(
    root: &Path,
    keys: &KeyPair,
    bin: &str,
    tag: &str,
    targets: &[&str],
    data: &[u8],
    extra: bool,
) {
    let mut sums = String::new();
    for target in targets {
        let file = format!("{bin}-{target}.tar.gz");
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o755);
        header.set_size(data.len() as u64);
        let name = if target.contains("windows") {
            format!("{bin}.exe")
        } else {
            bin.into()
        };
        tar.append_data(&mut header, name, data).unwrap();
        if extra {
            tar.append_data(&mut header, "helper", data).unwrap()
        }
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        sums.push_str(&format!("{}  {file}\n", hash(&bytes)));
        signed(root, keys, bin, tag, &file, &bytes);
    }
    signed(root, keys, bin, tag, "SHA256SUMS", sums.as_bytes());
}

fn project(root: &Path, bin: &str) -> KeyPair {
    let keys = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
    run(Command::new(CLI).current_dir(root).args([
        "new",
        bin,
        "--public-key",
        &keys.pk.to_base64(),
    ]));
    fs::create_dir(root.join("assets")).unwrap();
    keys
}
#[test]
fn formula_preserves_custom_ruby() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let keys = project(root, "demo");
    release(
        &root.join("assets"),
        &keys,
        "demo",
        "v0.1.0",
        &[HOST],
        b"demo",
        false,
    );
    run(&mut pack(root));
    let original = fs::read_to_string(root.join("out/Formula/demo.rb")).unwrap();
    assert!(original.contains("v0.1.0/demo-x86_64-unknown-linux-musl.tar.gz"));
    let custom = original.replace(
        "  def install",
        "  # comment 0.0.1\n  def custom; :mine; end\n  def install",
    );
    let prior = custom
        .replace("v0.1.0/", "v0.0.1/")
        .replace("version \"0.1.0\"", "version \"0.0.1\"");
    let old = root.join("old.rb");
    for bad in [
        String::from("unknown"),
        prior.replace("sha256", "missing"),
        prior.repeat(2),
    ] {
        fs::remove_dir_all(root.join("out")).ok();
        fs::write(&old, bad).unwrap();
        assert!(
            !pack(root)
                .arg("--formula")
                .arg(&old)
                .status()
                .unwrap()
                .success()
        );
        assert!(!root.join("out").exists());
    }
    for text in [&prior, &custom] {
        fs::write(&old, text).unwrap();
        run(pack(root).arg("--formula").arg(&old));
        assert_eq!(
            fs::read_to_string(root.join("out/Formula/demo.rb")).unwrap(),
            custom
        );
        assert_eq!(fs::read_to_string(&old).unwrap(), *text);
        fs::remove_dir_all(root.join("out")).unwrap();
    }
    fs::write(&old, custom.replace("0.1.0", "1.0.0")).unwrap();
    run(pack(root).arg("--formula").arg(&old));
    assert!(!root.join("out/Formula/demo.rb").exists());
}

#[test]
fn formula_preserves_release_lookalikes_in_caveats() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fixture(root, b"demo");
    run(&mut pack(root));
    let path = root.join("out/Formula/demo.rb");
    let generated = fs::read_to_string(&path).unwrap();
    fs::remove_dir_all(root.join("out")).unwrap();
    let tap = generated.replace("  version \"0.1.0\"\n", "");
    let caveats = r#"  def caveats
    <<~EOS
      version "0.0.1"
  end
      url "handwritten"
      sha256 "example"
    EOS
  end
  def install"#;
    let old = root.join("old.rb");
    let tap = tap.replace("  def install", caveats).replace('\n', "\r\n");
    let prior = tap.replace("v0.1.0/", "v0.0.1/");
    fs::write(&old, &prior).unwrap();
    run(pack(root).arg("--formula").arg(&old));
    assert_eq!(fs::read_to_string(path).unwrap(), tap);
    assert_eq!(fs::read_to_string(old).unwrap(), prior);
}

#[test]
fn formula_rejects_unsupported_version_declarations() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fixture(root, b"demo");
    run(&mut pack(root));
    let generated = fs::read_to_string(root.join("out/Formula/demo.rb")).unwrap();
    fs::remove_dir_all(root.join("out")).unwrap();
    let old = root.join("old.rb");
    for declaration in [
        r#"version("0.0.1")"#,
        r#"version '0.0.1'"#,
        r#"self.version "0.0.1""#,
        r#"version "0.0.1"; version "0.0.1""#,
    ] {
        let prior = generated
            .replace("v0.1.0/", "v0.0.1/")
            .replace("version \"0.1.0\"", declaration);
        fs::write(&old, &prior).unwrap();
        let result = pack(root).arg("--formula").arg(&old).output().unwrap();
        assert!(!result.status.success(), "{declaration}");
        assert!(!root.join("out").exists());
        assert_eq!(fs::read_to_string(&old).unwrap(), prior);
    }
}

#[test]
fn formula_matches_each_archive_and_digest_to_one_selector() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let bin = "forgemap";
    let (keys, tag, targets) = prepare_product(root, bin, "1.2.3");
    release(
        &root.join("assets"),
        &keys,
        bin,
        &tag,
        targets,
        b"demo",
        false,
    );
    let command = || product_pack(root, bin, "1.2.3", &tag, targets);
    run(&mut command());
    let path = root.join("out/Formula/forgemap.rb");
    let generated = fs::read_to_string(&path).unwrap();
    fs::remove_dir_all(root.join("out")).unwrap();
    let old = root.join("old.rb");
    // The tap groups two architectures under each system and infers the version.
    let grouped = generated
        .replace("  version \"1.2.3\"\n", "")
        .replace("  end\n  on_macos do\n    on_arm", "    on_arm")
        .replace("  end\n  on_linux do\n    on_arm", "    on_arm");
    let prior = grouped.replace("v1.2.3/", "v0.27.0/");
    for bad in [
        prior.replace("on_macos do\n    on_intel do", "on_macos do\n    on_arm do"),
        prior.replace("on_arm do", "on_intel do"),
        prior.replace("on_macos do", "on_linux do"),
        prior.replace("on_linux do", "on_windows do"),
        prior.replace("on_intel do", ""),
        prior.replace("on_macos do", ""),
        prior.replace("on_arm do", "on_intel do\n    end\n    on_arm do"),
        prior.replace("      sha256", "    end\n      sha256"),
        prior
            .replace("on_intel do", "on_temp do")
            .replace("on_arm do", "on_intel do")
            .replace("on_temp do", "on_arm do"),
    ] {
        fs::write(&old, &bad).unwrap();
        let result = command().arg("--formula").arg(&old).output().unwrap();
        assert!(!result.status.success(), "{bad}");
        assert!(!root.join("out").exists());
        assert_eq!(fs::read_to_string(&old).unwrap(), bad);
    }
    for text in [grouped, generated] {
        let prior = text.replace("1.2.3", "0.27.0");
        let digest = text
            .split("sha256 \"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        fs::write(&old, prior.replace(digest, &"0".repeat(64))).unwrap();
        run(command().arg("--formula").arg(&old));
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        fs::remove_dir_all(root.join("out")).unwrap();
    }
}

fn tool(path: &Path, script: &str) {
    fs::write(path, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn offline(root: &Path) -> Command {
    let mut cmd = Command::new("sh");
    cmd.current_dir(root)
        .env("HOME", root)
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
        .env("FIXTURES", root.join("assets"))
        .arg("out/install.sh");
    cmd
}

fn fake_curl(root: &Path) {
    tool(
        &root.join("curl"),
        r#"
while [ $# -gt 0 ]; do
 case "$1" in
  *fixture-only*) exit 1;;
  https://*) url=$1;;
  -o) shift; output=$1;;
 esac
 shift
done
test -z "${GH_TOKEN:-}"
echo "$url" >> "$HOME/requests"
if [ "${url##*/}" = latest ]; then
 printf '{"tag_name":"%s"}\n' "${LATEST_TAG-v1.2.3}"
 exit
fi
cp "$FIXTURES/${url##*/}" "$output""#,
    );
}

#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn installer_creates_only_verified_pairs() {
    use zunder_update::{BuildIdentity, Installation, Kind, Ownership, Product};
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let bytes = b"#!/bin/sh\necho 'demo 0.1.0'\n";
    fixture(root, bytes);
    run(&mut pack(root));
    assert_eq!(
        fs::read(root.join("out/install.sh")).unwrap(),
        fs::read(root.join("demo/install.sh")).unwrap()
    );
    assert!(
        fs::read_to_string(root.join("out/binstall.toml"))
            .unwrap()
            .contains("/v{ version }/demo-{ target }.tar.gz")
    );
    fake_curl(root);
    let dir = root.join(".local/bin");
    tool(&root.join("minisign"), "exit 1");
    assert!(!offline(root).arg("0.1.0").status().unwrap().success());
    assert!(!dir.join("demo").exists());
    verifier(root);
    fs::create_dir_all(&dir).unwrap();
    let lock = fs::File::create(dir.join(".demo.lock")).unwrap();
    lock.try_lock().unwrap();
    let busy = offline(root).arg("0.1.0").output().unwrap();
    assert!(
        !busy.status.success() && String::from_utf8_lossy(&busy.stderr).contains("busy"),
        "{busy:?}"
    );
    // A concurrent fork can retain this file description until exec.
    let _inherited = lock.try_clone().unwrap();
    lock.unlock().unwrap();
    run(offline(root).arg("0.1.0"));
    assert_eq!(fs::read(dir.join("demo")).unwrap(), bytes);
    let install = Installation::new(
        &dir,
        BuildIdentity::release("0.1.0", Some("0.1.0")).unwrap(),
        bytes,
    )
    .unwrap();
    let product = Product::new("kirchDev/demo", "demo", HOST, "v").unwrap();
    assert_eq!(
        product.detect(&install, Ownership::Unmanaged).unwrap(),
        Kind::Standalone
    );
    tool(&root.join("minisign"), "exit 1");
    assert!(!offline(root).arg("0.1.0").status().unwrap().success());
    assert_eq!(
        product.detect(&install, Ownership::Unmanaged).unwrap(),
        Kind::Standalone
    );
}

fn product_release(root: &Path, bin: &str, version: &str, script: &str) {
    let (keys, tag, targets) = prepare_product(root, bin, version);
    release(
        &root.join("assets"),
        &keys,
        bin,
        &tag,
        targets,
        script.as_bytes(),
        false,
    );
    run(&mut product_pack(root, bin, version, &tag, targets));
    fake_curl(root);
}

fn prepare_product(
    root: &Path,
    bin: &str,
    version: &str,
) -> (KeyPair, String, &'static [&'static str]) {
    let keys = project(root, bin);
    let bump = bin == "bumpthis";
    let gis = bin == "gitignore-sync";
    let prefix = if bump { "bumpthis-v" } else { "v" };
    let tag = format!("{prefix}{version}");
    let file = root.join(bin).join("Cargo.toml");
    let mut cargo = fs::read_to_string(&file)
        .unwrap()
        .replace("0.1.0", version)
        .replace("tag-prefix = \"v\"", &format!("tag-prefix = \"{prefix}\""));
    if gis {
        cargo = cargo.replace(
            "npm = \"gitignore-sync\"",
            "npm = \"@kirchdev/gitignore-sync\"",
        )
    }
    fs::write(file, cargo).unwrap();
    run(Command::new(CLI).current_dir(root).args(["sync", bin]));
    let targets = &TARGETS[..if gis { 4 } else { 5 }];
    (keys, tag, targets)
}
fn product_pack(root: &Path, bin: &str, version: &str, tag: &str, targets: &[&str]) -> Command {
    let mut cmd = Command::new(CLI);
    cmd.current_dir(root).args([
        "pack",
        bin,
        "out",
        "--version",
        version,
        "--tag",
        tag,
        "--assets",
        "assets",
    ]);
    for target in targets {
        cmd.args(["--target", target]);
    }
    cmd
}

#[test]
#[cfg(target_os = "linux")]
fn profiles_are_bounded_and_do_not_retry_another_verifier() {
    for bin in ["gitignore-sync", "bumpthis", "forgemap"] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let (old, reported) = match bin {
            "bumpthis" => ("0.12.0", "bumpthis 0.12.0"),
            "gitignore-sync" => ("0.13.0", "0.13.0"),
            _ => ("0.27.0", "forgemap 0.27.0"),
        };
        product_release(
            root,
            bin,
            "1.2.3",
            &format!("#!/bin/sh\necho '{reported}'\n"),
        );
        let file = |s: &str| fs::read_to_string(root.join(s)).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_str(&file("out/npm/launcher/package.json")).unwrap();
        let gis = bin == "gitignore-sync";
        assert_eq!(
            manifest["name"],
            if gis { "@kirchdev/gitignore-sync" } else { bin }
        );
        if gis {
            assert_eq!(manifest["bin"]["gis"], manifest["bin"][bin]);
        }
        let platforms = [
            "linux-x64",
            "linux-arm64",
            "darwin-arm64",
            "darwin-x64",
            "win32-x64",
        ];
        for platform in &platforms[..if gis { 4 } else { 5 }] {
            assert_eq!(
                manifest["optionalDependencies"][format!("@kirchdev/{bin}-{platform}")],
                "1.2.3"
            );
            let suffix = if platform.starts_with("win") {
                ".exe"
            } else {
                ""
            };
            assert!(
                root.join(format!("out/npm/{platform}/bin/{bin}{suffix}"))
                    .is_file()
            );
        }
        let history = || {
            let mut cmd = offline(root);
            cmd.env("GITIGNORE_SYNC_RELEASE_URL", "https://mirror.invalid")
                .env("GITIGNORE_SYNC_DOWNLOAD_URL", "https://wrong.invalid")
                .args(["--version", old]);
            cmd
        };
        assert!(
            !offline(root)
                .args(["--version", "99.0.0"])
                .status()
                .unwrap()
                .success()
        );
        assert!(!root.join("requests").exists());
        let isolated = root.join("tools");
        fs::create_dir(&isolated).unwrap();
        for name in [
            "uname",
            "gzip",
            "mkdir",
            "perl",
            "mktemp",
            "rm",
            "sha256sum",
            "awk",
            "tar",
            "chmod",
            "cp",
            "sh",
        ] {
            std::os::unix::fs::symlink(format!("/usr/bin/{name}"), isolated.join(name)).unwrap();
        }
        let path = format!("{}:{}", root.display(), isolated.display());
        let missing = history().env("PATH", &path).output().unwrap();
        assert!(
            !missing.status.success()
                && String::from_utf8_lossy(&missing.stderr).contains("required"),
            "{missing:?}"
        );
        assert!(!root.join("requests").exists());
        tool(
            &root.join("gh"),
            r#"echo gh >> "$HOME/calls"
case "$1" in api) printf '%040d\n' 0;; *) echo 1;; esac"#,
        );
        tool(
            &root.join("minisign"),
            r#"echo minisign >> "$HOME/calls"; exit 1"#,
        );
        if bin == "bumpthis" {
            let asset = format!("bumpthis-{HOST}.tar.gz");
            let digest = hash(&fs::read(root.join("assets").join(&asset)).unwrap());
            let statement = serde_json::json!({"subject":[{"name":asset,"digest":{"sha256":digest}}],"predicateType":"https://slsa.dev/provenance/v1","predicate":{"buildDefinition":{"externalParameters":{"tag":"bumpthis-v0.12.0"}}}});
            fs::write(
                root.join(format!("assets/{asset}.intoto.json")),
                statement.to_string(),
            )
            .unwrap();
            fs::write(root.join(format!("assets/{asset}.sigstore.json")), "stub").unwrap();
            tool(
                &root.join("cosign"),
                r#"echo cosign >> "$HOME/calls"; exit 1"#,
            );
            assert!(!history().status().unwrap().success());
            assert_eq!(file("calls"), "cosign\n");
            tool(&root.join("cosign"), r#"echo cosign >> "$HOME/calls""#);
            run(&mut history());
            assert_eq!(file("calls"), "cosign\ncosign\n");
            assert!(!offline(root).arg("1.2.3").status().unwrap().success());
            assert_eq!(file("calls"), "cosign\ncosign\nminisign\n");
            for tag in ["v0.12.0", "bumpthis-v0.12.0"] {
                fs::remove_file(root.join("requests")).unwrap();
                run(bumpthis_action(root, tag)
                    .env("BUMPTHIS_ASSET_BASE_URL", "https://[fd00::1]/assets/"));
                let urls = file("requests");
                let prefix = format!("https://[fd00::1]/assets/{tag}/");
                assert_eq!(urls.lines().count(), 4);
                assert!(urls.lines().all(|url| url.starts_with(&prefix)), "{urls}");
                assert!(urls.contains(".intoto.json") && urls.contains(".sigstore.json"));
            }
            assert_eq!(file("calls"), "cosign\ncosign\nminisign\ncosign\ncosign\n");
        } else {
            assert!(!history().status().unwrap().success());
            assert_eq!(file("calls"), "minisign\n");
            if gis {
                fs::remove_file(root.join("minisign")).unwrap();
                run(history().env("PATH", &path));
                assert_eq!(file("calls"), "minisign\ngh\ngh\n");
                assert!(
                    file("requests")
                        .lines()
                        .all(|l| l.starts_with("https://mirror.invalid/v0.13.0/"))
                );
                assert!(root.join(".local/bin/gis").is_symlink());
            }
        }
        assert!(!root.join(format!(".local/bin/.{bin}.receipt")).exists());
    }
}

#[test]
fn action_install_preserves_product_logic() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fixture(root, b"#!/bin/sh\necho 'demo 0.1.0'\n");
    let source = "name: custom\n# zunder:begin install\nold\n# zunder:end install\n    - run: echo custom-output\n";
    fs::write(root.join("demo/action.yml"), source).unwrap();
    run(&mut pack(root));
    let action = fs::read_to_string(root.join("out/action.yml")).unwrap();
    assert!(action.starts_with("name: custom\n# zunder:begin install\n"));
    assert!(action.ends_with("# zunder:end install\n    - run: echo custom-output\n"));
    assert!(action.contains("install.sh"));
    assert!(!action.contains("\nold\n"));
}

#[test]
fn signing_drift_stops_pack() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fixture(root, b"executable");
    fs::write(root.join("demo/release.pub"), "other").unwrap();
    assert!(!pack(root).status().unwrap().success());
    assert!(!root.join("out").exists());
}

#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn generated_product_to_offline_npm() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let keys = project(root, "demo");
    run(Command::new(env!("CARGO"))
        .current_dir(root.join("demo"))
        .env("CARGO_TARGET_DIR", root.join("target"))
        .env("CARGO_PROFILE_DEV_DEBUG", "0")
        .args(["build", "--offline"]));
    let binary = fs::read(root.join("target/debug/demo")).unwrap();
    release(
        &root.join("assets"),
        &keys,
        "demo",
        "v0.1.0",
        &[HOST],
        &binary,
        false,
    );
    run(&mut pack(root));
    let stage = root.join("out");
    let inventory: serde_json::Value =
        serde_json::from_slice(&fs::read(stage.join("inventory.json")).unwrap()).unwrap();
    assert_eq!(inventory["tag"], "v0.1.0");
    let mut files = inventory["files"].as_object().unwrap().clone();
    for (name, meta) in &files {
        let file = stage.join(name);
        assert_eq!(meta["sha256"], hash(&fs::read(&file).unwrap()));
        assert_eq!(
            meta["mode"],
            fs::metadata(file).unwrap().permissions().mode() & 0o777
        );
    }
    let mut archives = vec![];
    for dir in ["launcher", "linux-x64"] {
        let mut npm = Command::new("npm");
        npm.current_dir(root)
            .env("npm_config_cache", root.join("cache"))
            .args(["pack", "--offline", "--ignore-scripts", "--json"])
            .arg(stage.join("npm").join(dir));
        let result: serde_json::Value = serde_json::from_str(&run(&mut npm)).unwrap();
        let path = root.join(result[0]["filename"].as_str().unwrap());
        let mut archive =
            tar::Archive::new(flate2::read::GzDecoder::new(fs::File::open(&path).unwrap()));
        for item in archive.entries().unwrap() {
            let mut item = item.unwrap();
            let name = format!(
                "npm/{dir}/{}",
                item.path()
                    .unwrap()
                    .strip_prefix("package")
                    .unwrap()
                    .display()
            );
            let mut bytes = vec![];
            item.read_to_end(&mut bytes).unwrap();
            let expected = files.remove(&name).unwrap();
            assert_eq!(expected["sha256"], hash(&bytes), "{name}");
            assert_eq!(
                expected["mode"],
                item.header().mode().unwrap() & 0o777,
                "{name}"
            );
        }
        archives.push(path);
    }
    assert!(files.keys().all(|key| !key.starts_with("npm/")));
    run(Command::new("npm")
        .current_dir(root)
        .env("npm_config_cache", root.join("cache"))
        .args([
            "install",
            "--offline",
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
        ])
        .args(archives));
    assert_eq!(
        run(Command::new(root.join("node_modules/.bin/demo")).arg("--version")),
        "demo 0.1.0\n"
    );
    assert_eq!(
        fs::read(root.join("node_modules/@kirchdev/demo-linux-x64/bin/demo")).unwrap(),
        binary
    );
}

#[test]
fn rejects_bad_inputs_and_recovers_after_interruption() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let keys = project(root, "demo");
    let assets = root.join("assets");
    let name = format!("demo-{HOST}.tar.gz");
    let fail = |cmd: &mut Command, expected: &str| {
        let result = cmd.output().unwrap();
        assert!(
            !result.status.success() && String::from_utf8_lossy(&result.stderr).contains(expected),
            "{result:?}"
        );
        assert!(!root.join("out").exists());
        assert!(
            !fs::read_dir(root)
                .unwrap()
                .flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with(".zunder-"))
        );
    };
    release(&assets, &keys, "demo", "v0.1.1", &[HOST], b"sample", false);
    fail(&mut pack(root), "SHA256SUMS");
    release(&assets, &keys, "demo", "v0.1.0", &[HOST], b"sample", true);
    fail(&mut pack(root), "archive");
    release(&assets, &keys, "demo", "v0.1.0", &[HOST], b"sample", false);
    fail(pack(root).args(["--target", TARGETS[1]]), TARGETS[1]);
    let sums = fs::read(assets.join("SHA256SUMS")).unwrap();
    signed(
        &assets,
        &keys,
        "demo",
        "v0.1.0",
        "SHA256SUMS",
        &sums.repeat(2),
    );
    fail(&mut pack(root), "ambiguous");
    signed(&assets, &keys, "demo", "v0.1.0", "SHA256SUMS", &sums);
    fs::write(assets.join(&name), b"broken").unwrap();
    fail(&mut pack(root), &name);
    fs::write(assets.join("SHA256SUMS.sig"), b"invalid").unwrap();
    fail(&mut pack(root), "signature");
    release(
        &assets,
        &keys,
        "demo",
        "v0.1.0",
        &[HOST],
        &vec![42; 8 << 20],
        false,
    );
    let mut child = pack(root).spawn().unwrap();
    let started = std::time::Instant::now();
    loop {
        if fs::read_dir(root)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with(".zunder-"))
        {
            break;
        }
        assert!(started.elapsed().as_secs() < 10 && child.try_wait().unwrap().is_none());
        std::thread::yield_now();
    }
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(!root.join("out").exists());
    let mut first = pack(root).spawn().unwrap();
    let mut second = pack(root).spawn().unwrap();
    assert_ne!(
        first.wait().unwrap().success(),
        second.wait().unwrap().success()
    );
    assert!(root.join("out/inventory.json").exists());
}

fn verifier(root: &Path) {
    // Use the same verifier crate as standalone updates, behind the external
    // minisign CLI boundary. No installed keyring or network is consulted.
    let project = root.join("verifier");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(
        project.join("Cargo.toml"),
        r#"[package]
name="minisign"
version="0.0.0"
edition="2024"
[dependencies]
minisign-verify="0.3.2"
"#,
    )
    .unwrap();
    fs::write(project.join("src/main.rs"),r#"
fn main(){
    let args:Vec<_>=std::env::args().collect();
    let value=|flag:&str| &args[args.iter().position(|a|a==flag).unwrap()+1];
    let key=minisign_verify::PublicKey::from_base64(value("-P")).unwrap();
    let bytes=std::fs::read(value("-m")).unwrap();
    let sig=minisign_verify::Signature::decode(&std::fs::read_to_string(value("-x")).unwrap()).unwrap();
    key.verify(&bytes,&sig,false).unwrap();
    println!("{}",sig.trusted_comment());
}
"#).unwrap();
    run(Command::new(env!("CARGO"))
        .current_dir(&project)
        .env("CARGO_TARGET_DIR", project.join("target"))
        .args(["build", "--offline"]));
    fs::copy(project.join("target/debug/minisign"), root.join("minisign")).unwrap();
}

fn action_step(root: &Path) -> Command {
    let mut cmd = Command::new("bash");
    cmd.current_dir(root)
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
        .env("HOME", root)
        .env("FIXTURES", root.join("assets"))
        .env("RUNNER_TEMP", root)
        .env("GITHUB_ACTION_PATH", root.join("out"))
        .env("GITHUB_PATH", root.join("path"))
        .env("GITHUB_OUTPUT", root.join("output"));
    cmd
}

fn action_steps(text: &str) -> Vec<String> {
    text.split("      run: |\n")
        .skip(1)
        .map(|part| {
            part.lines()
                .take_while(|line| line.starts_with("        "))
                .map(|l| &l[8..])
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect()
}

fn gis_action(root: &Path, version: &str, os: &str, arch: &str) -> Command {
    let text = fs::read_to_string(root.join("out/action.yml")).unwrap();
    let mut cmd = action_step(root);
    cmd.env("VERSION", version)
        .env("RUNNER_OS", os)
        .env("RUNNER_ARCH", arch)
        .args(["-ec", &action_steps(&text)[0]]);
    cmd
}

#[test]
fn gitignore_sync_action_uses_the_runner_target() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    product_release(root, "gitignore-sync", "1.2.3", "#!/bin/sh\necho 1.2.3\n");
    verifier(root);
    let requests = root.join("requests");
    tool(&root.join("sysctl"), "echo 1");
    for (os, arch, target) in [
        ("Linux", "ARM64", "aarch64-unknown-linux-musl"),
        ("Linux", "X64", "x86_64-unknown-linux-musl"),
        ("macOS", "X64", "x86_64-apple-darwin"),
        ("macOS", "ARM64", "aarch64-apple-darwin"),
    ] {
        let host = if os == "Linux" { "Darwin" } else { "Linux" };
        tool(
            &root.join("uname"),
            &format!("case $1 in -s) echo {host} ;; -m) echo x86_64 ;; esac"),
        );
        run(&mut gis_action(root, "1.2.3", os, arch));
        let urls = fs::read_to_string(&requests).unwrap();
        let asset = format!("/gitignore-sync-{target}.tar.gz");
        assert!(urls.lines().any(|url| url.ends_with(&asset)), "{urls}");
        fs::remove_file(&requests).unwrap();
    }
    for (os, arch) in [("Windows", "X64"), ("Linux", "X86")] {
        let out = gis_action(root, "latest", os, arch).output().unwrap();
        assert!(!out.status.success() && !requests.exists(), "{out:?}");
    }
}

#[test]
fn standalone_installers_detect_translated_apple_silicon() {
    for bin in ["gitignore-sync", "bumpthis", "forgemap"] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let script = match bin {
            "gitignore-sync" => "#!/bin/sh\necho 1.2.3\n".to_string(),
            _ => format!("#!/bin/sh\necho '{bin} 1.2.3'\n"),
        };
        product_release(root, bin, "1.2.3", &script);
        verifier(root);
        tool(
            &root.join("uname"),
            "case $1 in -s) echo Darwin ;; -m) echo x86_64 ;; esac",
        );
        let requests = root.join("requests");
        for (case, probe) in [
            ("translated", "echo 1"),
            ("intel", "echo 0"),
            ("absent", "exit 1"),
        ] {
            tool(
                &root.join("sysctl"),
                &format!(r#"test "$*" = "-n sysctl.proc_translated"; {probe}"#),
            );
            run(offline(root).args(["--version", "1.2.3", "--dir", case]));
            let urls = fs::read_to_string(&requests).unwrap();
            let arch = if case == "translated" && bin != "forgemap" {
                "aarch64"
            } else {
                "x86_64"
            };
            let asset = format!("/{bin}-{arch}-apple-darwin.tar.gz");
            assert!(
                urls.lines().any(|url| url.ends_with(&asset)),
                "{case}: {urls}"
            );
            fs::remove_file(&requests).unwrap();
        }
    }
}

#[test]
fn gitignore_sync_action_authenticates_only_github_release_requests() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    product_release(root, "gitignore-sync", "1.2.3", "#!/bin/sh\necho 1.2.3\n");
    verifier(root);
    let text = fs::read_to_string(root.join("out/action.yml")).unwrap();
    assert!(text.contains("GH_TOKEN: ${{ inputs.token }}"));
    tool(
        &root.join("gh"),
        r#"
test "$GH_TOKEN" = fixture-only
case "$1" in
  api)
    test "$*" = "api --hostname github.com repos/kirchDev/gitignore-sync/releases/latest"
    echo latest >> "$HOME/authenticated"
    echo '{"tag_name":"v1.2.3"}' ;;
  release)
    test "$2 $3 $4 $5 $6" = "download v1.2.3 --repo github.com/kirchDev/gitignore-sync --pattern"
    echo "$7" >> "$HOME/authenticated"
    test -z "${REFUSE_DOWNLOAD:-}"
    cp "$FIXTURES/$7" "$7" ;;
  *) exit 1 ;;
esac"#,
    );
    let requests = root.join("requests");
    let authenticated = root.join("authenticated");
    let install = |version| {
        let mut cmd = gis_action(root, version, "Linux", "X64");
        cmd.env("GH_TOKEN", "fixture-only");
        cmd
    };
    let asset = "gitignore-sync-x86_64-unknown-linux-musl.tar.gz";
    for (version, lookup) in [("latest", "latest\n"), ("1.2.3", "")] {
        run(&mut install(version));
        assert!(!requests.exists(), "unexpected anonymous download");
        assert_eq!(
            fs::read_to_string(&authenticated).unwrap(),
            format!("{lookup}SHA256SUMS\nSHA256SUMS.sig\n{asset}\n{asset}.sig\n")
        );
        fs::remove_file(&authenticated).unwrap();
    }

    let refused = install("1.2.3")
        .env("REFUSE_DOWNLOAD", "1")
        .output()
        .unwrap();
    assert!(!refused.status.success() && !requests.exists());
    assert_eq!(fs::read_to_string(&authenticated).unwrap(), "SHA256SUMS\n");
    fs::remove_file(&authenticated).unwrap();

    run(install("latest")
        .env("GITIGNORE_SYNC_API_URL", "https://mirror.invalid/api")
        .env("GITIGNORE_SYNC_RELEASE_URL", "https://mirror.invalid/files"));
    assert!(!authenticated.exists());
    let urls = fs::read_to_string(requests).unwrap();
    assert_eq!(urls.lines().count(), 5);
    assert!(
        urls.lines()
            .all(|url| url.starts_with("https://mirror.invalid/"))
    );
}

fn bumpthis_action(root: &Path, tag: &str) -> Command {
    let mut cmd = action_step(root);
    cmd.env("RUNNER_OS", "Linux")
        .env("RUNNER_ARCH", "X64")
        .env("BUMPTHIS_COMMAND", "next")
        .env("BUMPTHIS_VERSION", tag)
        .arg("out/integrations/github/action.sh");
    cmd
}

fn bumpthis_release(version: &str) -> tempfile::TempDir {
    let tmp = tempdir().unwrap();
    product_release(
        tmp.path(),
        "bumpthis",
        version,
        &format!("#!/bin/sh\necho 'bumpthis {version}'\n"),
    );
    verifier(tmp.path());
    tmp
}

#[test]
fn bumpthis_action_uses_the_runner_target() {
    let tmp = bumpthis_release("1.2.3");
    let root = tmp.path();
    let requests = root.join("requests");
    for (arch, expected, provider) in [
        ("arm64", "aarch64", "GITEA"),
        ("AARCH64", "aarch64", "GITHUB"),
        ("X64", "x86_64", "GITHUB"),
        ("amd64", "x86_64", "FORGEJO"),
        ("x86_64", "x86_64", "GITHUB"),
    ] {
        run(bumpthis_action(root, "bumpthis-v1.2.3")
            .env_remove("GITHUB_OUTPUT")
            .env(format!("{provider}_OUTPUT"), root.join("output"))
            .env(format!("{provider}_PATH"), root.join("path"))
            .env("RUNNER_OS", "Linux")
            .env("RUNNER_ARCH", arch));
        let urls = fs::read_to_string(&requests).unwrap();
        let asset = format!("/bumpthis-{expected}-unknown-linux-musl.tar.gz");
        assert!(
            urls.lines().any(|url| url.ends_with(&asset)),
            "{arch}: {urls}"
        );
        fs::remove_file(&requests).unwrap();
    }
    tool(
        &root.join("uname"),
        r#"case "$1" in -s) echo Linux ;; -m) echo aarch64 ;; esac"#,
    );
    run(bumpthis_action(root, "bumpthis-v1.2.3")
        .env_remove("RUNNER_OS")
        .env_remove("RUNNER_ARCH"));
    assert!(
        fs::read_to_string(&requests)
            .unwrap()
            .contains("/bumpthis-aarch64-unknown-linux-musl.tar.gz")
    );
    fs::remove_file(&requests).unwrap();
    for (os, arch) in [("Linux", "X86"), ("macOS", "X64"), ("Windows", "ARM64")] {
        let out = bumpthis_action(root, "bumpthis-v1.2.3")
            .env("RUNNER_OS", os)
            .env("RUNNER_ARCH", arch)
            .output()
            .unwrap();
        assert!(
            !out.status.success() && !requests.exists(),
            "{os}/{arch}: {out:?}"
        );
    }
}

#[test]
fn bumpthis_action_keeps_the_requested_mirror_directory() {
    let tmp = bumpthis_release("1.2.3");
    let root = tmp.path();
    let requests = root.join("requests");
    for base in [
        "https://[fd00::1]/assets/",
        "https://mirror.example:8443/assets",
    ] {
        for tag in ["v1.2.3", "bumpthis-v1.2.3"] {
            run(bumpthis_action(root, tag).env("BUMPTHIS_ASSET_BASE_URL", base));
            let urls = fs::read_to_string(&requests).unwrap();
            let prefix = format!("{}/{tag}/", base.trim_end_matches('/'));
            assert_eq!(urls.lines().count(), 4);
            assert!(urls.lines().all(|url| url.starts_with(&prefix)), "{urls}");
            fs::remove_file(&requests).unwrap();
        }
    }
    for bad in [
        "https://user@mirror.example/assets",
        "http://mirror.example",
        "https://[fd00::1",
        "https://mirror.example/path?query",
        "https://mirror.example/#fragment",
    ] {
        let out = bumpthis_action(root, "v1.2.3")
            .env("BUMPTHIS_ASSET_BASE_URL", bad)
            .output()
            .unwrap();
        assert!(
            !out.status.success() && !requests.exists(),
            "{bad}: {out:?}"
        );
    }
}

#[test]
fn bumpthis_action_requires_an_exact_tag_before_release_selection() {
    let tmp = bumpthis_release("1.2.3-rc.1");
    let root = tmp.path();
    for tag in ["v1.2.3-rc.1", "bumpthis-v1.2.3-rc.1"] {
        run(&mut bumpthis_action(root, tag));
    }
    let requests = root.join("requests");
    fs::remove_file(&requests).unwrap();
    for tag in [
        "latest",
        "1.2.3-rc.1",
        "bumpthis-vv1.2.3-rc.1",
        "v1.2.3-rc..1",
        "v01.2.3",
        "v1.2.3-01",
    ] {
        let out = bumpthis_action(root, tag).output().unwrap();
        assert!(
            !out.status.success() && !requests.exists(),
            "{tag}: {out:?}"
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("exact CLI release tag"),
            "{tag}: {out:?}"
        );
    }
    // A valid tag with build metadata still needs an exact listed release.
    let out = bumpthis_action(root, "v1.2.3-rc.1+build.007")
        .output()
        .unwrap();
    assert!(!out.status.success() && !requests.exists());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("unlisted release"),
        "{out:?}"
    );
}

#[test]
fn bumpthis_installer_matches_one_exact_release_selector() {
    let tmp = bumpthis_release("1.2.3");
    let root = tmp.path();
    tool(&root.join("cosign"), "exit 1");
    let requests = root.join("requests");
    for version in ["1.2.3", "0.12.0"] {
        for tag in [
            format!("bumpthis-vv{version}"),
            format!("bumpthis-v{version}\n"),
            format!("bumpthis-v{version}-rc..1"),
            format!("vv{version}"),
            format!("bumpthis-bumpthis-v{version}"),
        ] {
            for latest in [false, true] {
                fs::write(&requests, "").unwrap();
                let mut cmd = offline(root);
                let expected = if latest {
                    cmd.env("LATEST_TAG", tag.replace('\n', "\\n"));
                    "https://api.github.com/repos/kirchDev/bumpthis/releases/latest\n"
                } else {
                    cmd.args(["--version", &tag]);
                    ""
                };
                let out = cmd.output().unwrap();
                let urls = fs::read_to_string(&requests).unwrap();
                assert!(!out.status.success(), "{tag:?} latest={latest}: {out:?}");
                assert_eq!(urls, expected, "{tag:?} latest={latest}");
            }
        }
    }
    fs::remove_file(&requests).unwrap();
    for selector in [
        "1.2.3",
        "v1.2.3",
        "bumpthis-1.2.3",
        "bumpthis-v1.2.3",
        "latest",
    ] {
        run(offline(root).env("LATEST_TAG", "bumpthis-v1.2.3").args([
            "--version",
            selector,
            "--dir",
            selector,
        ]));
        let urls = fs::read_to_string(&requests).unwrap();
        assert_eq!(
            urls.matches("/releases/latest").count(),
            usize::from(selector == "latest")
        );
        assert_eq!(urls.matches("/download/bumpthis-v1.2.3/").count(), 4);
        fs::remove_file(&requests).unwrap();
    }
}

#[test]
fn product_action_steps() {
    for bin in ["gitignore-sync", "bumpthis", "forgemap"] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let script = match bin {
            "bumpthis" => {
                r#"#!/bin/sh
case "$1" in
--version) echo 'bumpthis 1.2.3';;
--help) echo '  --output-schema <SCHEMA>';;
*)
  schema=$DEFAULT_SCHEMA
  if [ "$1" = --output-schema ]; then schema=$2; shift 2; fi
  test "$schema" = v1 || exit 5
  test "$1 $2 $3" = "ci-run github --" && test "$4" = "next --all" || exit 7
  echo 'pending=true' >> "$GITHUB_OUTPUT"
  echo 'result={"schemaVersion":1}' >> "$GITHUB_OUTPUT"
  ;;
esac
"#
            }
            "gitignore-sync" => {
                r#"#!/bin/sh
if [ "$1" = --version ]; then echo 1.2.3; exit; fi
test "$1 $2" = "check --" && test "$3" = "my repo"
"#
            }
            _ => "#!/bin/sh\necho 'forgemap 1.2.3'\n",
        };
        product_release(root, bin, "1.2.3", script);
        verifier(root);
        let stage = root.join("out");
        let text = fs::read_to_string(stage.join("action.yml")).unwrap();
        let output = root.join("output");
        let step = || action_step(root);
        if bin == "bumpthis" {
            for key in [
                "asset-base-url",
                "binary-path",
                "version",
                "command",
                "pending",
                "next-version",
                "result",
                "bump",
            ] {
                assert!(text.contains(&format!("  {key}:")))
            }
            let action = stage.join("integrations/github/action.sh");
            for default in ["legacy", "v1"] {
                run(bumpthis_action(root, "bumpthis-v1.2.3")
                    .env("DEFAULT_SCHEMA", default)
                    .env("BUMPTHIS_COMMAND", "next --all"));
            }
            assert_eq!(
                fs::read_to_string(&output).unwrap(),
                "pending=true\nresult={\"schemaVersion\":1}\n".repeat(2)
            );
            tool(
                &root.join("trusted"),
                "test \"$1\" = ci-run || exit 1; exit 17",
            );
            assert_eq!(
                step()
                    .env("BUMPTHIS_BINARY_PATH", root.join("trusted"))
                    .env("BUMPTHIS_COMMAND", "next")
                    .arg(&action)
                    .status()
                    .unwrap()
                    .code(),
                Some(17)
            );
        } else {
            let steps = action_steps(&text);
            assert!(text.contains("default: latest"));
            run(step()
                .env("RUNNER_OS", "Linux")
                .env("RUNNER_ARCH", "X64")
                .env("VERSION", "latest")
                .args(["-ec", &steps[0]]));
            let requests = fs::read_to_string(root.join("requests")).unwrap();
            assert_eq!(requests.matches("/releases/latest").count(), 1);
            assert!(
                requests
                    .lines()
                    .skip(1)
                    .all(|url| url.contains("/download/v1.2.3/"))
            );
            let file = fs::read_to_string(&output).unwrap();
            let installed = file.trim().strip_prefix("bin=").unwrap();
            assert!(Path::new(installed).is_file());
            if bin == "gitignore-sync" {
                for (dir, code) in [("my repo", 0), ("other", 1)] {
                    assert_eq!(
                        step()
                            .env("GIS_BIN", installed)
                            .env("GIS_DIR", dir)
                            .args(["-ec", &steps[1]])
                            .status()
                            .unwrap()
                            .code(),
                        Some(code)
                    );
                }
                assert!(
                    fs::read_to_string(&output)
                        .unwrap()
                        .ends_with("status=in-sync\nstatus=drifted\n")
                );
            }
        }
    }
}

#[test]
fn prereleases_do_not_update_homebrew_and_wrong_tags_are_refused() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    product_release(
        root,
        "forgemap",
        "1.0.0-rc.2",
        "#!/bin/sh\necho 'forgemap 1.0.0-rc.2'\n",
    );
    assert!(!root.join("out/Formula").exists());
    let output = Command::new(CLI)
        .current_dir(root)
        .args([
            "pack",
            "forgemap",
            "other",
            "--version",
            "1.0.0-rc.2",
            "--tag",
            "v1.0.0",
            "--assets",
            "assets",
            "--target",
            HOST,
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("tag"));
    assert!(!root.join("other").exists());
}

#[test]
fn conflict_after_receipt_creation_rolls_it_back() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    product_release(root, "gitignore-sync", "1.2.3", "#!/bin/sh\necho 1.2.3\n");
    verifier(root);
    let dir = root.join("bin");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("gis"), "other").unwrap();
    let failed = offline(root)
        .env("GITIGNORE_SYNC_INSTALL_DIR", &dir)
        .env("GITIGNORE_SYNC_VERSION", "1.2.3")
        .output()
        .unwrap();
    assert!(
        !failed.status.success() && String::from_utf8_lossy(&failed.stderr).contains("alias"),
        "{failed:?}"
    );
    assert_eq!(fs::read_to_string(dir.join("gis")).unwrap(), "other");
    assert!(!dir.join("gitignore-sync").exists());
    assert!(!dir.join(".gitignore-sync.receipt").exists());
    run(offline(root)
        .env("GITIGNORE_SYNC_INSTALL_DIR", &dir)
        .env("GITIGNORE_SYNC_VERSION", "1.2.3")
        .arg("--no-alias"));
    assert!(dir.join(".gitignore-sync.receipt").exists());
}

#[test]
#[ignore = "requires ZUNDER_FIXTURE_CACHE with the 14 pinned archives"]
fn packaged_reference_archives() {
    let cache = std::env::var_os("ZUNDER_FIXTURE_CACHE").unwrap();
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/releases.json")).unwrap();
    for (bin, version) in [
        ("gitignore-sync", "0.13.0"),
        ("forgemap", "0.27.0"),
        ("bumpthis", "0.12.0"),
    ] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let (keys, tag, targets) = prepare_product(root, bin, version);
        let assets = root.join("assets");
        let mut sums = String::new();
        for target in targets {
            let name = format!("{bin}-{target}.tar.gz");
            let bytes = fs::read(Path::new(&cache).join(&name)).unwrap();
            let digest = hash(&bytes);
            assert_eq!(digest, expected[&name]["sha256"]);
            sums.push_str(&format!("{digest}  {name}\n"));
            signed(&assets, &keys, bin, &tag, &name, &bytes);
        }
        signed(&assets, &keys, bin, &tag, "SHA256SUMS", sums.as_bytes());
        run(&mut product_pack(root, bin, version, &tag, targets));
        let platforms = [
            "linux-x64",
            "linux-arm64",
            "darwin-arm64",
            "darwin-x64",
            "win32-x64",
        ];
        for (target, platform) in targets.iter().zip(platforms) {
            let path = assets.join(format!("{bin}-{target}.tar.gz"));
            let mut tar =
                tar::Archive::new(flate2::read::GzDecoder::new(fs::File::open(path).unwrap()));
            let mut entries = tar.entries().unwrap();
            let mut entry = entries.next().unwrap().unwrap();
            let mut expected = vec![];
            entry.read_to_end(&mut expected).unwrap();
            let native = root.join(format!("out/npm/{platform}"));
            let manifest: serde_json::Value =
                serde_json::from_slice(&fs::read(native.join("package.json")).unwrap()).unwrap();
            assert_eq!(manifest["name"], format!("@kirchdev/{bin}-{platform}"));
            assert_eq!(manifest["version"], version);
            let (os, cpu) = platform.split_once('-').unwrap();
            assert_eq!(manifest["os"][0], os);
            assert_eq!(manifest["cpu"][0], cpu);
            let file = native.join("bin").join(entry.path().unwrap());
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o755
            );
            assert!(fs::read(file).unwrap() == expected);
        }
    }
}

#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn product_specific_launcher_hints() {
    for bin in ["gitignore-sync", "forgemap", "bumpthis"] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        product_release(
            root,
            bin,
            "1.2.3",
            r#"#!/bin/sh
echo "${GITIGNORE_SYNC_NPM_BIN:-}|${FORGEMAP_NPM_BIN:-}|${BUMPTHIS_NPM_BIN:-}"
"#,
        );
        let npm = root.join("out/npm");
        let scope = npm.join("launcher/node_modules/@kirchdev");
        fs::create_dir_all(&scope).unwrap();
        std::os::unix::fs::symlink(
            npm.join("linux-x64"),
            scope.join(format!("{bin}-linux-x64")),
        )
        .unwrap();
        let path = npm.join(format!("launcher/bin/{bin}.mjs"));
        let output = run(Command::new("node")
            .env_remove("GITIGNORE_SYNC_NPM_BIN")
            .env_remove("FORGEMAP_NPM_BIN")
            .env_remove("BUMPTHIS_NPM_BIN")
            .arg(&path));
        let path = path.display();
        let expected = match bin {
            "gitignore-sync" => format!("{path}||\n"),
            "forgemap" => format!("|{path}|\n"),
            _ => "||\n".into(),
        };
        assert_eq!(output, expected);
    }
}
