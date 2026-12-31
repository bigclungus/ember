//! Browser OIDC with PKCE. Use the configured authorization server only,
//! redeem the code on the desktop and keep the lab session in memory.
use super::client::{self, Client, DEFAULT_URL};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, io::ErrorKind, path::Path};
use url::Url;

const TOKEN_ENDPOINT: &str = "https://auth.jxh.io/api/oidc/token";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    url: String,
    // Optional backwards compatibility for a private, standalone USB host.
    token: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            url: DEFAULT_URL.into(),
            token: None,
        }
    }
}

impl Settings {
    // A standalone board profile belongs to Lab alone. Never let it
    // change the endpoint used by the main IDE account.
    pub(super) fn profile() -> Result<Option<Self>> {
        let Some(home) = std::env::home_dir().filter(|p| p.is_absolute()) else {
            return Ok(None);
        };
        let config = settings(&home.join(".config/ember/lab.json"))?;
        let custom = config.token.is_some() || client::base(&config.url)? != DEFAULT_URL;
        Ok(custom.then_some(config))
    }
}

fn settings(path: &Path) -> Result<Settings> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Settings::default()),
        Ok(m) if m.is_file() => {}
        _ => bail!("Check ~/.config/ember/lab.json. Expected a regular file."),
    }
    serde_json::from_slice(&client::read_bytes(path, 16 * 1024)?)
        .context("Check ~/.config/ember/lab.json. Expected a lab URL override.")
}

fn secret() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("System randomness unavailable"))?;
    Ok(hex::encode(bytes))
}

pub(super) enum Start {
    Private(Client),
    Browser(Login, String),
}

pub(super) struct Login {
    http: ureq::Agent,
    base: String,
    state: String,
    verifier: String,
    client_id: String,
}

#[derive(Deserialize)]
struct Authorization {
    url: String,
}
#[derive(Deserialize)]
struct Exchange {
    code: String,
    client_id: String,
}
#[derive(Deserialize)]
struct Identity {
    id_token: String,
}
#[derive(Deserialize)]
struct Session {
    token: String,
    expires: Option<u64>,
}

impl Login {
    pub fn start(private: bool) -> Result<Start> {
        let config = if private {
            Settings::profile()?.context("Private Lab profile removed. Reopen the workspace.")?
        } else {
            Settings::default()
        };
        Self::begin(config)
    }

    fn begin(config: Settings) -> Result<Start> {
        let base = client::base(&config.url)?;
        if let Some(token) = config.token {
            return Ok(Start::Private(Client::new(&base, &token)?));
        }
        let mut login = Self {
            http: client::http(12),
            base,
            state: secret()?,
            verifier: secret()?,
            client_id: String::new(),
        };
        let response = login
            .http
            .post(format!("{}/login", login.base))
            .content_type("application/json")
            .send_json(json!({"state":login.state,"challenge":login.challenge()}))
            .context("Cannot reach Ember Lab")?;
        ensure!(
            response.status().as_u16() == 200,
            "Sign-in is unavailable (HTTP {}).",
            response.status().as_u16()
        );
        let reply: Authorization = response
            .into_body()
            .with_config()
            .limit(16384)
            .read_json()
            .context("Invalid lab sign-in response")?;
        login.client_id = login.validate_url(&reply.url)?;
        Ok(Start::Browser(login, reply.url))
    }

    fn challenge(&self) -> String {
        URL_SAFE_NO_PAD.encode(Sha256::digest(self.verifier.as_bytes()))
    }

    fn validate_url(&self, raw: &str) -> Result<String> {
        let url = Url::parse(raw)?;
        ensure!(
            url.scheme() == "https"
                && url.host_str() == Some("auth.jxh.io")
                && url.port().is_none()
                && url.username().is_empty()
                && url.password().is_none()
                && url.path() == "/authorize"
                && url.fragment().is_none()
                && url.as_str() == raw,
            "Unexpected sign-in provider"
        );
        let param = |name: &str| -> Result<String> {
            let mut values = url.query_pairs().filter(|(k, _)| k == name);
            let (_, value) = values.next().context("Incomplete sign-in request")?;
            ensure!(
                values.next().is_none() && !value.is_empty(),
                "Ambiguous sign-in request"
            );
            Ok(value.into_owned())
        };
        ensure!(
            param("response_type")? == "code"
                && param("state")? == self.state
                && param("code_challenge_method")? == "S256"
                && param("code_challenge")? == self.challenge()
                && param("redirect_uri")? == format!("{}/callback", self.base),
            "Lab sign-in request changed. Try again."
        );
        param("client_id")
    }

    pub fn poll(&self) -> Result<Option<Client>> {
        self.exchange(TOKEN_ENDPOINT)
    }

    fn exchange(&self, token_endpoint: &str) -> Result<Option<Client>> {
        let reply = self
            .http
            .post(format!("{}/exchange", self.base))
            .content_type("application/json")
            .send_json(json!({"state":self.state,"verifier":self.verifier}))
            .context("Cannot reach Ember Lab during sign-in")?;
        match reply.status().as_u16() {
            202 => return Ok(None),
            200 => {}
            _ => bail!("Lab sign-in expired or was declined. Try again."),
        }
        let grant: Exchange = reply
            .into_body()
            .with_config()
            .limit(16384)
            .read_json()
            .context("Invalid lab sign-in response")?;
        ensure!(
            grant.client_id == self.client_id && !grant.code.is_empty(),
            "Invalid client or missing code"
        );
        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "authorization_code")
            .append_pair("code", &grant.code)
            .append_pair("code_verifier", &self.verifier)
            .append_pair("redirect_uri", &format!("{}/callback", self.base))
            .append_pair("client_id", &self.client_id)
            .finish();
        let reply = self
            .http
            .post(token_endpoint)
            .content_type("application/x-www-form-urlencoded")
            .send(body.as_bytes())
            .context("Cannot reach the identity provider")?;
        ensure!(
            reply.status().as_u16() == 200,
            "The identity provider could not complete sign-in. Try again."
        );
        let identity: Identity = reply
            .into_body()
            .with_config()
            .limit(65536)
            .read_json()
            .context("Invalid identity response")?;
        ensure!(!identity.id_token.is_empty(), "Missing identity response");
        let reply = self
            .http
            .post(format!("{}/session", self.base))
            .content_type("application/json")
            .send_json(
                json!({"state":self.state,"verifier":self.verifier,"id_token":identity.id_token}),
            )
            .context("Cannot open an Ember Lab session")?;
        match reply.status().as_u16() {
            200 => {}
            403 => bail!("This account doesn’t have access to Ember Lab."),
            _ => bail!("Couldn’t open a lab session. Sign in again."),
        }
        let session: Session = reply
            .into_body()
            .with_config()
            .limit(4096)
            .read_json()
            .context("Invalid lab session response")?;
        Ok(Some(Client::signed_in(
            &self.base,
            &session.token,
            session.expires,
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_exchange_consumes_code_once_and_signs_out() -> Result<()> {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        let server = TcpListener::bind("127.0.0.1:0")?;
        let base = format!("http://{}", server.local_addr()?);
        let redirect = format!("{base}/callback");
        // Check each request on a closed loop. No credentials, external
        // identity provider, or USB devices are needed for this fixture.
        let fixture = std::thread::spawn(move || {
            let mut state = String::new();
            let mut challenge = String::new();
            for step in 0..7 {
                let (mut socket, _) = server.accept().unwrap();
                socket
                    .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&socket);
                let mut headers = String::new();
                while reader.read_line(&mut headers).unwrap() > 0 && !headers.ends_with("\r\n\r\n")
                {
                }
                let lower = headers.to_ascii_lowercase();
                let n = lower
                    .lines()
                    .find_map(|s| s.strip_prefix("content-length:"))
                    .map_or(0, |v| v.trim().parse::<usize>().unwrap());
                let mut body = vec![0; n];
                reader.read_exact(&mut body).unwrap();
                let payload = || serde_json::from_slice::<serde_json::Value>(&body).unwrap();
                let (status, out) = match step {
                    0 => {
                        assert!(headers.starts_with("POST /login "));
                        let args = payload();
                        assert!(args.get("verifier").is_none());
                        state = args["state"].as_str().unwrap().into();
                        challenge = args["challenge"].as_str().unwrap().into();
                        let mut auth = Url::parse("https://auth.jxh.io/authorize").unwrap();
                        auth.query_pairs_mut()
                            .append_pair("client_id", "desktop")
                            .append_pair("state", &state)
                            .append_pair("response_type", "code")
                            .append_pair("redirect_uri", &redirect)
                            .append_pair("code_challenge_method", "S256")
                            .append_pair("code_challenge", &challenge);
                        (200, json!({"url":auth.as_str()}))
                    }
                    1 | 2 => {
                        assert!(headers.starts_with("POST /exchange "));
                        let args = payload();
                        assert_eq!(args["state"], state);
                        assert_eq!(
                            URL_SAFE_NO_PAD.encode(Sha256::digest(
                                args["verifier"].as_str().unwrap().as_bytes()
                            )),
                            challenge
                        );
                        if step == 1 {
                            (202, json!({}))
                        } else {
                            (200, json!({"code":"one+use","client_id":"desktop"}))
                        }
                    }
                    3 => {
                        assert!(headers.starts_with("POST /token "));
                        let args: std::collections::HashMap<_, _> =
                            url::form_urlencoded::parse(&body).collect();
                        assert_eq!(args["grant_type"], "authorization_code");
                        assert_eq!(args["redirect_uri"], redirect.as_str());
                        assert_eq!(args["client_id"], "desktop");
                        assert_eq!(args["code"], "one+use");
                        assert_eq!(
                            URL_SAFE_NO_PAD
                                .encode(Sha256::digest(args["code_verifier"].as_bytes())),
                            challenge
                        );
                        (
                            200,
                            json!({"id_token":"example.identity","access_token":"ignored"}),
                        )
                    }
                    4 => {
                        assert!(headers.starts_with("POST /session "));
                        let args = payload();
                        assert_eq!(args["id_token"], "example.identity");
                        assert!(args.get("access_token").is_none());
                        assert_eq!(args["state"], state);
                        (200, json!({"token":"d".repeat(64)}))
                    }
                    _ => {
                        assert!(
                            lower.contains(&format!("authorization: bearer {}", "d".repeat(64)))
                        );
                        if step == 5 {
                            assert!(headers.starts_with("POST /logout "));
                            (200, json!({}))
                        } else {
                            assert!(headers.starts_with("GET /state?after=0 "));
                            (401, json!({}))
                        }
                    }
                };
                let out = out.to_string();
                write!(socket, "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}", out.len(),out).unwrap();
            }
        });
        let Start::Browser(login, _) = Login::begin(Settings {
            url: base.clone(),
            token: None,
        })?
        else {
            panic!("expected a browser sign-in")
        };
        let endpoint = format!("{base}/token");
        assert!(login.exchange(&endpoint)?.is_none());
        let signed = login.exchange(&endpoint)?.unwrap();
        signed.logout()?;
        assert!(signed.poll(0).is_err_and(|e| e.is::<client::Expired>()));
        fixture.join().unwrap();
        Ok(())
    }

    #[test]
    fn uses_host_settings_only_and_defaults_to_shared_lab() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("lab.json");
        let initial = settings(&path)?;
        assert_eq!(initial.url, "https://apps.clung.us/ember-lab");
        assert!(initial.token.is_none());
        fs::write(&path, r#"{"url":"https://example.org/lab"}"#)?;
        assert_eq!(settings(&path)?.url, "https://example.org/lab");
        fs::write(&path, r#"{"url":"https://example.org/lab","issuer":"bad"}"#)?;
        assert!(settings(&path).is_err());
        Ok(())
    }

    #[test]
    fn browser_link_bound_to_desktop_and_expected_issuer() -> Result<()> {
        let login = Login {
            http: client::http(1),
            base: DEFAULT_URL.into(),
            state: secret()?,
            verifier: secret()?,
            client_id: String::new(),
        };
        assert_ne!(login.state, login.verifier);
        assert_eq!(login.verifier.len(), 64);
        let valid = format!(
            "https://auth.jxh.io/authorize?response_type=code&state={}&code_challenge_method=S256&code_challenge={}&redirect_uri={}%2Fcallback&client_id=lab",
            login.state,
            login.challenge(),
            DEFAULT_URL
        );
        assert_eq!(login.validate_url(&valid)?, "lab");
        assert!(!valid.contains(&login.verifier));
        for bad in [
            valid.replace("auth.jxh.io", "auth.jxh.io.example.org"),
            valid.replace("https://", "http://"),
            valid.replace("authorize", "custom"),
            valid.replace("callback", "wrong"),
            valid.replace(&login.state, "invalid"),
            valid.replace("S256", "plain"),
            valid.replace(&login.challenge(), "changed"),
            format!("{valid}&client_id=other"),
        ] {
            assert!(login.validate_url(&bad).is_err());
        }
        Ok(())
    }
}
