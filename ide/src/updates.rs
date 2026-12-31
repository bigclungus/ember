use super::*;
use update::handoff::{Pending, Resume};

impl Ide {
    pub(crate) fn copy_install_command(&mut self, cx: &mut Cx) {
        if let Some(command) = &self.package_command {
            cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
            self.status = "Copied. Review the command in your terminal before running it.".into();
        }
    }

    pub(crate) fn check_update(&mut self, manual: bool, cx: &mut Cx) {
        if self.installing {
            return;
        }
        if manual {
            self.status = "Checking GitHub releases…".into();
            cx.notify();
        }
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { update::check() })
                .await;
            let _ = this.update(cx, |ide, cx| {
                if ide.installing {
                    return;
                }
                match result {
                    Ok(Some(update)) => {
                        ide.status = format!("Ember {} is available", update.version);
                        ide.update = Some(update);
                    }
                    Ok(None) if manual => {
                        ide.status = format!("Ember {} is up to date", env!("CARGO_PKG_VERSION"));
                        if ide.rtl_active {
                            ide.rtl_message = Some(ide.status.clone());
                        }
                    }
                    Err(error) if manual => ide.error(error),
                    _ => return,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn update_resume(&self) -> Result<Resume> {
        ensure!(
            self.session.is_none(),
            "End the shared session before updating Ember."
        );
        ensure!(
            !self.project.guest,
            "Fork this temporary workspace before updating Ember."
        );
        Ok(match &self.project.root {
            Some(root) => Resume::Folder(root.clone()),
            None => Resume::Workspace(self.project.name.clone()),
        })
    }

    pub(crate) fn install_update(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.installing {
            return;
        }
        let Some(update) = self.update.as_ref() else {
            return;
        };
        if let Err(e) = self.update_resume() {
            self.error(e);
            cx.notify();
            return;
        }
        let mut message = String::from(
            "Save all files, download and verify the update, then close and reopen this workspace. Running programs will stop.",
        );
        if update.system_package() {
            message.push_str(
                " Your system will ask for administrator approval to install the package.",
            );
        }
        let answer = w.prompt(
            PromptLevel::Info,
            &format!("Update Ember to {}?", update.version),
            Some(&message),
            &["Cancel", "Save, update and restart"],
            cx,
        );
        let update = self.update.take().unwrap();
        self.installing = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let confirmed = answer.await == Ok(1);
            let start = this.update(cx, |s, cx| {
                let ready = confirmed
                    && match s
                        .switchable_rtl(cx)
                        .and_then(|_| s.update_resume())
                        .and_then(|_| s.save_all())
                    {
                        Ok(()) => true,
                        Err(e) => {
                            s.error(e);
                            false
                        }
                    };
                if ready {
                    s.status = format!("Downloading and verifying Ember {}…", update.version);
                } else {
                    s.installing = false;
                    s.update = Some(update.clone());
                }
                cx.notify();
                ready
            });
            if !matches!(start, Ok(true)) {
                return;
            }
            let version = update.version.clone();
            let pending = cx
                .background_executor()
                .spawn(async move { Pending::start(&version) })
                .await;
            let _ = this.update(cx, |s, cx| {
                // Edits can arrive while the download runs. Only close after
                // checking again, without silently saving any new local edits.
                let result = pending.and_then(|p| {
                    let resume = s.update_resume()?;
                    s.switchable(cx)?;
                    p.commit(&resume)
                });
                match result {
                    Ok(pipe) => {
                        // Keep the non-inheritable pipe open until this process exits.
                        // The helper cannot replace the binary during shutdown.
                        static EXIT_GUARD: std::sync::OnceLock<std::process::ChildStdin> =
                            std::sync::OnceLock::new();
                        let _ = EXIT_GUARD.set(pipe);
                        s.installing = false;
                        s.confirm_close = true;
                        s.flush_history();
                        cx.quit();
                    }
                    Err(e) => {
                        s.installing = false;
                        s.update = Some(update);
                        s.error(e);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}
