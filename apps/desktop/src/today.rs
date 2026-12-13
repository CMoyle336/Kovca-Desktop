//! Today: overdue, due-today, and upcoming tasks plus recently changed deals.

use std::collections::HashMap;
use std::sync::Arc;

use crm_core::dates::format_date_long;
use crm_core::record::{Agenda, RecordRow, TaskItem};
use crm_core::view_model::list_cells;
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
use crate::ui::{NavigatorEvent, due_chip, empty_state, section_label};

#[derive(Clone, Debug, PartialEq)]
enum Item {
    Task(TaskItem),
    Deal(RecordRow),
}

impl Item {
    fn rref(&self) -> &RecordRef {
        match self {
            Item::Task(task) => &task.rref,
            Item::Deal(row) => &row.record.rref,
        }
    }

    /// What Enter opens: a task's related record when it has one.
    fn target(&self) -> &RecordRef {
        match self {
            Item::Task(task) => task.related.as_ref().map(|r| &r.rref).unwrap_or(&task.rref),
            Item::Deal(row) => &row.record.rref,
        }
    }
}

struct Group {
    label: &'static str,
    range: std::ops::Range<usize>,
    empty: Option<&'static str>,
}

pub struct TodayView {
    session: Entity<Session>,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    agenda: Option<Arc<Agenda>>,
    items: Vec<Item>,
    groups: Vec<Group>,
    selected: Option<RecordRef>,
    /// Completion toggles shown before the write commits.
    pending: HashMap<RecordRef, bool>,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<NavigatorEvent> for TodayView {}

impl Focusable for TodayView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TodayView {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&session, |this, session, cx| {
                let agenda = session.read(cx).cached_agenda();
                if agenda != this.agenda {
                    this.set_agenda(agenda, cx);
                }
            }),
            cx.subscribe(&session, |this, _, event, cx| {
                if matches!(event, SessionEvent::DayChanged) {
                    this.reload(cx);
                }
            }),
        ];
        let mut this = Self {
            session: session.clone(),
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            agenda: None,
            items: Vec::new(),
            groups: Vec::new(),
            selected: None,
            pending: HashMap::new(),
            error: None,
            _subscriptions: subscriptions,
        };
        let cached = session.read(cx).cached_agenda();
        match cached {
            Some(agenda) => this.set_agenda(Some(agenda), cx),
            None => this.reload(cx),
        }
        this
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let task = self
            .session
            .update(cx, |session, cx| session.fetch_agenda(cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| match result {
                Ok(agenda) => {
                    this.error = None;
                    this.set_agenda(Some(agenda), cx);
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

    fn set_agenda(&mut self, agenda: Option<Arc<Agenda>>, cx: &mut Context<Self>) {
        self.agenda = agenda;
        self.items.clear();
        self.groups.clear();
        if let Some(agenda) = self.agenda.clone() {
            let mut push = |label, items: &mut dyn Iterator<Item = Item>, empty| {
                let start = self.items.len();
                self.items.extend(items);
                self.groups.push(Group {
                    label,
                    range: start..self.items.len(),
                    empty,
                });
            };
            push(
                "Overdue",
                &mut agenda.overdue.iter().cloned().map(Item::Task),
                None,
            );
            push(
                "Due today",
                &mut agenda.due_today.iter().cloned().map(Item::Task),
                Some("Nothing due today."),
            );
            push(
                "Next 14 days",
                &mut agenda.upcoming.iter().cloned().map(Item::Task),
                Some("Nothing scheduled in the next two weeks."),
            );
            push(
                "Recently changed deals",
                &mut agenda.recent_deals.iter().cloned().map(Item::Deal),
                Some("No open deals."),
            );
        }
        // Drop optimistic state once the agenda reflects it.
        let items = &self.items;
        self.pending.retain(|rref, done| {
            items.iter().any(|item| match item {
                Item::Task(task) => task.rref == *rref && task.completed != *done,
                Item::Deal(_) => false,
            })
        });
        if self
            .selected
            .as_ref()
            .is_some_and(|s| !self.items.iter().any(|i| i.rref() == s))
        {
            self.selected = None;
        }
        cx.notify();
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.items.iter().position(|item| item.rref() == selected)
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(ix) else {
            return;
        };
        self.selected = Some(item.rref().clone());
        self.scroll.scroll_to_item(self.child_index(ix));
        cx.emit(NavigatorEvent::Preview(item.target().clone()));
        cx.notify();
    }

    /// Children of the scroll container interleave group headers with items.
    fn child_index(&self, item_ix: usize) -> usize {
        let mut child = 1; // page header
        for group in &self.groups {
            child += 1;
            if group.range.contains(&item_ix) {
                return child + (item_ix - group.range.start);
            }
            child += group.range.len().max(usize::from(group.empty.is_some()));
        }
        child
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        let next = self
            .selected_index()
            .map_or(0, |ix| (ix + 1).min(self.items.len().saturating_sub(1)));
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
        self.select(self.items.len().saturating_sub(1), cx);
    }

    fn open_selected(&mut self, _: &OpenSelected, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.selected_index().and_then(|ix| self.items.get(ix)) {
            cx.emit(NavigatorEvent::Open(item.target().clone()));
        }
    }

    fn toggle_selected(&mut self, _: &ToggleDone, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Item::Task(task)) = self
            .selected_index()
            .and_then(|ix| self.items.get(ix))
            .cloned()
        {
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

    pub fn set_done(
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

    fn render_task(&self, ix: usize, task: &TaskItem, cx: &mut Context<Self>) -> AnyElement {
        let today = self.session.read(cx).today();
        let done = self.is_done(task);
        let selected = self.selected.as_ref() == Some(&task.rref);
        let theme = cx.theme();
        let entity = cx.entity().downgrade();
        let checkbox_task = task.clone();
        h_flex()
            .id(SharedString::from(format!("today-{}", task.rref.id)))
            .test_support()
            .role(Role::ListItem)
            .aria_label(SharedString::from(task.subject.clone()))
            .gap_3()
            .px_3()
            .py_2()
            .rounded(theme.radius)
            .border_l_2()
            .border_color(gpui_kit::transparent_black())
            .when(selected, |row| {
                row.bg(theme.list_active)
                    .border_color(theme.list_active_border)
            })
            .hover(|row| row.bg(theme.list_hover))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.select(ix, cx);
                this.focus_handle.focus(window, cx);
                if event.click_count() > 1
                    && let Some(item) = this.items.get(ix)
                {
                    cx.emit(NavigatorEvent::Open(item.target().clone()));
                }
            }))
            .child(
                Checkbox::new(SharedString::from(format!("today-done-{}", task.rref.id)))
                    .checked(done)
                    .accessibility_label(SharedString::from(format!("Complete {}", task.subject)))
                    .on_click(move |checked, window, cx| {
                        let task = checkbox_task.clone();
                        entity
                            .update(cx, |this, cx| this.set_done(task, *checked, window, cx))
                            .ok();
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .truncate()
                            .when(done, |d| {
                                d.line_through().text_color(theme.muted_foreground)
                            })
                            .child(task.subject.clone()),
                    )
                    .children(task.related.as_ref().map(|related| {
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(related.name.clone())
                    })),
            )
            .child(due_chip(task, today, cx))
            .into_any_element()
    }

    fn render_deal(&self, ix: usize, row: &RecordRow, cx: &mut Context<Self>) -> AnyElement {
        let session = self.session.read(cx);
        let describe = session.describe(&ObjectApiName::opportunity()).cloned();
        let account = describe
            .as_ref()
            .and_then(|d| d.reference_field_to("Account"))
            .and_then(|f| row.reference_label(&f.api_name))
            .map(|l| l.name.clone());
        let cells = describe.map(|d| list_cells(&d, row)).unwrap_or_default();
        let selected = self.selected.as_ref() == Some(&row.record.rref);
        let theme = cx.theme();
        h_flex()
            .id(SharedString::from(format!("today-{}", row.record.rref.id)))
            .test_support()
            .role(Role::ListItem)
            .aria_label(SharedString::from(row.record.name.clone()))
            .gap_3()
            .px_3()
            .py_2()
            .rounded(theme.radius)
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
                    && let Some(item) = this.items.get(ix)
                {
                    cx.emit(NavigatorEvent::Open(item.target().clone()));
                }
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().truncate().child(row.record.name.clone()))
                    .children(account.map(|name| {
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(name)
                    })),
            )
            .child(
                v_flex()
                    .flex_none()
                    .items_end()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .children(
                        cells
                            .into_iter()
                            .take(2)
                            .map(|cell| div().child(cell.display)),
                    ),
            )
            .into_any_element()
    }
}

impl Render for TodayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = window;
        let session = self.session.read(cx);
        let today = session.today();
        let user = session.profile().user_name.clone();
        let theme = cx.theme().clone();
        let counts = self
            .agenda
            .as_ref()
            .map(|a| (a.overdue.len(), a.due_today.len(), a.upcoming.len()));

        let mut children: Vec<AnyElement> = Vec::new();
        children.push(
            v_flex()
                .gap_1()
                .px_3()
                .pt_4()
                .pb_2()
                .child(div().text_xl().font_semibold().child("Today"))
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!("{} · {}", format_date_long(today), user)),
                )
                .children(counts.map(|(overdue, due, upcoming)| {
                    h_flex()
                        .gap_3()
                        .pt_1()
                        .text_xs()
                        .child(
                            div()
                                .text_color(if overdue > 0 {
                                    theme.danger
                                } else {
                                    theme.muted_foreground
                                })
                                .child(format!("{overdue} overdue")),
                        )
                        .child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child(format!("{due} due today")),
                        )
                        .child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child(format!("{upcoming} upcoming")),
                        )
                }))
                .into_any_element(),
        );

        let groups: Vec<_> = self
            .groups
            .iter()
            .map(|g| (g.label, g.range.clone(), g.empty))
            .collect();
        for (label, range, empty) in groups {
            if range.is_empty() && empty.is_none() {
                children.push(div().into_any_element());
                continue;
            }
            children.push(
                section_label(format!("{label} ({})", range.len()), cx)
                    .px_3()
                    .pt_4()
                    .pb_1()
                    .into_any_element(),
            );
            if range.is_empty() {
                if let Some(empty) = empty {
                    children.push(
                        div()
                            .px_3()
                            .py_1()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(empty)
                            .into_any_element(),
                    );
                }
                continue;
            }
            for ix in range {
                let element = match self.items[ix].clone() {
                    Item::Task(task) => self.render_task(ix, &task, cx),
                    Item::Deal(row) => self.render_deal(ix, &row, cx),
                };
                children.push(element);
            }
        }

        v_flex()
            .id("today")
            .key_context(NAVIGATOR_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_first))
            .on_action(cx.listener(Self::select_last))
            .on_action(cx.listener(Self::open_selected))
            .on_action(cx.listener(Self::toggle_selected))
            .size_full()
            .child(match (&self.agenda, &self.error) {
                (None, Some(error)) => empty_state(
                    IconName::TriangleAlert,
                    "Couldn’t load Today",
                    error.clone(),
                    cx,
                )
                .into_any_element(),
                (None, None) => div().into_any_element(),
                (Some(_), _) => v_flex()
                    .id("today-scroll")
                    .size_full()
                    .px_2()
                    .pb_4()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(children)
                    .into_any_element(),
            })
    }
}
