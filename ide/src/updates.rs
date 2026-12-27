use super::*;

impl Ide {
    pub(crate) fn check_update(&mut self, manual: bool, cx: &mut Cx) {
        if self.package_command.is_some() {
            if manual {
                self.status =
                    "Package verified. Use Copy install command to install, then reopen Ember."
                        .into();
                cx.notify();
            }
            return;
        }
        if self.updated {
            if manual {
                self.status = "Update installed. Save and reopen Ember to finish.".into();
                cx.notify();
            }
            return;
        }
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
                if ide.installing || ide.updated || ide.package_command.is_some() {
                    return;
                }
                match result {
                    Ok(Some(update)) => {
                        ide.status = format!("Ember {} is available", update.version);
                        ide.update = Some(update);
                    }
                    Ok(None) if manual => {
                        ide.status = format!("Ember {} is up to date", env!("CARGO_PKG_VERSION"))
                    }
                    Err(error) if manual => ide.error(error),
                    _ => return,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn install_update(&mut self, cx: &mut Cx) {
        let Some(update) = self.update.take() else {
            return;
        };
        self.installing = true;
        self.status = format!("Downloading and verifying Ember {}…", update.version);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (update, result) = cx
                .background_executor()
                .spawn(async move {
                    let result = update.install();
                    (update, result)
                })
                .await;
            let _ = this.update(cx, |ide, cx| {
                ide.installing = false;
                match result {
                    #[cfg(target_os = "linux")]
                    Ok(update::Installed::SystemPackage(command)) => {
                        ide.panel = Panel::Output;
                        ide.log(format!("Verified Ember {}. Run this command in a terminal, then reopen Ember.\n{command}",update.version));
                        ide.package_command = Some(command);
                    }
                    Ok(update::Installed::Reopen) => {
                        ide.updated = true;
                        // Never force a restart with unsaved local or shared files.
                        ide.log(format!(
                            "Ember {} installed. Save your work and reopen Ember to finish.",
                            update.version
                        ));
                    }
                    Err(error) => {
                        ide.update = Some(update);
                        ide.error(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
