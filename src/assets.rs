//! Icons compiled into the binary (simple stroke SVGs, tinted by text color).

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

const S: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#;

fn icon(body: &str) -> Cow<'static, [u8]> {
    Cow::Owned(format!("{S}{body}</svg>").into_bytes())
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let body = match path {
            "power" => r#"<path d="M12 3v8"/><path d="M6.3 6.8a8 8 0 1 0 11.4 0"/>"#,
            "back" => r#"<path d="M15 5l-7 7 7 7"/>"#,
            "chevron" => r#"<path d="M9 5l7 7-7 7"/>"#,
            "plus" => r#"<path d="M12 5v14M5 12h14"/>"#,
            "bulb" => r#"<path d="M9 18h6M10 21h4"/><path d="M12 3a6 6 0 0 0-3.6 10.8c.7.6 1.1 1.3 1.1 2.2h5c0-.9.4-1.6 1.1-2.2A6 6 0 0 0 12 3z"/>"#,
            "home" => r#"<path d="M4 11l8-7 8 7"/><path d="M6 10v10h12V10"/>"#,
            "user" => r#"<circle cx="12" cy="8" r="4"/><path d="M4 21c1.5-4 4.5-6 8-6s6.5 2 8 6"/>"#,
            "sun" => r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M2 12h2M20 12h2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/>"#,
            "palette" => r#"<path d="M12 3a9 9 0 1 0 0 18c1 0 1.5-.7 1.5-1.5 0-.5-.2-.8-.5-1.2-.3-.4-.5-.7-.5-1.2 0-.9.7-1.6 1.6-1.6H16a5 5 0 0 0 5-5C21 6.6 17 3 12 3z"/><circle cx="7.5" cy="11" r="1"/><circle cx="10.5" cy="7.5" r="1"/><circle cx="15" cy="8" r="1"/>"#,
            "sparkle" => r#"<path d="M12 3l2 6 6 2-6 2-2 6-2-6-6-2 6-2z"/>"#,
            "wifi" => r#"<path d="M2 9a15 15 0 0 1 20 0M5 12.5a10 10 0 0 1 14 0M8.5 16a5 5 0 0 1 7 0"/><circle cx="12" cy="19" r="1"/>"#,
            _ => return Ok(None),
        };
        Ok(Some(icon(body)))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}
