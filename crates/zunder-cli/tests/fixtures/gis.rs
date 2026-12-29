// Offline model of gitignore-sync v0.13.0. No request or download is made.
use std::{env, fs, process::exit};

fn base(name: &str, default: &str) -> String {
    env::var(name)
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default.to_owned())
        .trim_end_matches('/')
        .to_owned()
}

fn main() {
    if env::args().nth(1).as_deref() == Some("check") {
        if env::var_os("NO_COLOR").is_none() && env::var_os("FORCE_COLOR").is_some() {
            eprint!("\x1b[31m");
        }
        let Ok(file) = fs::read_to_string(".gitignore") else {
            eprintln!("no managed region");
            exit(1);
        };
        exit(i32::from(file.contains("/old-target\n# endregion")));
    }
    let api = base(
        "GITIGNORE_SYNC_API_URL",
        "https://api.github.com/repos/kirchDev/gitignore-sync",
    );
    if api.starts_with("http://") {
        eprintln!("{api}/releases/latest is not HTTPS");
        exit(1);
    }
    println!("{api}");
    println!(
        "{}",
        base(
            "GITIGNORE_SYNC_DOWNLOAD_URL",
            "https://github.com/kirchDev/gitignore-sync/releases/download",
        )
    );
}
