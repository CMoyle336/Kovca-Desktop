//! Keyboard actions and their bindings. `mod` is Cmd on macOS and Ctrl
//! elsewhere; on Windows GPUI's `cmd` means the Windows key.

use gpui_kit::{App, KeyBinding, actions};

actions!(
    crm,
    [
        OpenSearch,
        ShowToday,
        ShowAccounts,
        ShowContacts,
        ShowOpportunities,
        ShowTasks,
        SaveRecord,
        CancelEdits,
        CloseTab,
        NextTab,
        PreviousTab,
        GoBack,
        NewWindow,
        Refresh,
        FocusNote,
        FocusNewTask,
        FocusList,
        FocusRecord,
        SelectNext,
        SelectPrevious,
        SelectFirst,
        SelectLast,
        OpenSelected,
        ToggleDone,
        UseSystemTheme,
        UseLightTheme,
        UseDarkTheme,
        FailNextSave,
        Quit,
    ]
);

pub const WORKSPACE_CONTEXT: &str = "Workspace";
pub const NAVIGATOR_CONTEXT: &str = "Navigator";
pub const RECORD_CONTEXT: &str = "RecordPage";

#[cfg(target_os = "macos")]
macro_rules! secondary {
    ($key:literal) => {
        concat!("cmd-", $key)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! secondary {
    ($key:literal) => {
        concat!("ctrl-", $key)
    };
}

pub fn bind_keys(cx: &mut App) {
    let workspace = Some(WORKSPACE_CONTEXT);
    let navigator = Some(NAVIGATOR_CONTEXT);
    let record = Some(RECORD_CONTEXT);
    cx.bind_keys([
        KeyBinding::new(secondary!("k"), OpenSearch, workspace),
        KeyBinding::new(secondary!("1"), ShowToday, workspace),
        KeyBinding::new(secondary!("2"), ShowAccounts, workspace),
        KeyBinding::new(secondary!("3"), ShowContacts, workspace),
        KeyBinding::new(secondary!("4"), ShowOpportunities, workspace),
        KeyBinding::new(secondary!("5"), ShowTasks, workspace),
        KeyBinding::new(secondary!("w"), CloseTab, workspace),
        KeyBinding::new("ctrl-tab", NextTab, workspace),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, workspace),
        KeyBinding::new("alt-left", GoBack, workspace),
        KeyBinding::new(secondary!("shift-n"), NewWindow, workspace),
        KeyBinding::new("f5", Refresh, workspace),
        KeyBinding::new(secondary!("r"), Refresh, workspace),
        KeyBinding::new(secondary!("shift-l"), FocusList, workspace),
        KeyBinding::new(secondary!("shift-r"), FocusRecord, workspace),
        KeyBinding::new("down", SelectNext, navigator),
        KeyBinding::new("j", SelectNext, navigator),
        KeyBinding::new("up", SelectPrevious, navigator),
        KeyBinding::new("k", SelectPrevious, navigator),
        KeyBinding::new("home", SelectFirst, navigator),
        KeyBinding::new("end", SelectLast, navigator),
        KeyBinding::new("enter", OpenSelected, navigator),
        KeyBinding::new("space", ToggleDone, navigator),
        KeyBinding::new(secondary!("s"), SaveRecord, record),
        KeyBinding::new("escape", CancelEdits, record),
        KeyBinding::new(secondary!("shift-m"), FocusNote, record),
        KeyBinding::new(secondary!("shift-t"), FocusNewTask, record),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-q", Quit, None),
    ]);
}
