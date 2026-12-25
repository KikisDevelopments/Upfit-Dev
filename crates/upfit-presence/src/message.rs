//! What is sent: every text and image key is a constant here, picked by the closed enums.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::{Activity, Product, State};

/// Image key: the name this picture must have under "Rich Presence, Art Assets" in Discord's
/// developer portal. A key without a picture should do no harm; Discord then has none to show.
pub const IMAGE_STUDIO: &str = "upfit_studio";
/// Image key for Upfit Sirens, see [`IMAGE_STUDIO`].
pub const IMAGE_SIRENS: &str = "upfit_sirens";
/// Image key for Upfit Check, see [`IMAGE_STUDIO`].
pub const IMAGE_CHECK: &str = "upfit_check";

impl Product {
    fn name(self) -> &'static str {
        match self {
            Self::Studio => "Upfit Studio",
            Self::Sirens => "Upfit Sirens",
            Self::Check => "Upfit Check",
        }
    }

    fn image(self) -> &'static str {
        match self {
            Self::Studio => IMAGE_STUDIO,
            Self::Sirens => IMAGE_SIRENS,
            Self::Check => IMAGE_CHECK,
        }
    }
}

impl State {
    fn text(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::EditingVehicle => "Editing a vehicle",
            Self::PaintingSirenPattern => "Painting a siren pattern",
            Self::CheckingFiles => "Checking files",
            Self::Exporting => "Exporting",
        }
    }
}

/// An activity as Discord sees it: the clock in whole seconds. Two calls that differ by less are
/// the same activity and cost no update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shown {
    product: Product,
    state: State,
    start: Option<u64>,
}

impl From<Activity> for Shown {
    fn from(activity: Activity) -> Self {
        let seconds = |t: SystemTime| t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs());
        // A start in the future makes no sense as "elapsed": show no clock.
        let now = seconds(SystemTime::now()).unwrap_or(0);
        let start = activity.since.and_then(seconds).filter(|s| *s <= now);
        Self { product: activity.product, state: activity.state, start }
    }
}

pub(crate) fn handshake(app_id: &str) -> Value {
    json!({ "v": 1, "client_id": app_id })
}

/// The `SET_ACTIVITY` command; `None` takes the activity away.
pub(crate) fn set_activity(shown: Option<Shown>, pid: u32, nonce: &str) -> Value {
    json!({ "cmd": "SET_ACTIVITY", "args": { "pid": pid, "activity": shown.map(activity_json) }, "nonce": nonce })
}

fn activity_json(shown: Shown) -> Value {
    let mut assets = json!({ "large_image": shown.product.image(), "large_text": shown.product.name() });
    if shown.product != Product::Studio {
        assets["small_image"] = IMAGE_STUDIO.into();
        assets["small_text"] = "Part of Upfit".into();
    }
    let mut activity = json!({
        "type": 0, // "Playing"
        "details": shown.product.name(),
        "state": shown.state.text(),
        "assets": assets,
        "instance": false,
    });
    if let Some(start) = shown.start {
        activity["timestamps"] = json!({ "start": start });
    }
    activity
}

/// The parts of an answer that are looked at. The rest, such as the user's name and id in the
/// `READY` event, is dropped here and never stored or logged.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Answer {
    pub event: Option<String>,
    pub nonce: Option<String>,
}

pub(crate) fn answer(payload: &[u8]) -> Answer {
    let json: Value = serde_json::from_slice(payload).unwrap_or_default();
    let text = |key: &str| json.get(key).and_then(Value::as_str).map(str::to_owned);
    Answer { event: text("evt"), nonce: text("nonce") }
}

/// Code and message of a `CLOSE` frame, or of the `data` of an `ERROR` event, as one short line.
pub(crate) fn reason(payload: &[u8]) -> (Option<i64>, String) {
    let json: Value = serde_json::from_slice(payload).unwrap_or_default();
    let data = json.get("data").unwrap_or(&json);
    let code = data.get("code").and_then(Value::as_i64);
    let message: String = data.get("message").and_then(Value::as_str).unwrap_or("no reason given").chars().filter(|c| !c.is_control()).take(120).collect();
    let line = code.map_or_else(|| message.clone(), |code| format!("{message} ({code})"));
    (code, line)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const PRODUCTS: [Product; 3] = [Product::Studio, Product::Sirens, Product::Check];
    const STATES: [State; 5] = [State::Idle, State::EditingVehicle, State::PaintingSirenPattern, State::CheckingFiles, State::Exporting];

    #[test]
    fn the_full_message_is_exactly_this() {
        let since = Some(UNIX_EPOCH + Duration::from_millis(1_507_665_886_900));
        let shown = Activity { product: Product::Sirens, state: State::PaintingSirenPattern, since }.into();
        let expected = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": 42, "activity": {
                "type": 0,
                "details": "Upfit Sirens",
                "state": "Painting a siren pattern",
                "timestamps": { "start": 1_507_665_886 },
                "assets": {
                    "large_image": "upfit_sirens", "large_text": "Upfit Sirens",
                    "small_image": "upfit_studio", "small_text": "Part of Upfit"
                },
                "instance": false
            }},
            "nonce": "7"
        });
        assert_eq!(set_activity(Some(shown), 42, "7"), expected);
    }

    #[test]
    fn clearing_sends_a_null_activity() {
        assert_eq!(set_activity(None, 42, "8"), json!({ "cmd": "SET_ACTIVITY", "args": { "pid": 42, "activity": null }, "nonce": "8" }));
    }

    /// Discord's `discord_rpc.h`: texts 128 bytes, keys 32. Texts need at least 2 characters.
    #[test]
    fn every_combination_is_within_the_limits() {
        for product in PRODUCTS {
            for state in STATES {
                let json = activity_json(Activity { product, state, since: None }.into());
                assert!(json.get("timestamps").is_none());
                for text in [&json["details"], &json["state"], &json["assets"]["large_text"]] {
                    assert!((2..=128).contains(&text.as_str().unwrap().len()), "{text}");
                }
                let key = json["assets"]["large_image"].as_str().unwrap();
                assert!(key.len() <= 32 && key == key.to_lowercase(), "{key}");
            }
        }
    }

    #[test]
    fn a_start_before_1970_or_in_the_future_shows_no_clock() {
        for since in [UNIX_EPOCH - Duration::from_secs(5), SystemTime::now() + Duration::from_secs(3600)] {
            let shown = Shown::from(Activity { product: Product::Studio, state: State::Idle, since: Some(since) });
            assert_eq!(shown.start, None);
        }
    }

    #[test]
    fn reasons_are_short_clean_lines() {
        assert_eq!(reason(br#"{"code":4000,"message":"Invalid Client ID"}"#), (Some(4000), "Invalid Client ID (4000)".to_owned()));
        assert_eq!(reason(br#"{"evt":"ERROR","data":{"code":4007,"message":"a\nb"}}"#), (Some(4007), "ab (4007)".to_owned()));
        assert_eq!(reason(b"not json"), (None, "no reason given".to_owned()));
        let long = json!({ "message": "\u{e4}".repeat(500) }).to_string();
        assert_eq!(reason(long.as_bytes()).1.chars().count(), 120);
    }

    #[test]
    fn answers_that_are_not_json_are_empty() {
        assert_eq!(answer(b"\xff\x00"), Answer::default());
        assert_eq!(answer(b"[1,2]"), Answer::default());
    }
}
