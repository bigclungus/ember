# Ember IDE changelog

## 0.1.5

- Moved Chat into a resizable right sidebar. Close it to restore the previous CPU inspector layout.
- Made Ctrl+I or Command+I toggle Chat without changing the bottom panel.
- Made Pocket ID sign-in the primary action and moved custom relay setup behind the settings gear.
- Added a searchable model dropdown next to the composer. Custom model IDs added in settings join the same list.
- Added a reasoning effort dropdown next to the model.
- Removed model counts and relay URLs from the conversation.
- Replaced the context selector with workspace context for every request, including when no editor is open.
- Included bounded excerpts from multiple files, with priority for the active file, plus build diagnostics.
- Added a preview of the workspace excerpts that will be sent.
- Added editable starter questions and separate Ask and Agent controls.
- Added selectable Markdown and styled conversation turns with copy actions for replies and code.
- Adapted the proposed-edit review to the sidebar with explicit discard and apply actions.
- Matched the web client’s JSON content type for relay requests.
- Clarified how to reconnect when Pocket ID rejects a session.
- Added tests for resizing Chat, restoring the inspector, model and reasoning choices, workspace excerpts and relay requests.

## 0.1.4

- Fixed macOS updates rejecting signed apps. If you see “Application signature mismatch”, quit Ember and replace Ember.app once with the [new Mac build](https://github.com/bigclungus/ember/releases/download/ide-v0.1.4/Ember-macos-arm64.zip).
- Fixed native sharing getting stuck on “Reconnecting” so web and desktop users can edit together.
- Added specific messages for expired invitations, relay errors and connection retries.
- The sharing indicator now turns green only when connected.
- **Copy invite link** now appears once the relay confirms the session.
- Added **Outline** for jumping to symbols in the active file.
- Pinned **Outline** and **Dependencies** to the bottom of the sidebar. Both start collapsed and expand independently.
- Updated the desktop README screenshot to show the new sidebar.
- Added a shortcut in Dependencies to create or open ember.toml.
- Outline follows unsaved edits and indexes extension methods without rebuilding the other open tabs.
- Removed the toolbar Save button. **⌘S** and **Ctrl+S** still save the active file.
- Added space between the Ember logo and the macOS window controls.
- Added a release check that installs a signed Mac update and rejects tampered resources or a mismatched bundle ID, signing team or version.
- Added a regression test for the JSON header required by the sharing relay.
- Added an opt-in test for two-way edits and participant presence between the native and web clients.
- Replaced repeated installation instructions in release notes with a change list and component versions.
- Added a [one-line Linux installer](https://github.com/bigclungus/ember/blob/ide-v0.1.4/ide/LINUX.md#install-or-update-in-one-command) with checksum verification, pacman on Arch and per-user installation elsewhere.
