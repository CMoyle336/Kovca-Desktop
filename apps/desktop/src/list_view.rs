//! A virtualized list of one object's records. Each object keeps its own
//! list view, so selection and scroll position survive switching sections.

use std::collections::HashMap;
use std::sync::Arc;

use crm_core::metadata::ObjectDescribe;
use crm_core::record::{RecordRow, TaskItem};
use crm_core::view_model::{Cell, list_cells, task_item};
use crm_core::{ObjectApiName, RecordRef};
use gpui_kit::assets::IconName;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::actions::{
    NAVIGATOR_CONTEXT, OpenSelected, SelectFirst, SelectLast, SelectNext, SelectPrevious,
    ToggleDone,
};
use crate::session::{Session, SessionEvent};
use crate::ui::{NavigatorEvent, due_chip, empty_state};

const ROW_HEIGHT: f32 = 52.;

struct Row {
    rref: RecordRef,
    title: SharedString,
    subtitle: Option<SharedString>,
    cells: Vec<Cell>,
    task: Option<TaskItem>,
}

pub struct ListView {
    session: Entity<Session>,
    describe: Arc<ObjectDescribe>,
    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
    source: Option<Arc<Vec<RecordRow>>>,
    rows: Vec<Row>,
    selected: Option<RecordRef>,
    pending: HashMap<RecordRef, bool>,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<NavigatorEvent> for ListView {}

impl Focusable for ListView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ListView {
    pub fn new(
        session: Entity<Session>,
        describe: Arc<ObjectDescribe>,
        cx: &mut Context<Self>,
    ) -> Self {
        let object = describe.api_name.clone();
        let subscriptions = vec![cx.subscribe(&session, move |this, session, event, cx| {
            if let SessionEvent::Changed(changes) = event
                && changes.objects.contains(&object)
            {
                let rows = session.read(cx).cached_list(&object);
                if rows.is_some() && rows != this.source {
                    this.set_rows(rows, cx);
                }
            }
        })];
        let mut this = Self {
            session: session.clone(),
            describe,
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            source: None,
            rows: Vec::new(),
            selected: None,
            pending: HashMap::new(),
            error: None,
            _subscriptions: subscriptions,
        };
        match session.read(cx).cached_list(&this.describe.api_name) {
            Some(rows) => this.set_rows(Some(rows), cx),
            None => this.reload(cx),
        }
        this
    }

    pub fn object(&self) -> &ObjectApiName {
        &self.describe.api_name
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let object = self.describe.api_name.clone();
        let task = self
            .session
            .update(cx, |session, cx| session.fetch_list(object, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| match result {
                Ok(rows) => {
                    this.error = None;
                    this.set_rows(Some(rows), cx);
                }
                Err(error) => {
                    this.error = Some(error.user_message());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn set_rows(&mut self, source: Option<Arc<Vec<RecordRow>>>, cx: &mut Context<Self>) {
        let describe = &self.describe;
        let is_task = describe.status_field().is_some() && describe.field("ActivityDate").is_some();
        let account_field = describe
            .reference_field_to("Account")
            .map(|f| f.api_name.clone());
        self.rows = source
            .iter()
            .flat_map(|rows| rows.iter())
            .map(|row| {
                let task = is_task.then(|| task_item(describe, row));
                let subtitle = match &task {
                    Some(task) => task.related.as_ref().map(|r| r.name.clone().into()),
                    None => account_field
                        .as_deref()
                        .filter(|f| *f != describe.name_field)
                        .and_then(|f| row.reference_label(f))
                        .map(|l| l.name.clone().into()),
                };
                Row {
                    rref: row.record.rref.clone(),
                    title: row.record.name.clone().into(),
                    subtitle,
                    cells: list_cells(describe, row),
                    task,
                }
            })
            .collect();
        self.source = source;
        let rows = &self.rows;
        self.pending.retain(|rref, done| {
            rows.iter()
                .any(|r| r.rref == *rref && r.task.as_ref().is_some_and(|t| t.completed != *done))
        });
        cx.notify();
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.rows.iter().position(|row| row.rref == *selected)
    }

    /// Selects a record if it is in the list; used to follow the open tab.
    pub fn reveal(&mut self, rref: &RecordRef, cx: &mut Context<Self>) {
        if let Some(ix) = self.rows.iter().position(|row| row.rref == *rref) {
            self.selected = Some(rref.clone());
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(ix) else {
            return;
        };
        self.selected = Some(row.rref.clone());
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.emit(NavigatorEvent::Preview(row.rref.clone()));
        cx.notify();
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        let next = self
            .selected_index()
            .map_or(0, |ix| (ix + 1).min(self.rows.len().saturating_sub(1)));
        self.select(next, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        let prev = self.selected_index().map_or(0, |ix| ix.saturating_sub(1));
        self.select(prev, cx);
    }

    fn select_first(&mut self, _: &SelectFirst, _: &mut Window, cx: &mut Context<Self>) {
        self.select(0, cx);
    }

    fn select_last(&mut self, _: &SelectLast, _: &mut Window, cx: &mut Context<Self>) {
        self.select(self.rows.len().saturating_sub(1), cx);
    }

    fn open_selected(&mut self, _: &OpenSelected, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.selected_index().and_then(|ix| self.rows.get(ix)) {
            cx.emit(NavigatorEvent::Open(row.rref.clone()));
        }
    }

    fn toggle_selected(&mut self, _: &ToggleDone, window: &mut Window, cx: &mut Context<Self>) {
        let task = self
            .selected_index()
            .and_then(|ix| self.rows.get(ix))
            .and_then(|row| row.task.clone());
        if let Some(task) = task {
            let done = !self.is_done(&task);
            self.set_done(task, done, window, cx);
        }
    }

    fn is_done(&self, task: &TaskItem) -> bool {
        self.pending
            .get(&task.rref)
            .copied()
            .unwrap_or(task.completed)
    }

    fn set_done(
        &mut self,
        task: TaskItem,
        done: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending.insert(task.rref.clone(), done);
        cx.notify();
        let rref = task.rref.clone();
        let write = self
            .session
            .update(cx, |session, cx| session.set_task_completed(task, done, cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = write.await;
            this.update_in(cx, |this, window, cx| {
                if let Err(error) = result {
                    this.pending.remove(&rref);
                    window.push_notification(
                        Notification::error(error.user_message()).title("Task not updated"),
                        cx,
                    );
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let row = &self.rows[ix];
        let today = self.session.read(cx).today();
        let theme = cx.theme();
        let selected = self.selected.as_ref() == Some(&row.rref);
        let done = row.task.as_ref().map(|t| self.is_done(t));
        let entity = cx.entity().downgrade();
        let mut cells: Vec<&Cell> = row.cells.iter().collect();
        if row.task.is_some() {
            cells.clear();
        }
        h_flex()
            .id(SharedString::from(format!("row-{}", row.rref.id)))
            .test_support()
            .role(Role::ListItem)
            .aria_label(row.title.clone())
            .h(px(ROW_HEIGHT))
            .w_full()
            .gap_3()
            .px_3()
            .border_l_2()
            .border_color(gpui_kit::transparent_black())
            .when(selected, |r| {
                r.bg(theme.list_active)
                    .border_color(theme.list_active_border)
            })
            .hover(|r| r.bg(theme.list_hover))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.select(ix, cx);
                this.focus_handle.focus(window, cx);
                if event.click_count() > 1
                    && let Some(row) = this.rows.get(ix)
                {
                    cx.emit(NavigatorEvent::Open(row.rref.clone()));
                }
            }))
            .children(row.task.clone().map(|task| {
                Checkbox::new(SharedString::from(format!("list-done-{}", task.rref.id)))
                    .checked(done.unwrap_or(false))
                    .accessibility_label(SharedString::from(format!("Complete {}", task.subject)))
                    .on_click(move |checked, window, cx| {
                        let task = task.clone();
                        entity
                            .update(cx, |this, cx| this.set_done(task, *checked, window, cx))
                            .ok();
                    })
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .truncate()
                            .when(done == Some(true), |d| {
                                d.line_through().text_color(theme.muted_foreground)
                            })
                            .child(row.title.clone()),
                    )
                    .children(row.subtitle.clone().map(|s| {
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(s)
                    })),
            )
            .children(row.task.as_ref().map(|task| due_chip(task, today, cx)))
            .when(!cells.is_empty(), |r| {
                r.child(
                    v_flex()
                        .flex_none()
                        .max_w(px(180.))
                        .items_end()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .children(
                            cells
                                .into_iter()
                                .take(2)
                                .map(|cell| div().truncate().child(cell.display.clone())),
                        ),
                )
            })
            .into_any_element()
    }
}

impl Render for ListView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.rows.len();
        let header =
            h_flex()
                .justify_between()
                .items_end()
                .px_3()
                .pt_4()
                .pb_2()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    div()
                        .text_xl()
                        .font_semibold()
                        .child(self.describe.label_plural.clone()),
                )
                .child(div().text_xs().text_color(theme.muted_foreground).child(
                    match self.source {
                        Some(_) => format!("{count} records"),
                        None => "Loading…".to_owned(),
                    },
                ));
        let body = if let Some(error) = &self.error {
            empty_state(
                IconName::TriangleAlert,
                "Couldn’t load this list",
                error.clone(),
                cx,
            )
            .into_any_element()
        } else if self.source.is_some() && self.rows.is_empty() {
            empty_state(
                crate::ui::object_icon(&self.describe.api_name),
                format!("No {}", self.describe.label_plural.to_lowercase()),
                "Records you can see will appear here.",
                cx,
            )
            .into_any_element()
        } else {
            uniform_list(
                SharedString::from(format!("list-{}", self.describe.api_name)),
                count,
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    range.map(|ix| this.render_row(ix, cx)).collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .into_any_element()
        };
        v_flex()
            .id(SharedString::from(format!(
                "navigator-{}",
                self.describe.api_name
            )))
            .key_context(NAVIGATOR_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_first))
            .on_action(cx.listener(Self::select_last))
            .on_action(cx.listener(Self::open_selected))
            .on_action(cx.listener(Self::toggle_selected))
            .size_full()
            .child(header)
            .child(body)
    }
}
