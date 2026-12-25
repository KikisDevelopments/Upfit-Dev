//! Which application id is usable.

use crate::{Config, Status};

/// The id to connect with, or the status that explains why there is nothing to connect.
pub(crate) fn usable_app_id(config: &Config) -> Result<String, Status> {
    if !config.enabled || !cfg!(any(windows, unix)) {
        return Err(Status::Off);
    }
    let id = config.app_id.as_deref().unwrap_or("").trim();
    if id.is_empty() {
        return Err(Status::NoAppId);
    }
    // Discord ids are 64-bit numbers written as text.
    if id.len() > 20 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Status::Error("The Discord application id is not a number".to_owned()));
    }
    Ok(id.to_owned())
}

#[cfg(all(test, any(windows, unix)))]
mod tests {
    use super::*;

    fn config(app_id: Option<&str>, enabled: bool) -> Config {
        Config { app_id: app_id.map(str::to_owned), enabled }
    }

    #[test]
    fn switched_off_wins_over_everything() {
        assert_eq!(usable_app_id(&config(Some("123"), false)), Err(Status::Off));
        assert_eq!(usable_app_id(&Config::default()), Err(Status::Off));
    }

    #[test]
    fn missing_or_blank_id_is_no_app_id() {
        assert_eq!(usable_app_id(&config(None, true)), Err(Status::NoAppId));
        assert_eq!(usable_app_id(&config(Some("  "), true)), Err(Status::NoAppId));
    }

    #[test]
    fn an_id_must_be_a_number() {
        assert_eq!(usable_app_id(&config(Some(" 123456789012345678 "), true)), Ok("123456789012345678".to_owned()));
        for bad in ["abc", "12 34", "1\"2", "123456789012345678901"] {
            assert!(matches!(usable_app_id(&config(Some(bad), true)), Err(Status::Error(_))), "{bad}");
        }
    }
}
