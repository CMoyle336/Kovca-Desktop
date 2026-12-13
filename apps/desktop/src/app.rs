//! Application bootstrap: global state, windows, theme, layout persistence,
//! and desktop notifications for due tasks.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crm_core::record::Agenda;
use crm_core::{CrmProvider, OrgMetadata};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{Theme, ThemeMode, WindowExt as _};
use gpui_kit::*;

use crate::actions::ShowToday;
use crate::layout::{Layout, SavedBounds, ThemePreference, WindowLayout};
use crate::session::{DemoControls, GlobalSession, Session};
use crate::workspace::Workspace;

pub const APP_ID: &str = "com.kovca.crm-desktop";
pub const APP_NAME: &str = "CRM Desktop";
const SAVE_DELAY: Duration = Duration::from_millis(400);

pub struct AppState {
    layout_path: Option<PathBuf>,
    layout: Layout,
    workspaces: Vec<WeakEntity<Workspace>>,
    _save: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Global for AppState {}

impl AppState {
    pub fn theme(cx: &App) -> ThemePreference {
        cx.try_global::<AppState>()
            .map(|s| s.layout.theme)
            .unwrap_or_default()
    }

    pub fn workspaces(cx: &App) -> Vec<Entity<Workspace>> {
        cx.try_global::<AppState>()
            .map(|s| {
                s.workspaces
                    .iter()
                    .filter_map(WeakEntity::upgrade)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Persists the layout shortly after the last change.
    pub fn schedule_save(cx: &mut App) {
        if !cx.has_global::<AppState>() {
            return;
        }
        let task = cx.spawn(async move |cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            cx.update(Self::save_now);
        });
        cx.global_mut::<AppState>()._save = Some(task);
    }

    fn save_now(cx: &mut App) {
        let live = Self::workspaces(cx);
        let windows: Vec<WindowLayout> = live.iter().map(|w| w.read(cx).snapshot(cx)).collect();
        let state = cx.global_mut::<AppState>();
        state.workspaces.retain(|w| w.upgrade().is_some());
        // Closing the last window keeps its layout for the next launch.
        if !windows.is_empty() {
            state.layout.windows = windows;
        }
        let Some(path) = state.layout_path.clone() else {
            return;
        };
        let layout = state.layout.clone();
        cx.background_executor()
            .spawn(async move {
                if let Err(error) = layout.save(&path) {
                    log::warn!("couldn't save layout: {}", error.kind());
                }
            })
            .detach();
    }

    fn save_blocking(cx: &mut App) {
        let state = cx.global::<AppState>();
        if let Some(path) = &state.layout_path
            && let Err(error) = state.layout.save(path)
        {
            log::warn!("couldn't save layout: {}", error.kind());
        }
    }
}

/// Applies and remembers the appearance preference.
pub fn set_theme(preference: ThemePreference, window: Option<&mut Window>, cx: &mut App) {
    match preference {
        ThemePreference::System => Theme::sync_system_appearance(window, cx),
        ThemePreference::Light => Theme::change(ThemeMode::Light, window, cx),
        ThemePreference::Dark => Theme::change(ThemeMode::Dark, window, cx),
    }
    if cx.has_global::<AppState>() && cx.global::<AppState>().layout.theme != preference {
        cx.global_mut::<AppState>().layout.theme = preference;
        AppState::schedule_save(cx);
    }
    cx.refresh_windows();
}

/// Everything needed to start the UI for one profile.
pub struct Startup {
    pub provider: Arc<dyn CrmProvider>,
    pub metadata: Arc<OrgMetadata>,
    pub demo: Option<Arc<dyn DemoControls>>,
    /// `None` keeps layout in memory only (tests).
    pub layout_path: Option<PathBuf>,
    pub notify_due_tasks: bool,
}

/// Installs global state and opens the saved windows (or one new window).
pub fn start(startup: Startup, cx: &mut App) -> Entity<Session> {
    crate::actions::bind_keys(cx);
    let session = cx.new(|cx| Session::new(startup.provider, startup.metadata, startup.demo, cx));
    cx.set_global(GlobalSession(session.clone()));

    let layout = startup
        .layout_path
        .as_deref()
        .map(Layout::load)
        .unwrap_or_else(Layout::empty);
    let saved_windows = layout.windows.clone();
    let theme = layout.theme;

    let mut subscriptions = vec![cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            AppState::save_blocking(cx);
            cx.quit();
        }
    })];
    if startup.notify_due_tasks {
        subscriptions.push(cx.observe(&session, |session, cx| {
            if let Some(agenda) = session.read(cx).cached_agenda() {
                notify_due_tasks(&agenda, cx);
            }
        }));
    }
    cx.set_global(AppState {
        layout_path: startup.layout_path,
        layout,
        workspaces: Vec::new(),
        _save: None,
        _subscriptions: subscriptions,
    });
    set_theme(theme, None, cx);

    if saved_windows.is_empty() {
        open_workspace_window(None, cx);
    } else {
        for saved in saved_windows {
            open_workspace_window(Some(saved), cx);
        }
    }
    session
}

pub fn open_workspace_window(saved: Option<WindowLayout>, cx: &mut App) {
    let session = Session::global(cx);
    let bounds = saved
        .as_ref()
        .and_then(|s| s.bounds)
        .and_then(|b| restore_bounds(b, cx))
        .unwrap_or_else(|| default_bounds(cx));
    let options = WindowOptions {
        window_bounds: Some(bounds),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            ..Default::default()
        }),
        window_min_size: Some(size(px(640.), px(420.))),
        app_id: Some(APP_ID.into()),
        ..Default::default()
    };
    let task = gpui_kit::open_window(options, cx, move |window, cx| {
        let workspace = cx.new(|cx| Workspace::new(session, saved, window, cx));
        cx.global_mut::<AppState>()
            .workspaces
            .push(workspace.downgrade());
        if AppState::theme(cx) == ThemePreference::System {
            Theme::sync_system_appearance(Some(window), cx);
        }
        workspace
    });
    cx.spawn(async move |cx| match task.await {
        Ok((_, workspace)) => {
            cx.update(|cx| {
                workspace.update(cx, |_, cx| cx.notify());
                AppState::schedule_save(cx);
            });
        }
        Err(error) => log::error!("couldn't open a window: {error}"),
    })
    .detach();
}

fn default_bounds(cx: &App) -> WindowBounds {
    let display = cx.primary_display();
    let visible = display.as_ref().map(|d| d.visible_bounds());
    let size = match visible {
        Some(area) => size(
            area.size.width.min(px(1480.)) * 0.92,
            area.size.height.min(px(960.)) * 0.92,
        ),
        None => size(px(1360.), px(860.)),
    };
    WindowBounds::centered(display.map(|d| d.id()), size, cx)
}

/// Saved bounds are used only if they still overlap a connected display, so a
/// window from an unplugged monitor reopens somewhere visible.
fn restore_bounds(saved: SavedBounds, cx: &App) -> Option<WindowBounds> {
    let bounds = Bounds::new(
        point(px(saved.x), px(saved.y)),
        size(px(saved.width.max(640.)), px(saved.height.max(420.))),
    );
    let visible = cx.displays().iter().any(|display| {
        let area = display.visible_bounds();
        let overlap = area.intersect(&bounds);
        overlap.size.width > px(120.) && overlap.size.height > px(80.)
    });
    let bounds = if saved.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    visible.then_some(bounds)
}

/// Announces tasks that are due or overdue once per task per day.
fn notify_due_tasks(agenda: &Agenda, cx: &mut App) {
    let Some(today) = agenda.today else {
        return;
    };
    let day = today.format("%Y-%m-%d").to_string();
    let state = cx.global_mut::<AppState>();
    state.layout.notified.retain(|key| key.starts_with(&day));
    let fresh: Vec<_> = agenda
        .overdue
        .iter()
        .chain(agenda.due_today.iter())
        .filter(|task| !task.completed)
        .filter(|task| {
            let key = format!("{day}:{}", task.rref.id);
            !state.layout.notified.contains(&key)
        })
        .cloned()
        .collect();
    if fresh.is_empty() {
        return;
    }
    state
        .layout
        .notified
        .extend(fresh.iter().map(|task| format!("{day}:{}", task.rref.id)));
    let Some(window) = cx.windows().first().copied() else {
        return;
    };
    let title = if fresh.len() == 1 {
        "1 task needs attention today".to_owned()
    } else {
        format!("{} tasks need attention today", fresh.len())
    };
    let mut message = fresh
        .iter()
        .take(3)
        .map(|t| t.subject.clone())
        .collect::<Vec<_>>()
        .join(" · ");
    if fresh.len() > 3 {
        message.push_str(&format!(" · and {} more", fresh.len() - 3));
    }
    window
        .update(cx, |_, window, cx| {
            window.push_notification(
                Notification::new()
                    .id1::<AppState>("due-tasks")
                    .title(title)
                    .message(message)
                    .in_app_and_system()
                    .on_click(|_, window, cx| {
                        window.activate_window();
                        window.dispatch_action(Box::new(ShowToday), cx);
                    }),
                cx,
            );
        })
        .ok();
    AppState::schedule_save(cx);
}
