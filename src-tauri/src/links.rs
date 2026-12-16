//! Links in answers. Model output is untrusted (web search feeds it arbitrary
//! pages), so a link is only ever opened outside the app: web links in the
//! system browser, mail links in the mail app. The app's own window never
//! navigates away from the app.

use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Runtime, Url};

/// `raw` as a link the system may open, or why not. Only http, https and
/// mailto: anything else (`file:`, `javascript:`, a custom app scheme, a
/// relative path) is refused here, whatever the page asked for.
pub fn openable(raw: &str) -> Result<Url, String> {
    let url =
        Url::parse(raw.trim()).map_err(|_| "That isn't a link OpenYoke can open.".to_string())?;
    match url.scheme() {
        "http" | "https" | "mailto" => Ok(url),
        other => Err(format!(
            "OpenYoke only opens web and email links, not {other}: links."
        )),
    }
}

/// Whether `url` is the app itself: `tauri://localhost` on macOS and Linux,
/// `http(s)://tauri.localhost` on Windows, where custom schemes are served
/// under `<scheme>.localhost`. `about:blank` is let through too: it's empty,
/// and a webview may pass through it while starting up. A new custom scheme
/// that frames navigate to has to be added here.
pub fn is_app_url(url: &Url) -> bool {
    match url.scheme() {
        "tauri" | "about" => true,
        "http" | "https" => url.host_str() == Some("tauri.localhost"),
        _ => false,
    }
}

/// Keeps every window on the app's own pages. Links are opened with
/// `open_link`; this is the backstop for any navigation that gets past that,
/// so a web page can never load inside the window that can call the backend.
pub fn navigation_guard<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("navigation-guard")
        .on_navigation(|_webview, url| {
            let allowed = is_app_url(url);
            if !allowed {
                eprintln!("[links] blocked the window from navigating to {url}");
            }
            allowed
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_web_and_mail_links() {
        for raw in [
            "https://example.com/a?b=c#d",
            "http://example.com",
            "mailto:me@example.com",
            "  https://example.com  ",
        ] {
            assert!(openable(raw).is_ok(), "{raw}");
        }
    }

    #[test]
    fn refuses_every_other_scheme() {
        for raw in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,hi",
            "tauri://localhost/index.html",
            "ftp://example.com",
            "vscode://file/etc/passwd",
            "ssh://example.com",
        ] {
            assert!(openable(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn refuses_what_isnt_a_link() {
        for raw in [
            "",
            "example.com",
            "/etc/passwd",
            "../settings",
            "#top",
            "https://",
        ] {
            assert!(openable(raw).is_err(), "{raw:?}");
        }
    }

    #[test]
    fn says_which_scheme_was_refused() {
        assert_eq!(
            openable("file:///x").unwrap_err(),
            "OpenYoke only opens web and email links, not file: links."
        );
    }

    #[test]
    fn the_app_is_its_own_pages_and_nothing_else() {
        for raw in [
            "tauri://localhost/",
            "tauri://localhost/index.html",
            "http://tauri.localhost/",
            "https://tauri.localhost/index.html",
            "about:blank",
        ] {
            assert!(is_app_url(&Url::parse(raw).unwrap()), "{raw}");
        }
        for raw in [
            "https://example.com/",
            "http://localhost:8080/",
            "http://dev.localhost:3000/",
            "https://tauri.localhost.example.com/",
            "file:///Users/me/index.html",
            "mailto:me@example.com",
            "data:text/html,hi",
        ] {
            assert!(!is_app_url(&Url::parse(raw).unwrap()), "{raw}");
        }
    }
}
