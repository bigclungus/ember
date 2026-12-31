//! One IDE account lives above both tools. Workspaces own their editor and
//! board state, never the sign-in attempt or its lifetime.
use super::{
    client::{self, Client},
    login, *,
};

const KEYCHAIN_USER: &str = "Ember IDE";

enum KeychainChange {
    Save(Vec<u8>),
    Forget(Vec<u8>),
}

#[derive(Default)]
pub struct Account {
    client: Option<Arc<Client>>,
    version: u64,
    signing_in: bool,
    error: Option<String>,
    expiry: Option<Task<()>>,
    keychain: Option<Task<()>>,
    // A host override gets a separate account, used exclusively by Lab.
    private: bool,
}

impl Account {
    pub fn new(c: &mut Context<Self>) -> Self {
        let read = c.read_credentials(client::DEFAULT_URL);
        c.spawn(async move |view, c| {
            if let Ok(Some((user, bytes))) = read.await
                && user == KEYCHAIN_USER
            {
                let _ = view.update(c, |s, c| s.restore(bytes, c));
            }
        })
        .detach();
        c.on_app_quit(|s, _| {
            let pending = s.keychain.take();
            async move {
                if let Some(task) = pending {
                    task.await;
                }
            }
        })
        .detach();
        Self::default()
    }

    fn restore(&mut self, bytes: Vec<u8>, c: &mut Context<Self>) {
        // A slow unlock must never override a new sign-in or a sign-out.
        if self.version != 0 || self.private {
            return;
        }
        match Client::from_saved_session(&bytes) {
            Ok(client) => {
                self.version += 1;
                self.connect(client, c);
                c.notify();
            }
            Err(_) => self.update_keychain(KeychainChange::Forget(bytes), c),
        }
    }

    fn update_keychain(&mut self, change: KeychainChange, c: &mut Context<Self>) {
        if self.private {
            return;
        }
        // Serialize writes with sign-out, even if the keychain prompts for access.
        let previous = self.keychain.take();
        let version = self.version;
        self.keychain = Some(c.spawn(async move |view, c| {
            if let Some(task) = previous {
                task.await;
            }
            let (result, message) = match change {
                KeychainChange::Save(bytes) => (
                    c.update(|c| c.write_credentials(client::DEFAULT_URL, KEYCHAIN_USER, &bytes))
                        .await,
                    "Couldn’t save this session. Unlock your credential store and sign in again to stay signed in after restarting.",
                ),
                KeychainChange::Forget(bytes) => {
                    // Another IDE instance may already have signed in again.
                    let result = match c.update(|c| c.read_credentials(client::DEFAULT_URL)).await {
                        Ok(Some((user, stored))) if user == KEYCHAIN_USER && stored == bytes => {
                            c.update(|c| c.delete_credentials(client::DEFAULT_URL)).await
                        }
                        Ok(_) => Ok(()),
                        Err(e) => Err(e),
                    };
                    (result, "Couldn’t remove the saved session from your credential store.")
                }
            };
            if result.is_err() {
                let _ = view.update(c, |s, c| {
                    if s.version == version {
                        s.error = Some(message.into());
                        c.notify();
                    }
                });
            }
        }));
    }

    fn clear_session(&mut self, c: &mut Context<Self>) -> Option<Arc<Client>> {
        let client = self.client.take()?;
        if let Some(bytes) = client.saved_session() {
            self.update_keychain(KeychainChange::Forget(bytes), c);
        }
        Some(client)
    }

    pub(super) fn for_lab(shared: Entity<Self>, c: &mut Context<Latch>) -> Entity<Self> {
        match login::Settings::profile() {
            Ok(None) => shared,
            profile => c.new(|_| Self {
                private: true,
                error: profile.err().map(|e| e.to_string()),
                ..Self::default()
            }),
        }
    }

    pub(super) fn private(&self) -> bool {
        self.private
    }
    pub fn signing_in(&self) -> bool {
        self.signing_in
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(super) fn client(&self) -> Option<&Arc<Client>> {
        self.client.as_ref().filter(|v| !v.expired())
    }

    /// Only for the hosted Ember chat relay. Never forward a private Lab
    /// profile, a third-party bearer or a provider token.
    pub fn bearer(&self) -> Option<&str> {
        if self.private {
            return None;
        }
        self.client()?.shared_bearer()
    }

    pub fn sign_in(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.signing_in || self.client().is_some() {
            return;
        }
        self.version += 1;
        let version = self.version;
        self.expiry = None;
        self.client = None;
        self.signing_in = true;
        self.error = None;
        let private = self.private;
        c.notify();
        c.spawn_in(w, async move |view, c| {
            let result: anyhow::Result<Client> = async {
                let auth = c
                    .background_executor()
                    .spawn(async move { login::Login::start(private) })
                    .await?;
                let (flow, url) = match auth {
                    login::Start::Private(client) => return Ok(client),
                    login::Start::Browser(flow, url) => (Arc::new(flow), url),
                };
                let opened = c.update(|_, c| {
                    view.update(c, |s, c| {
                        if s.version != version {
                            return false;
                        }
                        c.open_url(&url);
                        true
                    })
                });
                anyhow::ensure!(matches!(opened, Ok(Ok(true))), "Sign-in cancelled");
                let deadline = Instant::now() + Duration::from_secs(300);
                loop {
                    c.background_executor().timer(Duration::from_secs(1)).await;
                    anyhow::ensure!(Instant::now() < deadline, "Sign-in expired. Try again.");
                    let active = c.update(|_, c| view.update(c, |s, _| s.version == version));
                    anyhow::ensure!(matches!(active, Ok(Ok(true))), "Sign-in cancelled");
                    let poll = flow.clone();
                    if let Some(client) = c
                        .background_executor()
                        .spawn(async move { poll.poll() })
                        .await?
                    {
                        return Ok(client);
                    }
                }
            }
            .await;
            // A reply can race Cancel or closing the IDE. Revoke a late
            // session instead of connecting it to a subsequent attempt.
            let mut result = Some(result);
            let _ = c.update(|_, c| {
                view.update(c, |s, c| {
                    if s.version != version {
                        return;
                    }
                    s.signing_in = false;
                    match result.take().unwrap() {
                        Ok(client) => {
                            if let Some(bytes) = client.saved_session() {
                                s.update_keychain(KeychainChange::Save(bytes), c);
                            }
                            s.connect(client, c);
                        }
                        Err(err) => s.error = Some(err.to_string()),
                    }
                    c.notify();
                })
            });
            if let Some(Ok(client)) = result {
                c.background_executor()
                    .spawn(async move {
                        let _ = client.logout();
                    })
                    .detach();
            }
        })
        .detach();
    }

    fn connect(&mut self, client: Client, c: &mut Context<Self>) {
        let version = self.version;
        self.expiry = client.remaining().map(|ttl| {
            c.spawn(async move |view, c| {
                c.background_executor().timer(ttl).await;
                let _ = view.update(c, |s, c| {
                    if s.version == version {
                        s.expire(c);
                    }
                });
            })
        });
        self.client = Some(Arc::new(client));
    }

    pub fn sign_out(&mut self, c: &mut Context<Self>) {
        self.version += 1;
        self.expiry = None;
        self.signing_in = false;
        self.error = None;
        if let Some(client) = self.clear_session(c) {
            let version = self.version;
            c.spawn(async move |view,c| {
                if c.background_executor().spawn(async move {client.logout()}).await.is_err() {
                    let _=view.update(c,|s,c| {
                        if s.version==version {
                            s.error=Some("Signed out locally. Could not reach the server to revoke the session.".into());
                            c.notify();
                        }
                    });
                }
            }).detach();
        }
        c.notify();
    }

    /// A 401 from an old connection must never sign out the next user.
    pub fn invalidate(&mut self, token: &str, c: &mut Context<Self>) {
        if self.bearer() == Some(token) {
            self.expire(c);
        }
    }

    pub(super) fn expire_client(&mut self, old: &Arc<Client>, c: &mut Context<Self>) {
        if self
            .client
            .as_ref()
            .is_some_and(|client| Arc::ptr_eq(client, old))
        {
            self.expire(c);
        }
    }

    fn expire(&mut self, c: &mut Context<Self>) {
        self.version += 1;
        self.clear_session(c);
        self.error = Some(client::Expired.to_string());
        c.notify();
    }
}

#[cfg(feature = "ui-tests")]
impl Account {
    pub fn set_test_session(&mut self, token: &str, c: &mut Context<Self>) {
        let end = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
            + 86_400_000;
        self.version += 1;
        self.error = None;
        self.signing_in = false;
        self.connect(
            Client::signed_in(client::DEFAULT_URL, token, Some(end)).unwrap(),
            c,
        );
        c.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Account, Client, client::DEFAULT_URL};
    use std::{
        sync::Arc,
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn saved_session_retains_its_absolute_expiration_and_only_accepts_hosted_sign_in() {
        let token = "a".repeat(64);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let end = Some(now + 60_000);
        let client = Client::signed_in(DEFAULT_URL, &token, end).unwrap();
        let saved = client.saved_session().unwrap();
        let restored = Client::from_saved_session(&saved).unwrap();
        assert_eq!(restored.shared_bearer(), Some(token.as_str()));
        assert!(restored.remaining().unwrap() <= Duration::from_secs(60));
        assert!(restored.saved_session().unwrap() == saved);
        for invalid in [
            serde_json::json!({"token":token,"expires":now - 1}),
            serde_json::json!({"token":token}),
            serde_json::json!({"token":"bad","expires":end}),
        ] {
            assert!(Client::from_saved_session(&serde_json::to_vec(&invalid).unwrap()).is_err());
        }
        assert!(
            Client::new(DEFAULT_URL, &token)
                .unwrap()
                .saved_session()
                .is_none()
        );
        assert!(
            Client::signed_in("https://example.org/lab", &token, end)
                .unwrap()
                .saved_session()
                .is_none()
        );
    }

    #[test]
    fn hosted_credential_never_comes_from_private_settings() {
        let token = "e".repeat(64);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let expires = Some(now + 86_400_000);
        let hosted = Client::signed_in(DEFAULT_URL, &token, expires).unwrap();
        let ttl = hosted.remaining().unwrap();
        assert!(ttl > Duration::from_secs(86_390) && ttl <= Duration::from_secs(86_400));
        assert_eq!(hosted.shared_bearer(), Some(token.as_str()));
        assert!(Client::signed_in(DEFAULT_URL, &token, None).is_err());
        assert!(Client::signed_in(DEFAULT_URL, &token, Some(now - 1)).is_err());
        let private = Account {
            private: true,
            client: Some(Arc::new(hosted)),
            ..Account::default()
        };
        assert!(private.bearer().is_none());
        assert!(
            Client::new(DEFAULT_URL, &token)
                .unwrap()
                .shared_bearer()
                .is_none()
        );
        assert!(
            Client::signed_in("https://example.com/lab", &token, expires)
                .unwrap()
                .shared_bearer()
                .is_none()
        );
    }
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn restoring_an_account_respects_sign_out_and_newer_sessions(cx: &mut gpui::TestAppContext) {
    let account = cx.new(Account::new);
    let token = "a".repeat(64);
    let newer = "b".repeat(64);
    let saved = cx.new(Account::new).update(cx, |s, c| {
        s.set_test_session(&token, c);
        s.client().unwrap().saved_session().unwrap()
    });
    account.update(cx, |s, c| {
        s.restore(saved.clone(), c);
        assert_eq!(s.bearer(), Some(token.as_str()));
        s.invalidate(&token, c);
        assert!(s.keychain.is_some());
        s.restore(saved.clone(), c);
        assert!(s.bearer().is_none());
        s.set_test_session(&newer, c);
        s.restore(saved.clone(), c);
        assert_eq!(s.bearer(), Some(newer.as_str()));
    });
    cx.new(Account::new).update(cx, |s, c| {
        s.sign_out(c);
        s.restore(saved, c);
        assert!(s.bearer().is_none());
    });
    cx.run_until_parked();
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn shared_account_changes_revoke_board_state(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let (view, cx) = cx.add_window_view(|w, c| Latch::new(Some(dir.path().to_owned()), w, c));
    let account = cx.read(|c| view.read(c).lab.account.clone());
    let first = "a".repeat(64);
    let second = "b".repeat(64);
    cx.update(|_, c| {
        account.update(c, |s, c| {
            s.private = false;
            s.set_test_session(&first, c);
        })
    });
    cx.run_until_parked();
    let old = cx.update(|_, c| {
        view.update(c, |s, _| {
            let client = s.lab.client.clone().unwrap();
            assert_eq!(client.shared_bearer(), Some(first.as_str()));
            s.lab.terminal.update(10, false, b"private console");
            s.lab.confirmation = Some(Command::Reset);
            client
        })
    });
    cx.update(|_, c| account.update(c, |s, c| s.set_test_session(&second, c)));
    cx.run_until_parked();
    cx.update(|_, c| {
        account.update(c, |s, c| {
            s.invalidate(&first, c);
            s.expire_client(&old, c);
            assert_eq!(s.bearer(), Some(second.as_str()));
        })
    });
    cx.update(|_, c| {
        view.update(c, |s, _| {
            assert_eq!(
                s.lab.client.as_ref().unwrap().shared_bearer(),
                Some(second.as_str())
            );
            assert!(s.lab.confirmation.is_none() && s.lab.terminal.bytes.is_empty());
            s.lab.pending = true;
            s.lab.programming = true;
        })
    });
    cx.update(|_, c| account.update(c, |s, c| s.invalidate(&second, c)));
    cx.run_until_parked();
    cx.read(|c| {
        let lab = &view.read(c).lab;
        assert!(lab.client.is_none() && lab.programming && lab.pending);
        assert!(account.read(c).error().is_some());
    });
    cx.update(|_, c| {
        account.update(c, |s, c| {
            // Cancel before the browser exchange finishes.
            s.signing_in = true;
            let attempt = s.version;
            s.sign_out(c);
            assert!(!s.signing_in() && s.version != attempt && s.error().is_none());
        })
    });
}
