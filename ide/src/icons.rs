//! Draw the web IDE's Codicons as paths. Core Text can fall back to a system
//! font for private-use characters even after the icon font was registered.
//! The static asset keys let GPUI cache rasterizations by icon and size.
use anyhow::{Result, ensure};
use gpui::{AssetSource, SharedString};
use std::{borrow::Cow, sync::Arc};

pub(crate) struct Assets;
#[cfg(not(target_family = "wasm"))]
use gpui_kit::assets::Assets as KitAssets;
// Embed the browser editor and find panel icons so the preview needs no external CDN.
#[cfg(target_family = "wasm")]
gpui_kit::assets::icon_assets!(
    KitAssets,
    [
        Asterisk,
        CaseSensitive,
        ChevronDown,
        ChevronLeft,
        ChevronRight,
        Close,
        Copy,
        Eye,
        EyeOff,
        File,
        Minus,
        Plus,
        Replace,
        WholeWord,
        Search,
        Check,
        ChevronUp
    ]
);

macro_rules! icons {
    ($($icon:literal),+ $(,)?) => {
        const NAMES:&[&str]=&[$($icon),+];
        fn path_for(name:&str)->Option<&'static str>{
            match name {
                $($icon=>Some(concat!("codicons/",$icon,".svg")),)+
                _=>None,
            }
        }
        fn bytes(path:&str)->Option<&'static [u8]>{
            match path {
                $(concat!("codicons/",$icon,".svg")=>Some(include_bytes!(concat!(
                    "../../node_modules/@vscode/codicons/src/icons/",$icon,".svg"
                ))),)+
                _=>None,
            }
        }
    };
}

icons!(
    "account",
    "add",
    "arrow-left",
    "arrow-right",
    "arrow-small-right",
    "arrow-swap",
    "arrow-up",
    "beaker",
    "book",
    "broadcast",
    "check",
    "checklist",
    "chevron-down",
    "chevron-left",
    "chevron-right",
    "chip",
    "circle-filled",
    "circuit-board",
    "clear-all",
    "close",
    "cloud-download",
    "comment",
    "comment-discussion",
    "copy",
    "dashboard",
    "database",
    "debug",
    "debug-alt",
    "debug-continue",
    "debug-pause",
    "debug-restart",
    "debug-stackframe",
    "debug-step-back",
    "debug-step-into",
    "debug-step-out",
    "debug-step-over",
    "debug-stop",
    "diff",
    "discard",
    "edit",
    "ellipsis",
    "error",
    "eye",
    "file",
    "file-code",
    "file-zip",
    "files",
    "folder",
    "folder-opened",
    "go-to-file",
    "history",
    "home",
    "info",
    "insert",
    "key",
    "layers",
    "layout-activitybar-left",
    "layout-sidebar-left-off",
    "layout-panel",
    "layout-sidebar-right",
    "link",
    "list-selection",
    "lock",
    "mute",
    "new-file",
    "new-folder",
    "organization",
    "output",
    "person",
    "play",
    "play-circle",
    "plug",
    "pulse",
    "record",
    "record-keys",
    "redo",
    "refresh",
    "replace-all",
    "repo-forked",
    "robot",
    "save",
    "save-all",
    "screen-full",
    "screen-normal",
    "search",
    "send",
    "server",
    "settings",
    "settings-gear",
    "sign-in",
    "sign-out",
    "sparkle",
    "split-horizontal",
    "symbol-class",
    "symbol-method",
    "symbol-numeric",
    "symbol-operator",
    "symbol-variable",
    "terminal",
    "tools",
    "trash",
    "unmute",
    "vm",
    "warning",
    "watch",
);

pub(crate) fn path(name: &str) -> &'static str {
    // Names in the Codicon stylesheet can alias the same underlying artwork.
    let key = match name {
        "clock" => "history",
        "comment-add" => "comment",
        "debug-breakpoint" => "circle-filled",
        "device-desktop" => "vm",
        "file-add" => "new-file",
        "keyboard" => "record-keys",
        "run" => "play",
        "selection" => "list-selection",
        "stop" => "error",
        "undo" => "discard",
        n => n,
    };
    let asset = path_for(key);
    debug_assert!(asset.is_some(), "Missing SVG for {name}");
    asset.unwrap_or("codicons/file.svg")
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(data) = bytes(path) {
            return Ok(Some(Cow::Borrowed(data)));
        }
        #[cfg(not(target_family = "wasm"))]
        return ember_latch::Assets.load(path);
        #[cfg(target_family = "wasm")]
        KitAssets.load(path)
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        if path.trim_end_matches('/') == "codicons" {
            return Ok(NAMES.iter().map(|n| self::path(n).into()).collect());
        }
        KitAssets.list(path)
    }
}

/// Verify the packaged executable without a window server or installed fonts.
pub(crate) fn check() -> Result<()> {
    let assets = Arc::new(Assets);
    let renderer = gpui::SvgRenderer::new(assets.clone());
    for name in NAMES {
        let data = assets
            .load(path(name))?
            .ok_or_else(|| anyhow::anyhow!("Missing icon {name}"))?;
        ensure!(
            !std::str::from_utf8(&data)?.contains("<text"),
            "Icon {name} depends on text"
        );
        for scale in [1., 2.] {
            let frame = renderer.render_single_frame(&data, scale)?;
            ensure!(
                frame
                    .as_bytes(0)
                    .is_some_and(|buf| buf.chunks_exact(4).any(|px| px[3] > 0)),
                "Empty icon {name}"
            );
        }
    }
    println!("Rasterized {} embedded SVG icons at 1x and 2x", NAMES.len());
    Ok(())
}

#[test]
fn packaged_icons_render() {
    check().unwrap();
    for name in [
        "play",
        "debug-step-back",
        "debug-step-over",
        "files",
        "circuit-board",
        "symbol-operator",
        "keyboard",
        "undo",
        "screen-full",
        "screen-normal",
        "redo",
        "close",
        "layout-panel",
        "save",
    ] {
        assert_ne!(path(name), path("file"));
    }
}
