//! One window: navigation rail, navigator (Today or an object list), record
//! tabs, and status bar.
//!
//! Tabs follow editor conventions: selecting in a list shows the record in a
//! single preview tab; opening, editing, or double-clicking keeps it. Record
//! pages stay alive while their tab is open, so switching tabs is instant and
//! keeps scroll position and unsaved edits.

use std::collections::HashMap;

use crm_core::{ObjectApiName, RecordRef};
use gpui_kit::assets::IconName;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::actions::*;
use crate::app::{AppState, set_theme};
use crate::layout::{SavedBounds, SavedSection, SavedTab, ThemePreference, WindowLayout};
use crate::list_view::ListView;
use crate::record_page::{PageEvent, RecordPage};
use crate::search::{PaletteEvent, SearchPalette};
use crate::session::Session;
use crate::today::TodayView;
use crate::ui::{NavigatorEvent, empty_state, object_icon};

/// Below this width the navigator and the record share one column.
const NARROW_WIDTH: f32 = 980.;
const NAVIGATOR_WIDTH: f32 = 360.;
const HISTORY_LIMIT: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Section {
    Today,
    Object(ObjectApiName),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    Preview,
    Keep,
}

struct Tab {
    page: Entity<RecordPage>,
    preview: bool,
    dirty: bool,
    _subscription: Subscription,
}

pub struct Workspace {
    session: Entity<Session>,
    focus_handle: FocusHandle,
    section: Section,
    today: Entity<TodayView>,
    lists: HashMap<ObjectApiName, Entity<ListView>>,
    tabs: Vec<Tab>,
    active: Option<usize>,
    history: Vec<RecordRef>,
    palette: Entity<SearchPalette>,
    palette_open: bool,
    bounds: Option<SavedBounds>,
    /// In the narrow layout, whether the record column is showing.
    narrow_record: bool,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Workspace {
    pub fn new(
        session: Entity<Session>,
        saved: Option<WindowLayout>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let today = cx.new(|cx| TodayView::new(session.clone(), cx));
        let palette = cx.new(|cx| SearchPalette::new(session.clone(), window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&today, window, Self::on_navigator_event),
            cx.subscribe_in(&palette, window, Self::on_palette_event),
            cx.observe(&session, |_, _, cx| cx.notify()),
            cx.observe_window_bounds(window, |this, window, cx| {
                this.bounds = Some(saved_bounds(window));
                AppState::schedule_save(cx);
            }),
            cx.observe_window_appearance(window, |_, window, cx| {
                if AppState::theme(cx) == ThemePreference::System {
                    set_theme(ThemePreference::System, Some(window), cx);
                }
            }),
        ];
        let workspace = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            workspace
                .update(cx, |this, cx| this.confirm_close_window(window, cx))
                .unwrap_or(true)
        });

        let mut this = Self {
            session,
            focus_handle: cx.focus_handle(),
            section: Section::Today,
            today,
            lists: HashMap::new(),
            tabs: Vec::new(),
            active: None,
            history: Vec::new(),
            palette,
            palette_open: false,
            bounds: Some(saved_bounds(window)),
            narrow_record: false,
            _subscriptions: subscriptions,
        };
        if let Some(saved) = saved {
            this.restore(saved, window, cx);
        }
        // Keyboard shortcuts work from the first frame.
        this.focus_navigator(window, cx);
        this
    }

    fn restore(&mut self, saved: WindowLayout, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.session.read(cx).profile().scope.clone();
        if let SavedSection::Object { object } = &saved.section
            && self.session.read(cx).describe(object).is_some()
        {
            self.show_section(Section::Object(object.clone()), window, cx);
        }
        for tab in saved.tabs {
            if self.session.read(cx).describe(&tab.object).is_none() {
                continue;
            }
            let rref = scope.record(tab.object, tab.id);
            let page = self.build_page(rref, None, window, cx);
            self.tabs
                .push(page_tab(page, tab.preview, cx, window, self));
        }
        self.active = saved
            .active_tab
            .filter(|ix| *ix < self.tabs.len())
            .or_else(|| self.tabs.len().checked_sub(1));
        if let Some(active) = self.active_page() {
            self.history.push(active.read(cx).rref().clone());
        }
    }

    pub fn snapshot(&self, cx: &App) -> WindowLayout {
        WindowLayout {
            bounds: self.bounds,
            section: match &self.section {
                Section::Today => SavedSection::Today,
                Section::Object(object) => SavedSection::Object {
                    object: object.clone(),
                },
            },
            tabs: self
                .tabs
                .iter()
                .map(|tab| {
                    let rref = tab.page.read(cx).rref();
                    SavedTab {
                        object: rref.object.clone(),
                        id: rref.id.clone(),
                        preview: tab.preview,
                    }
                })
                .collect(),
            active_tab: self.active,
        }
    }

    pub fn section(&self) -> &Section {
        &self.section
    }

    pub fn tab_titles(&self, cx: &App) -> Vec<String> {
        self.tabs
            .iter()
            .map(|t| t.page.read(cx).title().to_string())
            .collect()
    }

    pub fn active_page(&self) -> Option<&Entity<RecordPage>> {
        self.active
            .and_then(|ix| self.tabs.get(ix))
            .map(|tab| &tab.page)
    }

    pub fn has_unsaved_changes(&self, cx: &App) -> bool {
        self.tabs.iter().any(|tab| tab.page.read(cx).is_dirty(cx))
    }

    fn build_page(
        &self,
        rref: RecordRef,
        title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<RecordPage> {
        let session = self.session.clone();
        cx.new(|cx| RecordPage::new(session, rref, title, window, cx))
    }

    fn on_page_event(
        &mut self,
        page: &Entity<RecordPage>,
        event: &PageEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PageEvent::OpenRecord(rref) => {
                self.open_record(rref.clone(), OpenMode::Keep, true, window, cx)
            }
            PageEvent::DirtyChanged(dirty) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.page == *page) {
                    tab.dirty = *dirty;
                    if *dirty {
                        tab.preview = false;
                    }
                }
                cx.notify();
            }
            PageEvent::TitleChanged => cx.notify(),
        }
    }

    fn on_navigator_event<V>(
        &mut self,
        _: &Entity<V>,
        event: &NavigatorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            NavigatorEvent::Preview(rref) => {
                if !self.is_narrow(window) {
                    self.open_record(rref.clone(), OpenMode::Preview, false, window, cx);
                }
            }
            NavigatorEvent::Open(rref) => {
                self.open_record(rref.clone(), OpenMode::Keep, true, window, cx)
            }
        }
    }

    fn on_palette_event(
        &mut self,
        _: &Entity<SearchPalette>,
        event: &PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_palette(window, cx);
        match event {
            PaletteEvent::Open(rref) => {
                self.open_record(rref.clone(), OpenMode::Keep, true, window, cx)
            }
            PaletteEvent::Run(action) => {
                let action = action();
                cx.defer_in(window, move |_, window, cx| {
                    window.dispatch_action(action, cx)
                });
            }
            PaletteEvent::Dismiss => {}
        }
    }

    /// Shows a record, reusing its tab if it is already open.
    pub fn open_record(
        &mut self,
        rref: RecordRef,
        mode: OpenMode,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ix = if let Some(ix) = self
            .tabs
            .iter()
            .position(|t| *t.page.read(cx).rref() == rref)
        {
            if mode == OpenMode::Keep {
                self.tabs[ix].preview = false;
            }
            ix
        } else {
            let page = self.build_page(rref, None, window, cx);
            let tab = page_tab(page, mode == OpenMode::Preview, cx, window, self);
            let reusable = self.tabs.iter().position(|t| t.preview && !t.dirty);
            match reusable {
                Some(ix) if mode == OpenMode::Preview => {
                    self.tabs[ix] = tab;
                    ix
                }
                _ => {
                    let at = self
                        .active
                        .map_or(self.tabs.len(), |a| (a + 1).min(self.tabs.len()));
                    self.tabs.insert(at, tab);
                    at
                }
            }
        };
        self.activate(ix, focus, window, cx);
    }

    fn activate(&mut self, ix: usize, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else {
            return;
        };
        let page = tab.page.clone();
        let rref = page.read(cx).rref().clone();
        self.active = Some(ix);
        if self.history.last() != Some(&rref) {
            self.history.push(rref.clone());
            if self.history.len() > HISTORY_LIMIT {
                self.history.remove(0);
            }
        }
        if let Some(list) = self.lists.get(&rref.object) {
            list.update(cx, |list, cx| list.reveal(&rref, cx));
        }
        if focus {
            self.narrow_record = true;
            page.read(cx).focus_handle(cx).focus(window, cx);
        }
        AppState::schedule_save(cx);
        cx.notify();
    }

    fn close_tab_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else {
            return;
        };
        if tab.page.read(cx).is_dirty(cx) {
            let title = tab.page.read(cx).title();
            let page = tab.page.clone();
            let workspace = cx.entity().downgrade();
            window.open_alert_dialog(cx, move |alert, _, _| {
                let page = page.clone();
                let workspace = workspace.clone();
                alert
                    .title(format!("Close “{title}” without saving?"))
                    .description("Unsaved field edits, notes, and tasks on this tab will be lost.")
                    .ok_text("Discard and close")
                    .cancel_text("Keep editing")
                    .show_cancel(true)
                    .on_ok(move |_, window, cx| {
                        let page = page.clone();
                        workspace
                            .update(cx, |this, cx| {
                                if let Some(ix) = this.tabs.iter().position(|t| t.page == page) {
                                    this.remove_tab(ix, window, cx);
                                }
                            })
                            .ok();
                        true
                    })
            });
            return;
        }
        self.remove_tab(ix, window, cx);
    }

    fn remove_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let removed = self.tabs.remove(ix);
        let rref = removed.page.read(cx).rref().clone();
        self.history.retain(|r| *r != rref);
        let next = self
            .history
            .iter()
            .rev()
            .find_map(|r| self.tabs.iter().position(|t| t.page.read(cx).rref() == r))
            .or_else(|| self.tabs.len().checked_sub(1).map(|last| ix.min(last)));
        self.active = None;
        match next {
            Some(next) => self.activate(next, true, window, cx),
            None => {
                self.narrow_record = false;
                self.focus_navigator(window, cx);
                AppState::schedule_save(cx);
            }
        }
        cx.notify();
    }

    pub fn show_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if let Section::Object(object) = &section
            && !self.lists.contains_key(object)
        {
            let Some(describe) = self.session.read(cx).describe(object).cloned() else {
                return;
            };
            let session = self.session.clone();
            let list = cx.new(|cx| ListView::new(session, describe, cx));
            self._subscriptions
                .push(cx.subscribe_in(&list, window, Self::on_navigator_event));
            self.lists.insert(object.clone(), list);
        }
        self.section = section;
        self.narrow_record = false;
        self.focus_navigator(window, cx);
        AppState::schedule_save(cx);
        cx.notify();
    }

    fn focus_navigator(&self, window: &mut Window, cx: &mut App) {
        match &self.section {
            Section::Today => self.today.read(cx).focus_handle(cx).focus(window, cx),
            Section::Object(object) => {
                if let Some(list) = self.lists.get(object) {
                    list.read(cx).focus_handle(cx).focus(window, cx);
                }
            }
        }
    }

    fn is_narrow(&self, window: &Window) -> bool {
        window.viewport_size().width < px(NARROW_WIDTH)
    }

    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.palette
                .update(cx, |palette, cx| palette.focus(window, cx));
            return;
        }
        self.palette_open = true;
        self.palette
            .update(cx, |palette, cx| palette.reset(window, cx));
        let palette = self.palette.clone();
        let workspace = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let workspace = workspace.clone();
            dialog
                .w(px(640.))
                .margin_top(px(72.))
                .p_0()
                .close_button(false)
                .on_close(move |_, _, cx| {
                    workspace
                        .update(cx, |this, _| this.palette_open = false)
                        .ok();
                })
                .child(palette.clone())
        });
        self.palette
            .update(cx, |palette, cx| palette.focus(window, cx));
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.palette_open = false;
            window.close_dialog(cx);
        }
        match self.active_page() {
            Some(page) if self.narrow_record || !self.is_narrow(window) => {
                let handle = page.read(cx).focus_handle(cx);
                handle.focus(window, cx);
            }
            _ => self.focus_navigator(window, cx),
        }
    }

    fn confirm_close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.has_unsaved_changes(cx) {
            return true;
        }
        let workspace = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let workspace = workspace.clone();
            alert
                .title("Close this window without saving?")
                .description("Some tabs have unsaved edits, notes, or tasks.")
                .ok_text("Discard and close")
                .cancel_text("Keep editing")
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    workspace
                        .update(cx, |this, cx| {
                            for tab in &this.tabs {
                                tab.page.update(cx, |page, cx| page.discard(window, cx));
                            }
                        })
                        .ok();
                    window.remove_window();
                    true
                })
        });
        false
    }

    fn render_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let session = self.session.read(cx);
        let mut entries: Vec<(Section, IconName, String, &'static str)> =
            vec![(Section::Today, IconName::Sun, "Today".into(), "1")];
        for (object, key) in [
            (ObjectApiName::account(), "2"),
            (ObjectApiName::contact(), "3"),
            (ObjectApiName::opportunity(), "4"),
            (ObjectApiName::task(), "5"),
        ] {
            if let Some(describe) = session.describe(&object) {
                let icon = object_icon(&object);
                entries.push((
                    Section::Object(object),
                    icon,
                    describe.label_plural.clone(),
                    key,
                ));
            }
        }
        v_flex()
            .id("rail")
            .w(px(84.))
            .flex_none()
            .h_full()
            .py_2()
            .gap_1()
            .items_center()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .children(entries.into_iter().map(|(section, icon, label, key)| {
                let selected = self.section == section;
                let target = section.clone();
                v_flex()
                    .id(SharedString::from(format!("nav-{label}")))
                    .test_support()
                    .role(Role::Tab)
                    .aria_label(SharedString::from(label.clone()))
                    .w(px(72.))
                    .py_2()
                    .gap_1()
                    .items_center()
                    .rounded(theme.radius)
                    .cursor_pointer()
                    .text_color(if selected {
                        theme.sidebar_foreground
                    } else {
                        theme.muted_foreground
                    })
                    .when(selected, |e| e.bg(theme.sidebar_accent))
                    .hover(|e| e.bg(theme.sidebar_accent.opacity(0.6)))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(format!("Ctrl+{key}"))
                            .build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.show_section(target.clone(), window, cx)
                    }))
                    .child(Icon::new(icon))
                    .child(div().text_xs().truncate().max_w(px(68.)).child(label))
            }))
            .into_any_element()
    }

    fn render_top_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let profile = self.session.read(cx).profile().clone();
        h_flex()
            .h(px(48.))
            .flex_none()
            .px_3()
            .gap_3()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.title_bar)
            .child(
                h_flex()
                    .id("search-trigger")
                    .test_support()
                    .role(Role::Button)
                    .aria_label("Search")
                    .flex_1()
                    .max_w(px(520.))
                    .h(px(32.))
                    .px_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .cursor_pointer()
                    .hover(|e| e.border_color(theme.ring))
                    .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx)))
                    .child(
                        Icon::new(IconName::Search)
                            .small()
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("Search accounts, contacts, opportunities"),
                    )
                    .child(Kbd::label(if cfg!(target_os = "macos") {
                        "⌘K"
                    } else {
                        "Ctrl K"
                    })),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        v_flex()
                            .items_end()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .child(profile.org_name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(profile.user_name.clone()),
                            ),
                    )
                    .when(profile.is_demo(), |e| {
                        e.child(
                            div()
                                .id("demo-badge")
                                .test_support()
                                .role(Role::Status)
                                .aria_label("Demo data")
                                .px_2()
                                .py_0p5()
                                .rounded(theme.radius)
                                .bg(theme.warning.opacity(0.15))
                                .text_color(theme.warning)
                                .text_xs()
                                .font_semibold()
                                .child("DEMO DATA"),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        h_flex()
            .id("tabs")
            .test_support()
            .role(Role::TabList)
            .aria_label("Open records")
            .h(px(38.))
            .flex_none()
            .overflow_x_scroll()
            .bg(theme.tab_bar)
            .border_b_1()
            .border_color(theme.border)
            .children(self.tabs.iter().enumerate().map(|(ix, tab)| {
                let page = tab.page.read(cx);
                let active = self.active == Some(ix);
                let title = page.title();
                let object = page.rref().object.clone();
                h_flex()
                    .id(SharedString::from(format!("tab-{}", page.rref().id)))
                    .test_support()
                    .role(Role::Tab)
                    .aria_label(title.clone())
                    .h_full()
                    .max_w(px(240.))
                    .pl_3()
                    .pr_1()
                    .gap_2()
                    .border_r_1()
                    .border_color(theme.border)
                    .cursor_pointer()
                    .bg(if active { theme.tab_active } else { theme.tab })
                    .text_color(if active {
                        theme.tab_active_foreground
                    } else {
                        theme.tab_foreground
                    })
                    .when(active, |t| t.border_t_2().border_color(theme.primary))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if event.click_count() > 1
                            && let Some(tab) = this.tabs.get_mut(ix)
                        {
                            tab.preview = false;
                        }
                        this.activate(ix, true, window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| this.close_tab_at(ix, window, cx)),
                    )
                    .child(Icon::new(object_icon(&object)).xsmall())
                    .child(
                        div()
                            .text_sm()
                            .truncate()
                            .when(tab.preview, |d| d.italic())
                            .child(if title.is_empty() {
                                SharedString::from("Loading…")
                            } else {
                                title
                            }),
                    )
                    .child(
                        Button::new(("close-tab", ix))
                            .ghost()
                            .xsmall()
                            .icon(if tab.dirty {
                                IconName::Circle
                            } else {
                                IconName::X
                            })
                            .tooltip(if tab.dirty {
                                "Unsaved changes · Close (Ctrl+W)"
                            } else {
                                "Close (Ctrl+W)"
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.close_tab_at(ix, window, cx)
                            })),
                    )
            }))
            .into_any_element()
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let session = self.session.read(cx);
        let profile = session.profile();
        let saved = match session.last_saved() {
            Some(at) => format!("{} · {}", profile.saved_label(), at.format("%-I:%M %p")),
            None if profile.is_demo() => "Demo data is stored only on this computer".to_owned(),
            None => String::new(),
        };
        let theme_pref = AppState::theme(cx);
        let next = match theme_pref {
            ThemePreference::System => ThemePreference::Dark,
            ThemePreference::Dark => ThemePreference::Light,
            ThemePreference::Light => ThemePreference::System,
        };
        h_flex()
            .h(px(28.))
            .flex_none()
            .px_3()
            .gap_4()
            .text_xs()
            .bg(theme.status_bar)
            .border_t_1()
            .border_color(theme.status_bar_border)
            .text_color(theme.muted_foreground)
            .child(
                h_flex()
                    .gap_1()
                    .child(div().size_2().rounded_full().bg(theme.success))
                    .child(format!("{} · {}", profile.org_name, profile.scope.org)),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("save-status")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(SharedString::from(saved.clone()))
                    .child(saved),
            )
            .child(
                Button::new("theme-toggle")
                    .ghost()
                    .xsmall()
                    .icon(match theme_pref {
                        ThemePreference::System => IconName::SunMoon,
                        ThemePreference::Light => IconName::Sun,
                        ThemePreference::Dark => IconName::Moon,
                    })
                    .label(match theme_pref {
                        ThemePreference::System => "System",
                        ThemePreference::Light => "Light",
                        ThemePreference::Dark => "Dark",
                    })
                    .tooltip("Change theme")
                    .on_click(move |_, window, cx| set_theme(next, Some(window), cx)),
            )
            .into_any_element()
    }

    fn render_navigator(&self) -> AnyElement {
        match &self.section {
            Section::Today => self.today.clone().into_any_element(),
            Section::Object(object) => match self.lists.get(object) {
                Some(list) => list.clone().into_any_element(),
                None => div().into_any_element(),
            },
        }
    }

    fn render_record_area(&self, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(narrow, |e| {
                e.child(
                    h_flex().px_2().py_1().border_b_1().border_color(theme.border).child(
                        Button::new("back-to-list")
                            .ghost()
                            .small()
                            .icon(IconName::ArrowLeft)
                            .label("Back to list")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.narrow_record = false;
                                this.focus_navigator(window, cx);
                                cx.notify();
                            })),
                    ),
                )
            })
            .when(!self.tabs.is_empty(), |e| e.child(self.render_tabs(cx)))
            .child(match self.active_page() {
                Some(page) => div().flex_1().min_h_0().child(page.clone()).into_any_element(),
                None => empty_state(
                    IconName::Search,
                    "Open a record",
                    "Pick something from the list, or press Ctrl+K to search. Arrow keys move, Enter opens.",
                    cx,
                )
                .into_any_element(),
            })
            .into_any_element()
    }

    // Action handlers.

    fn on_open_search(&mut self, _: &OpenSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(window, cx);
    }

    fn object_section(
        &mut self,
        object: ObjectApiName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_section(Section::Object(object), window, cx);
    }

    fn on_close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.active {
            self.close_tab_at(ix, window, cx);
        }
    }

    fn on_cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.tabs.len();
        if count == 0 {
            return;
        }
        let current = self.active.unwrap_or(0);
        let next = if forward {
            (current + 1) % count
        } else {
            (current + count - 1) % count
        };
        self.activate(next, true, window, cx);
    }

    fn on_go_back(&mut self, _: &GoBack, window: &mut Window, cx: &mut Context<Self>) {
        if self.history.len() < 2 {
            return;
        }
        self.history.pop();
        if let Some(previous) = self.history.pop() {
            self.open_record(previous, OpenMode::Keep, true, window, cx);
        }
    }

    fn on_refresh(&mut self, _: &Refresh, window: &mut Window, cx: &mut Context<Self>) {
        self.today.update(cx, |today, cx| today.reload(cx));
        if let Section::Object(object) = &self.section
            && let Some(list) = self.lists.get(object)
        {
            list.update(cx, |list, cx| list.reload(cx));
        }
        if let Some(page) = self.active_page().cloned() {
            page.update(cx, |page, cx| page.reload(window, cx));
        }
    }

    fn on_focus_list(&mut self, _: &FocusList, window: &mut Window, cx: &mut Context<Self>) {
        self.narrow_record = false;
        self.focus_navigator(window, cx);
        cx.notify();
    }

    fn on_focus_record(&mut self, _: &FocusRecord, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.active_page().cloned() {
            self.narrow_record = true;
            page.update(cx, |page, cx| page.focus_first_field(window, cx));
            cx.notify();
        }
    }

    fn on_fail_next_save(&mut self, _: &FailNextSave, window: &mut Window, cx: &mut Context<Self>) {
        let armed = self.session.read(cx).fail_next_writes(1);
        let message = if armed {
            "The next save will fail so you can see recovery. Nothing else changes."
        } else {
            "Failure simulation is only available with demo data."
        };
        window.push_notification(
            gpui_kit::component::notification::Notification::warning(message),
            cx,
        );
    }
}

fn page_tab(
    page: Entity<RecordPage>,
    preview: bool,
    cx: &mut Context<Workspace>,
    window: &mut Window,
    _: &Workspace,
) -> Tab {
    let subscription = cx.subscribe_in(&page, window, Workspace::on_page_event);
    Tab {
        page,
        preview,
        dirty: false,
        _subscription: subscription,
    }
}

fn saved_bounds(window: &Window) -> SavedBounds {
    let (bounds, maximized) = match window.window_bounds() {
        WindowBounds::Windowed(bounds) => (bounds, false),
        WindowBounds::Maximized(bounds) | WindowBounds::Fullscreen(bounds) => (bounds, true),
    };
    SavedBounds {
        x: f32::from(bounds.origin.x),
        y: f32::from(bounds.origin.y),
        width: f32::from(bounds.size.width),
        height: f32::from(bounds.size.height),
        maximized,
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let narrow = self.is_narrow(window);
        let show_record = !narrow || (self.narrow_record && self.active.is_some());
        let show_navigator = !narrow || !show_record;
        v_flex()
            .id("workspace")
            .key_context(WORKSPACE_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_open_search))
            .on_action(cx.listener(|this, _: &ShowToday, window, cx| {
                this.show_section(Section::Today, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowAccounts, window, cx| {
                this.object_section(ObjectApiName::account(), window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowContacts, window, cx| {
                this.object_section(ObjectApiName::contact(), window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowOpportunities, window, cx| {
                this.object_section(ObjectApiName::opportunity(), window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowTasks, window, cx| {
                this.object_section(ObjectApiName::task(), window, cx)
            }))
            .on_action(cx.listener(Self::on_close_tab))
            .on_action(
                cx.listener(|this, _: &NextTab, window, cx| this.on_cycle_tab(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PreviousTab, window, cx| {
                    this.on_cycle_tab(false, window, cx)
                }),
            )
            .on_action(cx.listener(Self::on_go_back))
            .on_action(cx.listener(Self::on_refresh))
            .on_action(cx.listener(Self::on_focus_list))
            .on_action(cx.listener(Self::on_focus_record))
            .on_action(cx.listener(Self::on_fail_next_save))
            .on_action(|_: &NewWindow, _, cx| crate::app::open_workspace_window(None, cx))
            .on_action(|_: &UseSystemTheme, window, cx| {
                set_theme(ThemePreference::System, Some(window), cx)
            })
            .on_action(|_: &UseLightTheme, window, cx| {
                set_theme(ThemePreference::Light, Some(window), cx)
            })
            .on_action(|_: &UseDarkTheme, window, cx| {
                set_theme(ThemePreference::Dark, Some(window), cx)
            })
            .on_action(|_: &Quit, _, cx| cx.quit())
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.font_family.clone())
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(self.render_rail(cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.render_top_bar(cx))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_h_0()
                                    .items_stretch()
                                    .when(show_navigator, |e| {
                                        e.child(
                                            div()
                                                .when(!narrow, |d| {
                                                    d.w(px(NAVIGATOR_WIDTH)).flex_none()
                                                })
                                                .when(narrow, |d| d.flex_1())
                                                .h_full()
                                                .border_r_1()
                                                .border_color(theme.border)
                                                .bg(theme.background)
                                                .child(self.render_navigator()),
                                        )
                                    })
                                    .when(show_record, |e| {
                                        e.child(self.render_record_area(narrow, cx))
                                    }),
                            ),
                    ),
            )
            .child(self.render_status_bar(cx))
    }
}
