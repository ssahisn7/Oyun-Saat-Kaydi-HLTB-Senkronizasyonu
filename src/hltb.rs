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
    Ok((Link {
        record_id: expected_id,
        user_id,
        game_id,
        base_seconds,
        local_at_link_ms: played_ms,
        confirmed_seconds: base_seconds,
        pending_seconds: None,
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

#[cfg(any(windows, test, feature = "check-win"))]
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

#[cfg(any(windows, test, feature = "check-win"))]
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
}
