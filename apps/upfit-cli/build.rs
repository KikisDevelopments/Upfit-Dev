//! Release version and Windows resources (shared with the app, see `release.rs`).

#[path = "../upfit-app/resources/release.rs"]
mod release;

fn main() {
    release::setup("upfit-cli", "Upfit command line tool");
}
