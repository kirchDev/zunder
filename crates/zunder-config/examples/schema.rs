#[path = "sample/config.rs"]
mod config;

fn main() {
    println!(
        "{}",
        serde_json::to_string_pretty(&zunder_config::schema::<config::Sample>()).unwrap()
    );
}
