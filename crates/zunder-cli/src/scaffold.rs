use std::{fs, io, path::Path};

// Include the unpublished path dependencies so the consumer never refers to the
// generator's checkout. Keep the list explicit to exclude tests and local files.
macro_rules! snapshot {
    ($($path:literal),+ $(,)?) => {
        &[$(($path, include_str!(concat!("../../../",$path)))),+]
    };
}
const FILES: &[(&str, &str)] = snapshot!(
    "crates/zunder-cli/templates/main.rs.in",
    "crates/zunder-cli/templates/commands.rs.in",
    "crates/zunder-cli/templates/reference.rs.in",
    "crates/zunder-cli/templates/Cargo.toml.in",
    ".claude/settings.json",
    ".codex/rules/default.rules",
    "scripts/check-policy-parity.ts",
    "crates/zunder-cli/templates/package.json.in",
    "crates/zunder-cli/templates/pnpm-lock.yaml.in",
    ".nvmrc",
    "pnpm-workspace.yaml",
    ".gitignore",
    "rust-toolchain.toml",
    "LICENSE",
    "crates/zunder-config/Cargo.toml",
    "crates/zunder-config/src/lib.rs",
    "crates/zunder-diagnostic/Cargo.toml",
    "crates/zunder-diagnostic/src/lib.rs",
    "crates/zunder-mcp/Cargo.toml",
    "crates/zunder-mcp/src/document.rs",
    "crates/zunder-mcp/src/lib.rs",
    "crates/zunder-mcp/src/metadata.rs",
    "crates/zunder-mcp/src/process.rs",
    "crates/zunder-mcp/src/result.rs",
    "crates/zunder-mcp/src/scheduler.rs",
    "crates/zunder-mcp/src/tool.rs",
    "crates/zunder-output/Cargo.toml",
    "crates/zunder-output/src/lib.rs",
    "crates/zunder-platform/Cargo.toml",
    "crates/zunder-platform/src/access.rs",
    "crates/zunder-platform/src/access/unix.rs",
    "crates/zunder-platform/src/access/windows.rs",
    "crates/zunder-platform/src/child.rs",
    "crates/zunder-platform/src/child/windows.rs",
    "crates/zunder-platform/src/lib.rs",
    "crates/zunder-platform/src/replace.rs",
    "crates/zunder-process/Cargo.toml",
    "crates/zunder-process/src/lib.rs",
    "crates/zunder-process/src/run.rs",
    "crates/zunder-term/Cargo.toml",
    "crates/zunder-term/src/interrupt.rs",
    "crates/zunder-term/src/lib.rs",
    "crates/zunder-term/src/palette.rs",
    "crates/zunder-term/src/report.rs",
    "crates/zunder-term/src/writer.rs",
    "crates/zunder-update/Cargo.toml",
    "crates/zunder-update/src/client.rs",
    "crates/zunder-update/src/install.rs",
    "crates/zunder-update/src/lib.rs",
    "crates/zunder-update/src/notice.rs",
    "crates/zunder-update/src/transaction.rs",
    "crates/zunder-update/src/update.rs",
    "crates/zunder-update/src/verify.rs",
    "crates/zunder-version/Cargo.toml",
    "crates/zunder-version/src/lib.rs",
    "crates/zunder/Cargo.toml",
    "crates/zunder-reference/Cargo.toml",
    "crates/zunder-reference/src/lib.rs",
    "crates/zunder-reference/src/examples.rs",
    "crates/zunder-reference/src/writer.rs",
    "crates/zunder-reference/src/transaction.rs",
    "crates/zunder/src/completion.rs",
    "crates/zunder/src/globals.rs",
    "crates/zunder/src/info.rs",
    "crates/zunder/src/lib.rs",
    "crates/zunder/src/scope.rs",
    "crates/zunder/src/shell.rs",
);

macro_rules! site {
    ($($path:literal),+ $(,)?) => {
        &[$((concat!(".zunder/site/", $path), include_str!(concat!("../templates/site/", $path)))),+]
    };
}
pub const SITE: &[(&str, &str)] = site!(
    "app/app.config.ts",
    "duxt.build.ts",
    "nuxt.config.ts",
    "package.json",
    "pnpm-lock.yaml",
    "pnpm-workspace.yaml",
    ".gitignore",
);

pub fn materialize(root: &Path, name: &str, key: Option<&str>) -> io::Result<()> {
    for &(path, content) in FILES {
        let file = match path {
            "crates/zunder-cli/templates/reference.rs.in" => root.join("examples/reference.rs"),
            "crates/zunder-cli/templates/commands.rs.in" => root.join("src/commands.rs"),
            "crates/zunder-cli/templates/main.rs.in" => root.join("src/main.rs"),
            "crates/zunder-cli/templates/Cargo.toml.in" => root.join("Cargo.toml"),
            "crates/zunder-cli/templates/package.json.in" => root.join("package.json"),
            "crates/zunder-cli/templates/pnpm-lock.yaml.in" => root.join("pnpm-lock.yaml"),
            "LICENSE" => root.join(".zunder/framework/LICENSE"),
            _ => match path.strip_prefix("crates/") {
                Some(relative) => root.join(".zunder/framework").join(relative),
                None => root.join(path),
            },
        };
        fs::create_dir_all(file.parent().unwrap())?;
        if path.ends_with(".in") {
            fs::write(
                &file,
                content
                    .replace(
                        "@key@",
                        &key.map(|k| format!("public-key = \"{k}\""))
                            .unwrap_or_default(),
                    )
                    .replace("@name@", name)
                    .replace("@env@", &name.to_ascii_uppercase().replace('-', "_")),
            )?;
        } else if path == ".gitignore" {
            fs::write(&file, format!("{content}\n/.zunder-recovery.json\n"))?;
        } else {
            fs::write(&file, content)?;
        }
        fs::File::open(&file)?.sync_all()?;
        fs::File::open(file.parent().unwrap())?.sync_all()?;
    }
    Ok(())
}

pub const REVISION: &str = "9c8c187cad4c3194abb69e09eb3ad5b33decc243";
pub fn digest() -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for (name, bytes) in FILES.iter().chain(SITE) {
        hash.update(name);
        hash.update([0]);
        hash.update(bytes);
        hash.update([0]);
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}
