// Offline model of gitignore-sync v0.13.0's release URL selection.
fn main() {
    for name in ["GITIGNORE_SYNC_API_URL", "GITIGNORE_SYNC_DOWNLOAD_URL"] {
        println!("{}", std::env::var(name).unwrap());
    }
}
