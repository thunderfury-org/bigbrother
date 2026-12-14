use std::sync::{Arc, RwLock};

use serde::Deserialize;
use serde_json::Value;

use super::{
    RequestError, RequestResult, http, map_probe_reqwest_error, map_probe_status_error,
    probe_http_client, sanitize_error_message,
};

const DEFAULT_REPLY_MESSAGE: &str = "感谢分享,太棒了！";

#[derive(Debug, Clone)]
struct Pan1Settings {
    base_url: String,
    cookie: String,
    reply_message: String,
}

impl Pan1Settings {
    fn new(base_url: &str, cookie: &str, reply_message: &str) -> Self {
        let reply_message = reply_message.trim();
        Self {
            base_url: base_url.trim().trim_end_matches('/').to_owned(),
            cookie: cookie.trim().to_owned(),
            reply_message: if reply_message.is_empty() {
                DEFAULT_REPLY_MESSAGE.to_owned()
            } else {
                reply_message.to_owned()
            },
        }
    }

    fn headers(&self) -> Vec<(&str, &str)> {
        let mut headers = Vec::new();
        if !self.cookie.is_empty() {
            headers.push(("cookie", self.cookie.as_str()));
        }
        headers
    }
}

#[derive(Debug, Clone)]
pub struct Client {
    settings: Arc<RwLock<Pan1Settings>>,
}

impl Client {
    pub fn new(base_url: &str, cookie: &str, reply_message: &str) -> Self {
        Self {
            settings: Arc::new(RwLock::new(Pan1Settings::new(
                base_url,
                cookie,
                reply_message,
            ))),
        }
    }

    pub fn update(&self, base_url: &str, cookie: &str, reply_message: &str) {
        let next = Pan1Settings::new(base_url, cookie, reply_message);
        let mut guard = self
            .settings
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = next;
    }

    pub fn snapshot(&self) -> Self {
        Self {
            settings: Arc::new(RwLock::new(self.settings_snapshot())),
        }
    }

    fn settings_snapshot(&self) -> Pan1Settings {
        self.settings
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn base_url(&self) -> String {
        self.settings_snapshot().base_url
    }

    pub fn has_cookie(&self) -> bool {
        !self.settings_snapshot().cookie.is_empty()
    }

    pub fn redact_sensitive(&self, text: &str) -> String {
        let settings = self.settings_snapshot();
        sanitize_error_message(text, &[settings.cookie.as_str()])
    }

    pub async fn probe_homepage_html(&self) -> RequestResult<String> {
        let settings = self.settings_snapshot();
        if settings.base_url.is_empty() {
            return Err(RequestError::BadRequest(
                "pan1 base_url is not configured".to_owned(),
            ));
        }
        if settings.cookie.is_empty() {
            return Err(RequestError::BadRequest(
                "pan1 cookie is not configured".to_owned(),
            ));
        }

        let url = format!("{}/", settings.base_url);
        let secrets = [settings.cookie.as_str()];
        let response = probe_http_client()
            .get(&url)
            .header("user-agent", http::UA_VALUE)
            .header("accept", "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8")
            .header("cookie", settings.cookie.as_str())
            .send()
            .await
            .map_err(|err| map_probe_reqwest_error(err, &secrets))?;

        let status = response.status();
        let final_url = response.url().to_string();
        let body = response
            .text()
            .await
            .map_err(|err| map_probe_reqwest_error(err, &secrets))?;

        if status.is_success() {
            Ok(body)
        } else {
            Err(map_probe_status_error(status, &final_url, &body, &secrets))
        }
    }

    pub async fn get_html(&self, url: &str) -> RequestResult<String> {
        let settings = self.settings_snapshot();
        http::get_text(url, Some(settings.headers())).await
    }

    pub async fn reply(&self, tid: i64) -> RequestResult<()> {
        let settings = self.settings_snapshot();
        if settings.cookie.is_empty() {
            return Err(RequestError::Unauthorized);
        }
        let url = format!("{}/?post-create-{tid}-1.htm", settings.base_url);
        let referer = format!("{}/?thread-{tid}.htm", settings.base_url);
        let mut headers = settings.headers();
        headers.push(("x-requested-with", "XMLHttpRequest"));
        headers.push(("referer", referer.as_str()));
        headers.push(("origin", settings.base_url.as_str()));
        let body = http::post_form(
            url,
            &[
                ("doctype", "1"),
                ("return_html", "1"),
                ("quotepid", "0"),
                ("message", settings.reply_message.as_str()),
            ],
            Some(headers),
        )
        .await?;
        parse_xn_response(&body)
    }
}

fn parse_xn_response(body: &str) -> RequestResult<()> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err(RequestError::Other("empty pan1 reply response".into()));
    }
    let value: XnResponse =
        serde_json::from_str(trimmed).map_err(|_| RequestError::Unauthorized)?;
    if value.is_success() {
        Ok(())
    } else {
        Err(RequestError::BadRequest(value.message_text()))
    }
}

#[derive(Debug, Deserialize)]
struct XnResponse {
    code: Value,
    #[serde(default)]
    message: Value,
}

impl XnResponse {
    fn is_success(&self) -> bool {
        match &self.code {
            Value::Number(n) => n.as_i64() == Some(0),
            Value::String(s) => s == "0",
            _ => false,
        }
    }

    fn message_text(&self) -> String {
        match &self.message {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path},
    };

    #[tokio::test]
    async fn reply_posts_form_with_cookie() {
        let mock_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/"))
            .and(header("cookie", "bbs_sid=abc"))
            .and(header("x-requested-with", "XMLHttpRequest"))
            .respond_with(
                ResponseTemplate::new(200).set_body_string(r#"{"code":0,"message":"ok"}"#),
            )
            .mount(&mock_server)
            .await;

        let client = Client::new(&mock_server.uri(), "bbs_sid=abc", "");
        client.reply(50570).await.unwrap();
    }

    #[tokio::test]
    async fn reply_without_cookie_is_unauthorized() {
        let client = Client::new("https://123panfx.com", "", "");
        let err = client.reply(1).await.unwrap_err();
        assert!(matches!(err, RequestError::Unauthorized));
    }

    #[test]
    fn parse_xn_response_accepts_zero() {
        parse_xn_response(r#"{"code":0,"message":"ok"}"#).unwrap();
        parse_xn_response(r#"{"code":"0","message":"ok"}"#).unwrap();
        assert!(parse_xn_response(r#"{"code":-1,"message":"need login"}"#).is_err());
    }

    #[tokio::test]
    async fn update_switches_settings_and_snapshot_remains_isolated() {
        use wiremock::matchers::{body_string_contains, query_param};

        let server_v1 = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/"))
            .and(header("cookie", "sid=v1"))
            .respond_with(ResponseTemplate::new(200).set_body_string("html-v1"))
            .expect(2)
            .mount(&server_v1)
            .await;
        Mock::given(method("POST"))
            .and(path("/"))
            .and(query_param("post-create-10-1.htm", ""))
            .and(header("cookie", "sid=v1"))
            .and(body_string_contains("msg-v1"))
            .respond_with(
                ResponseTemplate::new(200).set_body_string(r#"{"code":0,"message":"ok"}"#),
            )
            .expect(1)
            .mount(&server_v1)
            .await;

        let server_v2 = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/"))
            .and(header("cookie", "sid=v2"))
            .respond_with(ResponseTemplate::new(200).set_body_string("html-v2"))
            .expect(1)
            .mount(&server_v2)
            .await;
        Mock::given(method("POST"))
            .and(path("/"))
            .and(query_param("post-create-20-1.htm", ""))
            .and(header("cookie", "sid=v2"))
            .and(body_string_contains(
                "message=%E6%84%9F%E8%B0%A2%E5%88%86%E4%BA%AB",
            ))
            .respond_with(
                ResponseTemplate::new(200).set_body_string(r#"{"code":0,"message":"ok"}"#),
            )
            .expect(1)
            .mount(&server_v2)
            .await;

        let client = Client::new(&server_v1.uri(), "sid=v1", "msg-v1");
        let snapshot = client.snapshot();

        assert_eq!(client.base_url(), server_v1.uri());
        assert!(client.has_cookie());
        assert_eq!(
            client
                .get_html(&format!("{}/", server_v1.uri()))
                .await
                .unwrap(),
            "html-v1"
        );

        // Update original handle (with empty reply_message -> falls back to default)
        client.update(&format!("{}/", server_v2.uri()), "  sid=v2  ", "   ");
        assert_eq!(client.base_url(), server_v2.uri());
        assert!(client.has_cookie());
        assert_eq!(
            client
                .get_html(&format!("{}/", server_v2.uri()))
                .await
                .unwrap(),
            "html-v2"
        );
        client.reply(20).await.unwrap();

        // Snapshot remains isolated on v1
        assert_eq!(snapshot.base_url(), server_v1.uri());
        assert_eq!(
            snapshot
                .get_html(&format!("{}/", server_v1.uri()))
                .await
                .unwrap(),
            "html-v1"
        );
        snapshot.reply(10).await.unwrap();
    }
}
