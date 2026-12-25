//! Shows every state in the Discord on this PC, one after the other, then clears it.
//!
//! `cargo run -p upfit-presence --example presence_demo -- <application id>`

use std::thread;
use std::time::{Duration, SystemTime};

use upfit_presence::{Activity, Config, Presence, Product, State};

const STEPS: [(Product, State); 5] = [
    (Product::Studio, State::Idle),
    (Product::Studio, State::EditingVehicle),
    (Product::Sirens, State::PaintingSirenPattern),
    (Product::Check, State::CheckingFiles),
    (Product::Studio, State::Exporting),
];

fn main() {
    let Some(app_id) = std::env::args().nth(1) else {
        eprintln!("Usage: presence_demo <Discord application id>");
        std::process::exit(2);
    };
    let started = SystemTime::now();
    let presence = Presence::new(Config { app_id: Some(app_id), enabled: true });
    for (product, state) in STEPS {
        presence.set(Activity { product, state, since: Some(started) });
        println!("{product:?}, {state:?}");
        // Discord takes an update about every 5 seconds, so each one stays up for 10.
        for _ in 0..5 {
            thread::sleep(Duration::from_secs(2));
            println!("    {:?}", presence.status());
        }
    }
    drop(presence);
    println!("Cleared.");
}
