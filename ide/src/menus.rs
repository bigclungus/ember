//! Native application menu. The same handlers serve the toolbar and palette.
use super::*;
use gpui::{Menu, MenuItem};
use gpui_component::input as edit;

gpui::actions!(
    ember,
    [
        NewFile,
        NewFolder,
        OpenFolder,
        RefreshFolder,
        ReloadFile,
        LocalHistory,
        SaveFile,
        SaveAll,
        CloseTab,
        QuickOpen,
        SearchAll,
        Palette,
        ToggleActivityBar,
        ToggleListing,
        OpenRtl,
        SoftwareMode,
        BuildFlash,
        OpenLab,
        ConfigureFirmware,
        ExportFirmware,
        SendFirmware,
        BuildProject,
        TestProject,
        RunProgram,
        DebugProgram,
        StopProgram,
        ShowPreferences,
        CheckUpdates,
        ShowManual,
        Quit
    ]
);

pub fn init(cx: &mut App) {
    use MenuItem as M;
    cx.bind_keys([gpui::KeyBinding::new(
        if cfg!(target_os = "macos") {
            "cmd-,"
        } else {
            "ctrl-,"
        },
        ShowPreferences,
        None,
    )]);
    cx.set_menus([
        Menu::new("Ember").items([
            M::action("Preferences…", ShowPreferences),
            M::action("Check for Updates…", CheckUpdates),
            M::separator(),
            M::action("Quit Ember", Quit),
        ]),
        Menu::new("File").items([
            M::action("New File…", NewFile),
            M::action("New Folder…", NewFolder),
            M::action("Open Folder…", OpenFolder),
            M::action("Refresh Folder", RefreshFolder),
            M::action("Reload Active File from Disk", ReloadFile),
            M::action("Quick Open…", QuickOpen),
            M::separator(),
            M::action("Save", SaveFile),
            M::action("Save All", SaveAll),
            M::action("Close Tab", CloseTab),
        ]),
        Menu::new("Edit").items([
            M::action("Undo", edit::Undo),
            M::action("Redo", edit::Redo),
            M::action("Local History…", LocalHistory),
            M::separator(),
            M::action("Cut", edit::Cut),
            M::action("Copy", edit::Copy),
            M::action("Paste", edit::Paste),
            M::action("Select All", edit::SelectAll),
            M::separator(),
            M::action("Find", edit::Search),
            M::action("Replace", edit::Replace),
            M::action("Find in Workspace…", SearchAll),
        ]),
        Menu::new("View").items([
            M::action("Command Palette…", Palette),
            M::action("Toggle Left Activity Bar", ToggleActivityBar),
            M::action("Live Assembly", ToggleListing),
        ]),
        Menu::new("Run").items([
            M::action("Build", BuildProject),
            M::action("Run Tests", TestProject),
            M::separator(),
            M::action("Run", RunProgram),
            M::action("Debug from Entry", DebugProgram),
            M::action("Stop", StopProgram),
        ]),
        Menu::new("FPGA").items([
            M::action("Software", SoftwareMode),
            M::action("RTL", OpenRtl),
            M::action("Build & Flash…", BuildFlash),
            M::action("Configure Firmware…", ConfigureFirmware),
            M::action("Export Firmware for RTL", ExportFirmware),
            M::action("Board Lab and UART…", OpenLab),
            M::action("Send Firmware to UART Bootloader…", SendFirmware),
        ]),
        Menu::new("Help").items([M::action("Ember Manual", ShowManual)]),
    ]);
}
pub fn handlers(view: Div, modal: bool, cx: &mut Cx) -> Div {
    macro_rules! route {
        ($view:expr,$($name:ident=>$action:expr),* $(,)?)=>{
            $view$(.on_action(cx.listener(|s,_:&$name,w,cx|s.act($action,w,cx))))*
        }
    }
    // The modal owns focus. Keep native edit and workspace actions off its
    // dispatch path, including the shared-session undo/redo handlers.
    if modal {
        return route!(view, Quit=>Action::Quit);
    }
    route!(view,
        NewFile=>Action::Ask(Prompt::New),NewFolder=>Action::Ask(Prompt::NewFolder),
        OpenFolder=>Action::Folder,RefreshFolder=>Action::RefreshFolder,
        ReloadFile=>Action::ReloadFile,SaveFile=>Action::Save,SaveAll=>Action::SaveAll,
        LocalHistory=>Action::History,
        ConfigureFirmware=>Action::ConfigureFirmware,
        SoftwareMode=>Action::Software,BuildFlash=>Action::Flash,OpenRtl=>Action::Rtl,OpenLab=>Action::Lab,ExportFirmware=>Action::Firmware,SendFirmware=>Action::UartFirmware,
        CloseTab=>Action::Close, QuickOpen=>Action::Ask(Prompt::Open),SearchAll=>Action::Ask(Prompt::Search),Palette=>Action::Ask(Prompt::Commands),
        ToggleActivityBar=>Action::ToggleActivityBar,
        ToggleListing=>Action::Split,BuildProject=>Action::Build,TestProject=>Action::Tests,RunProgram=>Action::Run,DebugProgram=>Action::Debug,StopProgram=>Action::Stop,
        ShowPreferences=>Action::Preferences,CheckUpdates=>Action::CheckUpdate,ShowManual=>Action::Help,Quit=>Action::Quit,
    )
    .capture_action(cx.listener(|s,_:&edit::MoveDown,_,cx|if s.prompt.is_some(){
        s.select_choice((s.choice+1).min(s.choices(cx).len().saturating_sub(1)));cx.stop_propagation();cx.notify();
    }))
    .capture_action(cx.listener(|s,_:&edit::MoveUp,_,cx|if s.prompt.is_some(){
        s.select_choice(s.choice.saturating_sub(1));cx.stop_propagation();cx.notify();
    }))
    .capture_action(cx.listener(|s,_:&edit::Escape,w,cx|if s.prompt.is_some(){s.dismiss(w,cx);cx.stop_propagation();}))
    .capture_action(cx.listener(|s,_:&edit::Undo,w,cx|if s.shared_history(false,w,cx){cx.stop_propagation();}))
    .capture_action(cx.listener(|s,_:&edit::Redo,w,cx|if s.shared_history(true,w,cx){cx.stop_propagation();}))
    .capture_action(cx.listener(|s,_:&edit::GoToDefinition,w,cx|{s.act(Action::Definition,w,cx);cx.stop_propagation();}))
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn preferences_block_workspace_commands_and_reopen_from_palette(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(init);
    let (ide, cx) = cx.add_window_view(|window, cx| {
        let mut project = Project::from_files(
            "Test",
            Files::from([("main.mbr".into(), "fn main() {}".into())]),
        );
        project.guest = true;
        Ide::with_project(project, "Ready".into(), window, cx)
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-,"
    } else {
        "ctrl-,"
    });
    cx.read(|cx| assert!(ide.read(cx).prefs.visible));
    cx.simulate_keystrokes("ctrl-n f1");
    cx.dispatch_action(CloseTab);
    cx.read(|cx| {
        let s = ide.read(cx);
        assert!(s.prefs.visible && s.prompt.is_none());
        assert_eq!(s.project.active, "main.mbr");
    });
    cx.simulate_keystrokes("escape");
    cx.read(|cx| assert!(!ide.read(cx).prefs.visible));
    cx.simulate_keystrokes("f1");
    cx.simulate_input("Color Scheme");
    cx.simulate_keystrokes("enter");
    cx.read(|cx| assert!(ide.read(cx).prefs.visible && ide.read(cx).prompt.is_none()));
    cx.simulate_keystrokes("escape");
}
