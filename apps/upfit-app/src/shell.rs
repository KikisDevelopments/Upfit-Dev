//! The one place that hands a folder or a web page to Windows. Apart from the update
//! check (`updates.rs`) Upfit itself never goes online: a link is given to the user's browser, only on a click. With `UPFIT_NO_OPEN` set (the
//! screenshot scripts) nothing is started; `opendump` prints what would have been.

use std::path::Path;
use std::sync::Mutex;

static LAST: Mutex<String> = Mutex::new(String::new());

/// True = really start it.
fn note(what: String) -> bool {
    *LAST.lock().unwrap() = what;
    std::env::var_os("UPFIT_NO_OPEN").is_none()
}

pub fn dump() -> String {
    format!("opendump: {}", LAST.lock().unwrap())
}

/// Only plain https addresses without anything a shell or browser could read as more than one address.
fn plain(url: &str) -> bool {
    url.strip_prefix("https://").is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric() || "-._~/?=&#%:+".contains(c)))
}

pub fn web(ctx: &eframe::egui::Context, url: &str) {
    if plain(url) && note(format!("web {url}")) {
        ctx.open_url(eframe::egui::OpenUrl::new_tab(url));
    }
}

/// Put text on the clipboard. Scripted runs leave the user's clipboard alone.
pub fn copy(ctx: &eframe::egui::Context, text: &str) {
    if note(format!("copy {text:?}")) {
        ctx.copy_text(text.to_string());
    }
}

/// Open the file's folder with the file marked.
pub fn show_in_folder(p: &Path) {
    if !note(format!("folder of {}", p.display())) {
        return;
    }
    let mut c = std::process::Command::new("explorer");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.raw_arg(format!("/select,\"{}\"", p.display().to_string().replace('/', "\\")));
    }
    #[cfg(not(windows))]
    c.arg(p);
    let _ = c.spawn();
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_plain_https_addresses() {
        assert!(super::plain("https://www.modding-forum.com/guide/15-dirt-maps/"));
        for bad in ["http://a.b/", "file:///c:/x.exe", "https://", "https://a.b/\" & calc", "C:\\x.exe"] {
            assert!(!super::plain(bad), "{bad}");
        }
    }
}
