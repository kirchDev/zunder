use std::{fs, io::Read, path::Path, process::Command};
use zunder_update::{Response, Transport};

pub const HOST: &str = "x86_64-unknown-linux-musl";
pub const CLI: &str = env!("CARGO_BIN_EXE_zunder");

pub fn pack(root: &Path) -> Command {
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

pub fn project(root: &Path, name: &str, bytes: &[u8]) {
    project_at(root, name, "v", "0.1.0", bytes);
}

pub fn project_at(root: &Path, name: &str, prefix: &str, version: &str, bytes: &[u8]) {
    let mut release = zunder_testing::Release::serve(
        &format!("kirchDev/{name}"),
        name,
        HOST,
        prefix,
        version,
        bytes,
    )
    .unwrap();
    assert!(
        Command::new(CLI)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .current_dir(root)
            .args(["new", name, "--public-key", release.public_key()])
            .status()
            .unwrap()
            .success()
    );
    if version != "0.1.0" || prefix != "v" {
        let manifest = root.join(name).join("Cargo.toml");
        let text = fs::read_to_string(&manifest)
            .unwrap()
            .replacen(
                "version = \"0.1.0\"",
                &format!("version = \"{version}\""),
                1,
            )
            .replace("tag-prefix = \"v\"", &format!("tag-prefix = \"{prefix}\""));
        fs::write(manifest, text).unwrap();
        assert!(
            Command::new(CLI)
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap())
                .current_dir(root)
                .args(["sync", name])
                .status()
                .unwrap()
                .success()
        );
    }
    fs::create_dir(root.join("assets")).unwrap();
    for file in ["SHA256SUMS".to_string(), format!("{name}-{HOST}.tar.gz")] {
        for asset in [file.clone(), format!("{file}.sig")] {
            let url = format!(
                "https://github.com/kirchDev/{name}/releases/download/{prefix}{version}/{asset}"
            );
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
            fs::write(root.join("assets").join(asset), data).unwrap();
        }
    }
}

pub fn verifier(root: &Path) {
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
    assert!(
        Command::new(env!("CARGO"))
            .current_dir(&project)
            .env("CARGO_TARGET_DIR", project.join("target"))
            .args(["build", "--offline"])
            .status()
            .unwrap()
            .success()
    );
    fs::copy(project.join("target/debug/minisign"), root.join("minisign")).unwrap();
}
