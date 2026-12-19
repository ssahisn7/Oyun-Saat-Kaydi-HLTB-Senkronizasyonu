use crate::model::Link;
use serde_json::{json, Value};

const SITE: &str = "https://howlongtobeat.com";

pub fn read_id(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|id| *id > 0)
}

pub fn user_id(answer: &Value) -> Option<u64> {
    read_id(&answer["data"][0]["user_id"])
}

pub fn progress(payload: &Value) -> Option<u64> {
    let progress = payload.pointer("/general/progress")?;
    let mut total = 0_u64;
    for (key, scale, max) in [
        ("hours", 3600, 1_000_000),
        ("minutes", 60, 59),
        ("seconds", 1, 59),
    ] {
        let number = match progress.get(key)? {
            Value::Null => 0,
            Value::String(text) if text.is_empty() => 0,
            Value::String(text) => text.parse().ok()?,
            value => value.as_u64()?,
        };
        if number > max {
            return None;
        }
        total += number * scale;
    }
    Some(total)
}

fn record_id(payload: &Value) -> Option<u64> {
    read_id(&payload["submissionId"])
}

fn header<'a>(request: &'a Value, name: &str) -> Option<&'a str> {
    request["headers"].as_array()?.iter().find_map(|item| {
        item["name"].as_str()?.eq_ignore_ascii_case(name)
            .then(|| item["value"].as_str()).flatten()
    })
}

pub fn read_exchange(har: &Value, played_ms: u64) -> Result<(Link, String), &'static str> {
    let entries = har["log"]["entries"].as_array().ok_or("HAR okunamadı.")?;
    let (entry, expected_id) = entries.iter().rev().find_map(|entry| {
        let request = &entry["request"];
        if request["method"] != "GET" || entry["response"]["status"].as_u64() != Some(200) {
            return None;
        }
        Some((entry, edit_id(request["url"].as_str()?)?))
    }).ok_or("Başarılı HowLongToBeat düzenleme sayfası bulunamadı.")?;
    let request = &entry["request"];
    let html = entry["response"]["content"]["text"].as_str()
        .ok_or("Ağ kaydında düzenleme sayfasının içeriği bulunamadı.")?;
    let (link, _) = new_link(html, expected_id, played_ms)?;
    let cookie_header = header(request, "cookie").ok_or("Oturum bilgisi bulunamadı.")?;
    let cookie = session_cookie(cookie_header.split(';').filter_map(|pair| pair.trim().split_once('=')))?;
    Ok((link, cookie))
}

pub fn new_link(html: &str, expected_id: u64, played_ms: u64) -> Result<(Link, String), &'static str> {
    let payload = edit_data(html)?;
    if record_id(&payload) != Some(expected_id) || !payload["adminId"].is_null() {
        return Err("Oyun kaydının düzenleme kimliği doğrulanamadı.");
    }
    let game_id = read_id(&payload["gameId"]).ok_or("Oyun kimliği bulunamadı.")?;
    let user_id = read_id(&payload["userId"]).ok_or("Profil kimliği bulunamadı.")?;
    let base_seconds = progress(&payload).ok_or("Oynama süresi alanı okunamadı.")?;
    let title = payload["title"].as_str().unwrap_or("Oyun kaydı").to_owned();
    let cover_image = extract_cover_url(html);
    Ok((Link {
        record_id: expected_id,
        user_id,
        game_id,
        base_seconds,
        local_at_link_ms: played_ms,
        confirmed_seconds: base_seconds,
        pending_seconds: None,
        cover_image,
    }, title))
}

pub fn session_cookie<'a>(cookies: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<String, &'static str> {
    let mut parts = Vec::new();
    for (name, value) in cookies {
        if matches!(name, "hltb_alive" | "hltb_online" | "hltb_view_list")
            && !value.is_empty()
            && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte) && byte != b';')
            && !parts.iter().any(|(existing, _)| *existing == name)
        {
            parts.push((name, value));
        }
    }
    if !parts.iter().any(|(name, _)| *name == "hltb_alive") {
        return Err("HowLongToBeat oturumu bulunamadı. Önce giriş yap.");
    }
    let cookie = parts.into_iter().map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>().join("; ");
    if cookie.len() > 2500 {
        return Err("HowLongToBeat oturumu geçersiz.");
    }
    Ok(cookie)
}

#[cfg(any(windows, target_os = "linux", test, feature = "check-win"))]
pub fn webview_cookie(data: &str) -> Result<String, &'static str> {
    let data: Value = serde_json::from_str(data).map_err(|_| "HowLongToBeat oturumu okunamadı.")?;
    let cookies = data["cookies"].as_array().ok_or("HowLongToBeat oturumu bulunamadı.")?;
    session_cookie(cookies.iter().filter_map(|cookie| {
        if !matches!(cookie["domain"].as_str(), Some("howlongtobeat.com" | ".howlongtobeat.com")) {
            return None;
        }
        Some((cookie["name"].as_str()?, cookie["value"].as_str()?))
    }))
}

#[cfg(any(windows, target_os = "linux", test, feature = "check-win"))]
pub fn restore_cookie_params(header: &str) -> Result<Value, &'static str> {
    let header = session_cookie(header.split(';').filter_map(|pair| pair.trim().split_once('=')))?;
    let cookies = header.split("; ").filter_map(|cookie| {
        let (name, value) = cookie.split_once('=')?;
        if !matches!(name, "hltb_alive" | "hltb_online") {
            return None;
        }
        Some(json!({
            "name": name,
            "value": value,
            "url": format!("{SITE}/"),
            "path": "/",
            "secure": true,
            "httpOnly": true,
        }))
    }).collect::<Vec<_>>();
    Ok(json!({ "cookies": cookies }))
}

pub fn edit_id(url: &str) -> Option<u64> {
    url.strip_prefix(SITE)?
        .strip_prefix("/submit/edit/")?
        .split(['?', '#'])
        .next()?
        .trim_end_matches('/')
        .parse::<u64>()
        .ok()
        .filter(|id| *id > 0)
}

fn edit_data(html: &str) -> Result<Value, &'static str> {
    let source = html.split_once("id=\"__NEXT_DATA__\"")
        .and_then(|(_, rest)| rest.split_once('>'))
        .and_then(|(_, rest)| rest.split_once("</script>"))
        .map(|(source, _)| source)
        .ok_or("HowLongToBeat düzenleme sayfası okunamadı.")?;
    let mut page: Value = serde_json::from_str(source)
        .map_err(|_| "HowLongToBeat düzenleme verisi okunamadı.")?;
    Ok(page.pointer_mut("/props/pageProps/editData")
        .ok_or("HowLongToBeat düzenleme kaydı bulunamadı.")?.take())
}

pub fn read_edit_page(html: &str, link: &Link) -> Result<Value, &'static str> {
    let payload = edit_data(html)?;
    if record_id(&payload) != Some(link.record_id)
        || read_id(&payload["userId"]) != Some(link.user_id)
        || read_id(&payload["gameId"]) != Some(link.game_id)
        || !payload["adminId"].is_null()
        || progress(&payload).is_none()
    {
        return Err("Canlı oyun kaydının kimliği veya içeriği doğrulanamadı.");
    }
    Ok(payload)
}

pub fn request_body(mut payload: Value, seconds: u64) -> Value {
    payload["general"]["progress"] = json!({
        "hours": seconds / 3600,
        "minutes": seconds / 60 % 60,
        "seconds": seconds % 60,
    });
    payload
}

/// Validate that `url` points strictly to `https://howlongtobeat.com/games/<file>` with an image extension GDI+ decodes.
pub fn validate_cover_url(url: &str) -> Option<String> {
    let prefix = "https://howlongtobeat.com/games/";
    let file = url.strip_prefix(prefix)?;
    if file.is_empty() || file.len() > 200 {
        return None;
    }
    if file.contains("..")
        || file.bytes().any(|b| {
            matches!(b, b'/' | b'\\' | b'?' | b'#' | b'@' | b':')
                || b.is_ascii_whitespace()
                || b.is_ascii_control()
        })
    {
        return None;
    }
    let lower = file.to_ascii_lowercase();
    if lower.contains("%2e") || lower.contains("%2f") || lower.contains("%5c") {
        return None;
    }
    if !file
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'%' | b'(' | b')' | b'\'' | b'!'))
    {
        return None;
    }
    if ![".jpg", ".jpeg", ".png", ".gif", ".bmp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
    {
        return None;
    }
    Some(url.to_owned())
}

/// Return the `/games/<file>` path component if `url` passes strict validation.
pub fn cover_path(url: &str) -> Option<&str> {
    validate_cover_url(url)?;
    url.strip_prefix(SITE)
}

/// Normalize a JSON image field (bare filename, `/games/<file>`, or full URL) into a validated cover URL.
pub fn cover_url_from_field(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        validate_cover_url(trimmed)
    } else if trimmed.starts_with("/games/") {
        validate_cover_url(&format!("{SITE}{trimmed}"))
    } else {
        validate_cover_url(&format!("{SITE}/games/{trimmed}"))
    }
}

/// Extract a validated HLTB cover image URL from an HLTB HTML page (`__NEXT_DATA__` or `og:image`).
pub fn extract_cover_url(html: &str) -> Option<String> {
    if let Some(source) = html
        .split_once("id=\"__NEXT_DATA__\"")
        .and_then(|(_, rest)| rest.split_once('>'))
        .and_then(|(_, rest)| rest.split_once("</script>"))
        .map(|(source, _)| source)
    {
        if let Ok(page) = serde_json::from_str::<Value>(source) {
            for pointer in [
                "/props/pageProps/editData/game_image",
                "/props/pageProps/editData/gameImage",
                "/props/pageProps/editData/image",
                "/props/pageProps/gameData/game_image",
                "/props/pageProps/gameData/gameImage",
                "/props/pageProps/game/data/game/0/game_image",
            ] {
                if let Some(candidate) = page.pointer(pointer).and_then(Value::as_str) {
                    if let Some(url) = cover_url_from_field(candidate) {
                        return Some(url);
                    }
                }
            }
        }
    }
    extract_og_image(html)
}

fn extract_og_image(html: &str) -> Option<String> {
    let mut rest = html;
    while let Some((_, after_lt)) = rest.split_once("<meta") {
        let Some((attrs, tail)) = after_lt.split_once('>') else {
            break;
        };
        rest = tail;
        if attrs.contains("property=\"og:image\"") || attrs.contains("property='og:image'") {
            for marker in ["content=\"", "content='"] {
                if let Some((_, after_content)) = attrs.split_once(marker) {
                    let quote = marker.as_bytes()[marker.len() - 1] as char;
                    if let Some((value, _)) = after_content.split_once(quote) {
                        if let Some(url) = validate_cover_url(value.trim()) {
                            return Some(url);
                        }
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Value {
        let body = json!({
            "submissionId": 17, "gameId": 22, "userId": 3, "adminId": null,
            "general": {"progress": {"hours": "12", "minutes": null, "seconds": 0}},
            "review": {"score": 90, "notes": "example"}
        });
        json!({"log":{"entries":[{
            "request":{
                "method":"GET", "url":format!("{SITE}/submit/edit/17"),
                "headers":[{"name":"cookie","value":"hltb_alive=example; other=ignore"}]
            },"response":{"status":200,"content":{"text":html(body)}}
        }]}})
    }

    fn html(template: Value) -> String {
        let page = json!({"props":{"pageProps":{"editData":template}}});
        format!(r#"<script id="__NEXT_DATA__" type="application/json">{page}</script>"#)
    }

    #[test]
    fn sends_absolute_total_and_leaves_other_fields_intact() {
        let (link, cookie) = read_exchange(&fixture(), 5000).unwrap();
        assert_eq!(link.record_id, 17);
        assert_eq!(cookie, "hltb_alive=example");
        let fixture = fixture();
        let html = fixture["log"]["entries"][0]["response"]["content"]["text"].as_str().unwrap();
        let template = edit_data(html).unwrap();
        for _ in 0..2 {
            let live = read_edit_page(html, &link).unwrap();
            let body = request_body(live, link.target(2_405_000));
            assert_eq!(body["general"]["progress"], json!({"hours":12,"minutes":40,"seconds":0}));
            assert_eq!(body["review"], template["review"]);
        }
        assert_eq!(user_id(&json!({"data":[{"user_id":"3"}]})), Some(3));
    }

    #[test]
    fn sends_corrected_target_after_confirming_the_pending_value() {
        let (mut link, _) = read_exchange(&fixture(), 500_000).unwrap();
        let initial = link.confirmed_seconds;
        let pending = link.queue_sync(620_000).unwrap();
        assert_eq!(pending, initial + 120);
        assert!(link.needs_sync(500_000));
        assert_eq!(link.queue_sync(500_000), Some(pending));
        link.confirm_sync(pending);

        let corrected = link.queue_sync(440_000).unwrap();
        assert_eq!(corrected, initial - 60);
        let har = fixture();
        let page = har["log"]["entries"][0]["response"]["content"]["text"].as_str().unwrap();
        let body = request_body(read_edit_page(page, &link).unwrap(), corrected);
        assert_eq!(progress(&body), Some(corrected));
        link.confirm_sync(corrected);
        assert!(!link.needs_sync(440_000));
    }

    #[test]
    fn live_progress_rebases_local_target_and_clears_pending() {
        let (mut link, _) = read_exchange(&fixture(), 5000).unwrap();
        assert!(link.queue_sync(10_000).is_some());
        let live = html(json!({
            "submissionId": 17, "gameId": 22, "userId": 3, "adminId": null,
            "general": {"progress": {"hours": 13, "minutes": 1, "seconds": 2}}
        }));
        let seconds = progress(&read_edit_page(&live, &link).unwrap()).unwrap();
        assert_eq!(seconds, 46_862);
        // The 5 s queued but not on the server stay unsent on top of the live value.
        let mut unsent = link.clone();
        unsent.rebase(seconds, 10_000);
        assert_eq!(unsent.confirmed_seconds, seconds);
        assert_eq!(unsent.pending_seconds, None);
        assert_eq!(unsent.target(10_000), seconds + 5);
        assert_eq!(unsent.target(12_000), seconds + 7);

        // The pending value is what the server shows: nothing left to send.
        let pending = link.pending_seconds.unwrap();
        link.rebase(pending, 10_000);
        assert_eq!(link.target(10_000), pending);
        assert!(!link.needs_sync(10_000));

        // A 30 min correction made before the refresh survives it.
        let (mut cut, _) = read_exchange(&fixture(), 7_200_000).unwrap();
        let live = cut.confirmed_seconds;
        cut.rebase(live, 7_200_000 - 1_800_000);
        assert_eq!(cut.target(5_400_000), live - 1800);
        assert_eq!(cut.queue_sync(5_400_000), Some(live - 1800));
    }

    #[test]
    fn edit_page_rejects_a_different_account() {
        let (link, _) = read_exchange(&fixture(), 0).unwrap();
        let fixture = fixture();
        let mut record = edit_data(fixture["log"]["entries"][0]["response"]["content"]["text"].as_str().unwrap()).unwrap();
        record["userId"] = json!(5);
        assert!(read_edit_page(&html(record), &link).is_err());
    }

    #[test]
    fn webview_only_imports_howlongtobeat_session_cookies() {
        let cookies = json!({"cookies": [
            {"domain":"example.com","name":"hltb_alive","value":"foreign"},
            {"domain":".howlongtobeat.com","name":"analytics","value":"ignore"},
            {"domain":".howlongtobeat.com","name":"hltb_alive","value":"session"},
            {"domain":"howlongtobeat.com","name":"hltb_online","value":"other"},
        ]});
        assert_eq!(webview_cookie(&cookies.to_string()), Ok("hltb_alive=session; hltb_online=other".into()));
        assert!(webview_cookie(r#"{"cookies":[{"domain":"example.com","name":"hltb_alive","value":"foreign"}]}"#).is_err());
        assert_eq!(edit_id("https://howlongtobeat.com/submit/edit/17"), Some(17));
        assert!(edit_id("https://howlongtobeat.com.example.com/submit/edit/17").is_none());
    }

    #[test]
    fn restores_saved_auth_only_to_howlongtobeat() {
        let restored = restore_cookie_params("hltb_alive=token=a; hltb_online=yes; hltb_view_list=list; other=ignored").unwrap();
        let cookies = restored["cookies"].as_array().unwrap();
        assert_eq!(cookies.len(), 2);
        assert_eq!(cookies[0]["value"], "token=a");
        for cookie in cookies {
            assert_eq!(cookie["url"], "https://howlongtobeat.com/");
            assert_eq!(cookie["secure"], true);
            assert_eq!(cookie["httpOnly"], true);
        }
        assert!(restore_cookie_params("hltb_online=yes").is_err());
    }

    #[test]
    fn rejects_new_entries_and_wrong_site() {
        let mut entry = fixture();
        entry["log"]["entries"][0]["request"]["url"] = json!(format!("{SITE}/submit/22"));
        assert!(read_exchange(&entry, 0).is_err());
        let mut entry = fixture();
        entry["log"]["entries"][0]["request"]["url"] = json!("https://example.com/submit/edit/17");
        assert!(read_exchange(&entry, 0).is_err());
    }

    #[test]
    fn validates_only_exact_howlongtobeat_cover_urls() {
        assert_eq!(
            validate_cover_url("https://howlongtobeat.com/games/1097_Portal_2.jpg"),
            Some("https://howlongtobeat.com/games/1097_Portal_2.jpg".into())
        );
        assert_eq!(
            cover_path("https://howlongtobeat.com/games/Portal%202.png"),
            Some("/games/Portal%202.png")
        );
        assert!(validate_cover_url("https://howlongtobeat.com/games/Portal 2.png").is_none());
        assert_eq!(
            cover_path("https://howlongtobeat.com/games/Portal_2.png"),
            Some("/games/Portal_2.png")
        );
        assert!(validate_cover_url("http://howlongtobeat.com/games/1097.jpg").is_none());
        assert!(validate_cover_url("https://howlongtobeat.com.evil.com/games/1097.jpg").is_none());
        assert!(validate_cover_url("https://example.com/games/1097.jpg").is_none());
        assert!(validate_cover_url("https://howlongtobeat.com:443/games/1097.jpg").is_none());
        assert!(validate_cover_url("https://howlongtobeat.com/games/user@evil.jpg").is_none());
        assert!(validate_cover_url("https://howlongtobeat.com/games/../secret.png").is_none());
        assert!(validate_cover_url("https://howlongtobeat.com/games/%2e%2e/secret.png").is_none());
        assert!(validate_cover_url("https://howlongtobeat.com/games/sub/1097.jpg").is_none());
        assert!(validate_cover_url("https://howlongtobeat.com/games/1097.jpg?x=1").is_none());
        assert!(validate_cover_url("https://howlongtobeat.com/games/1097.webp").is_none());
        assert!(validate_cover_url("https://howlongtobeat.com/games/1097.svg").is_none());
    }

    #[test]
    fn extracts_cover_url_from_next_data_and_og_image() {
        assert_eq!(
            cover_url_from_field("1097_Portal_2.jpg").as_deref(),
            Some("https://howlongtobeat.com/games/1097_Portal_2.jpg")
        );
        assert_eq!(
            cover_url_from_field("/games/1097_Portal_2.png").as_deref(),
            Some("https://howlongtobeat.com/games/1097_Portal_2.png")
        );
        assert!(cover_url_from_field("https://evil.example/games/1097.jpg").is_none());

        let edit_html = html(json!({
            "submissionId": 17, "gameId": 22, "userId": 3, "adminId": null,
            "game_image": "22_Game.jpg",
            "general": {"progress": {"hours": 1, "minutes": 0, "seconds": 0}}
        }));
        let (link, _) = new_link(&edit_html, 17, 0).unwrap();
        assert_eq!(
            link.cover_image.as_deref(),
            Some("https://howlongtobeat.com/games/22_Game.jpg")
        );

        let game_page = r#"<script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"game":{"data":{"game":[{"game_image":"99_Test.png"}]}}}}}</script>"#;
        assert_eq!(
            extract_cover_url(game_page).as_deref(),
            Some("https://howlongtobeat.com/games/99_Test.png")
        );

        let og_good = r#"<head><meta property="og:image" content="https://howlongtobeat.com/games/42_Og.jpeg"></head>"#;
        assert_eq!(
            extract_cover_url(og_good).as_deref(),
            Some("https://howlongtobeat.com/games/42_Og.jpeg")
        );

        let og_bad = r#"<head><meta property="og:image" content="https://cdn.other.com/games/42_Og.jpeg"></head>"#;
        assert!(extract_cover_url(og_bad).is_none());
    }
}
