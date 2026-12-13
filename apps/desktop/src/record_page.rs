//! A record page: highlights, inline editing for every writable field, notes,
//! linked tasks, activity history, and related lists.
//!
//! Edits stay in the editors until saved. Background refreshes update fields
//! the user has not touched and leave edited fields alone.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use chrono::{DateTime, Local, Utc};
use crm_core::dates::{format_date_long, parse_date_input};
use crm_core::record::{Activity, ActivityKind, RecordDetail, RecordLabel, RecordRow, TaskItem};
use crm_core::update::{FieldEdit, RecordUpdate};
use crm_core::validation::parse_field_input;
use crm_core::value::FieldValue;
use crm_core::view_model::{EditorKind, FieldView, RecordView, list_cells, record_view};
use crm_core::{CrmError, RecordRef, Revision};
use gpui_kit::assets::IconName;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IndexPath, Sizable as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::actions::{CancelEdits, FocusNewTask, FocusNote, RECORD_CONTEXT, SaveRecord};
use crate::session::{Session, SessionEvent, mentions_any};
use crate::ui::{due_chip, empty_state, hint, object_icon, section_label};

const RELATED_PREVIEW_ROWS: usize = 8;
/// How long the inline "Saved locally" confirmation stays up.
const SAVED_NOTICE: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageEvent {
    /// Follow a relationship.
    OpenRecord(RecordRef),
    /// The page gained or lost unsaved edits.
    DirtyChanged(bool),
    /// The record's title is known or changed.
    TitleChanged,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChoiceItem {
    value: SharedString,
    label: SharedString,
}

impl SelectItem for ChoiceItem {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &SharedString {
        &self.value
    }
}

enum Control {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
    Choice(Entity<SelectState<Vec<ChoiceItem>>>),
}

struct FieldEditor {
    field: FieldView,
    control: Control,
}

impl FieldEditor {
    fn text(&self, cx: &App) -> String {
        match &self.control {
            Control::Line(state) => state.read(cx).value().to_string(),
            Control::Area(state) => state.read(cx).value().to_string(),
            Control::Choice(state) => state
                .read(cx)
                .selected_value()
                .map(|v| v.to_string())
                .unwrap_or_default(),
        }
    }

    fn is_dirty(&self, cx: &App) -> bool {
        let text = self.text(cx);
        match self.control {
            Control::Area(_) => text.trim_end() != self.field.input_text.trim_end(),
            _ => text.trim() != self.field.input_text.trim(),
        }
    }

    fn set_text(&self, text: &str, window: &mut Window, cx: &mut App) {
        match &self.control {
            Control::Line(state) => {
                state.update(cx, |s, cx| s.set_value(text.to_owned(), window, cx))
            }
            Control::Area(state) => {
                state.update(cx, |s, cx| s.set_value(text.to_owned(), window, cx))
            }
            Control::Choice(state) => state.update(cx, |s, cx| {
                s.set_items(choice_items(&self.field), window, cx);
                s.set_selected_value(&SharedString::from(text.to_owned()), window, cx);
            }),
        }
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        match &self.control {
            Control::Line(state) => state.update(cx, |s, cx| s.focus(window, cx)),
            Control::Area(state) => state.update(cx, |s, cx| s.focus(window, cx)),
            Control::Choice(state) => state.update(cx, |s, cx| s.focus(window, cx)),
        }
    }
}

fn choice_items(field: &FieldView) -> Vec<ChoiceItem> {
    let mut items: Vec<ChoiceItem> = Vec::new();
    if !field.required {
        items.push(ChoiceItem {
            value: SharedString::default(),
            label: "None".into(),
        });
    }
    items.extend(field.options.iter().map(|option| ChoiceItem {
        value: option.value.clone().into(),
        label: option.label.clone().into(),
    }));
    // A stored value the org no longer allows stays visible instead of vanishing.
    let current = field.input_text.as_str();
    if !current.is_empty() && !field.options.iter().any(|o| o.value == current) {
        items.push(ChoiceItem {
            value: current.to_owned().into(),
            label: format!("{current} (no longer available)").into(),
        });
    }
    items
}

#[derive(Clone, Debug, PartialEq)]
enum Load {
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
enum SaveState {
    Idle,
    Saving,
    Saved(DateTime<Local>),
    Invalid(String),
    /// Another save changed the record after editing began.
    Conflict,
    Failed {
        message: String,
        retryable: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
enum ComposerState {
    Idle,
    Saving,
    Done(String),
    Failed(String),
}

pub struct RecordPage {
    session: Entity<Session>,
    rref: RecordRef,
    title: SharedString,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    load: Load,
    detail: Option<Arc<RecordDetail>>,
    view: Option<RecordView>,
    editors: Vec<FieldEditor>,
    errors: BTreeMap<String, String>,
    save_state: SaveState,
    /// The revision edits were made against, set by the first edit.
    draft_base: Option<Revision>,
    was_dirty: bool,
    note: Entity<TextareaState>,
    note_state: ComposerState,
    task_subject: Entity<InputState>,
    task_due: Entity<InputState>,
    task_state: ComposerState,
    task_errors: BTreeMap<String, String>,
    pending_tasks: HashMap<RecordRef, bool>,
    generation: u64,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PageEvent> for RecordPage {}

impl Focusable for RecordPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl RecordPage {
    pub fn new(
        session: Entity<Session>,
        rref: RecordRef,
        title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let note = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 10)
                .placeholder("Add a note. Ctrl+Enter adds it.")
        });
        let task_subject = cx
            .new(|cx| InputState::new(window, cx).placeholder("New task, e.g. Send revised terms"));
        let task_due =
            cx.new(|cx| InputState::new(window, cx).placeholder("Due: tomorrow, fri, 1/15"));
        let mut subscriptions = vec![
            cx.subscribe_in(&session, window, |this, _, event, window, cx| match event {
                SessionEvent::Changed(changes) => {
                    let affected = changes.touches(&this.rref)
                        || this
                            .detail
                            .as_ref()
                            .is_some_and(|d| mentions_any(d, changes));
                    if affected {
                        this.reload(window, cx);
                    }
                }
                SessionEvent::DayChanged => cx.notify(),
            }),
            cx.subscribe_in(
                &note,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => this.add_note(window, cx),
                    InputEvent::Change => {
                        if matches!(
                            this.note_state,
                            ComposerState::Done(_) | ComposerState::Failed(_)
                        ) {
                            this.note_state = ComposerState::Idle;
                            cx.notify();
                        }
                    }
                    _ => {}
                },
            ),
        ];
        for input in [&task_subject, &task_due] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.create_task(window, cx),
                    InputEvent::Change => {
                        this.task_errors.clear();
                        if matches!(
                            this.task_state,
                            ComposerState::Done(_) | ComposerState::Failed(_)
                        ) {
                            this.task_state = ComposerState::Idle;
                        }
                        cx.notify();
                    }
                    _ => {}
                },
            ));
        }
        let cached = session.read(cx).cached_detail(&rref);
        let mut this = Self {
            session,
            title: title.unwrap_or_default().into(),
            rref,
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            load: Load::Loading,
            detail: None,
            view: None,
            editors: Vec::new(),
            errors: BTreeMap::new(),
            save_state: SaveState::Idle,
            draft_base: None,
            was_dirty: false,
            note,
            note_state: ComposerState::Idle,
            task_subject,
            task_due,
            task_state: ComposerState::Idle,
            task_errors: BTreeMap::new(),
            pending_tasks: HashMap::new(),
            generation: 0,
            _subscriptions: subscriptions,
        };
        if let Some(detail) = cached {
            this.apply_detail(detail, window, cx);
        }
        this.reload(window, cx);
        this
    }

    pub fn rref(&self) -> &RecordRef {
        &self.rref
    }

    pub fn title(&self) -> SharedString {
        self.title.clone()
    }

    pub fn label(&self) -> RecordLabel {
        RecordLabel {
            rref: self.rref.clone(),
            name: self.title.to_string(),
        }
    }

    pub fn scroll_offset(&self) -> Point<Pixels> {
        self.scroll.offset()
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        self.editors.iter().any(|e| e.is_dirty(cx))
            || !self.note.read(cx).value().trim().is_empty()
            || !self.task_subject.read(cx).value().trim().is_empty()
    }

    fn dirty_fields(&self, cx: &App) -> usize {
        self.editors.iter().filter(|e| e.is_dirty(cx)).count()
    }

    /// Fetches the latest detail in the background and applies it in place.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let rref = self.rref.clone();
        let task = self
            .session
            .update(cx, |session, cx| session.fetch_detail(rref, cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok(detail) => {
                        if this.detail.as_ref() != Some(&detail) {
                            this.apply_detail(detail, window, cx);
                        }
                    }
                    Err(error) => {
                        if this.detail.is_none() || matches!(error, CrmError::NotFound(_)) {
                            this.load = Load::Failed(error.user_message());
                            cx.notify();
                        }
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn apply_detail(
        &mut self,
        detail: Arc<RecordDetail>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = record_view(&detail.describe, &detail.row);
        let title_changed = self.title.as_ref() != view.title;
        self.title = view.title.clone().into();

        let mut editors = std::mem::take(&mut self.editors);
        let mut next = Vec::new();
        for field in view.editable_fields() {
            match editors
                .iter()
                .position(|e| e.field.api_name == field.api_name)
            {
                Some(ix) => {
                    let mut editor = editors.swap_remove(ix);
                    let keep_edit = editor.is_dirty(cx);
                    let options_changed = editor.field.options != field.options;
                    editor.field = field.clone();
                    if !keep_edit || options_changed {
                        let text = if keep_edit {
                            editor.text(cx)
                        } else {
                            field.input_text.clone()
                        };
                        editor.set_text(&text, window, cx);
                    }
                    next.push(editor);
                }
                None => next.push(self.build_editor(field.clone(), window, cx)),
            }
        }
        self.editors = next;
        self.load = Load::Ready;
        self.detail = Some(detail.clone());
        self.view = Some(view);
        if !self.editors.iter().any(|e| e.is_dirty(cx)) {
            self.draft_base = None;
        }
        self.pending_tasks.retain(|rref, done| {
            detail
                .tasks
                .iter()
                .any(|t| t.rref == *rref && t.completed != *done)
        });
        self.session
            .update(cx, |session, cx| session.note_opened(self.label(), cx));
        if title_changed {
            cx.emit(PageEvent::TitleChanged);
        }
        self.dirty_check(cx);
        cx.notify();
    }

    fn build_editor(
        &mut self,
        field: FieldView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FieldEditor {
        let control = match field.editor {
            EditorKind::Choice => {
                let items = choice_items(&field);
                let selected = items
                    .iter()
                    .position(|item| item.value.as_ref() == field.input_text)
                    .map(|ix| IndexPath::default().row(ix));
                let state = cx.new(|cx| SelectState::new(items, selected, window, cx));
                self._subscriptions.push(cx.subscribe_in(
                    &state,
                    window,
                    |this, _, _: &SelectEvent<Vec<ChoiceItem>>, _, cx| this.edited(cx),
                ));
                Control::Choice(state)
            }
            EditorKind::MultiLine => {
                let state = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .auto_grow(2, 8)
                        .default_value(field.input_text.clone())
                });
                self._subscriptions.push(cx.subscribe_in(
                    &state,
                    window,
                    |this, _, event: &InputEvent, window, cx| match event {
                        InputEvent::Change => this.edited(cx),
                        InputEvent::PressEnter {
                            secondary: true, ..
                        } => this.save(window, cx),
                        _ => {}
                    },
                ));
                Control::Area(state)
            }
            EditorKind::SingleLine | EditorKind::Date | EditorKind::Amount | EditorKind::None => {
                let placeholder = match field.editor {
                    EditorKind::Date => "e.g. 2027-01-15, fri, +2w",
                    EditorKind::Amount => "0.00",
                    _ => "",
                };
                let state = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .default_value(field.input_text.clone())
                });
                self._subscriptions.push(cx.subscribe_in(
                    &state,
                    window,
                    |this, _, event: &InputEvent, window, cx| match event {
                        InputEvent::Change => this.edited(cx),
                        InputEvent::PressEnter { .. } => this.save(window, cx),
                        _ => {}
                    },
                ));
                Control::Line(state)
            }
        };
        FieldEditor { field, control }
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        let dirty_now: Vec<String> = self
            .editors
            .iter()
            .filter(|e| e.is_dirty(cx))
            .map(|e| e.field.api_name.clone())
            .collect();
        self.errors.retain(|field, _| dirty_now.contains(field));
        if !dirty_now.is_empty() && self.draft_base.is_none() {
            self.draft_base = self.detail.as_ref().map(|d| d.record().revision);
        }
        if matches!(self.save_state, SaveState::Saved(_) | SaveState::Invalid(_)) {
            self.save_state = SaveState::Idle;
        }
        self.dirty_check(cx);
        cx.notify();
    }

    fn dirty_check(&mut self, cx: &mut Context<Self>) {
        let dirty = self.dirty_fields(cx) > 0;
        if dirty != self.was_dirty {
            self.was_dirty = dirty;
            cx.emit(PageEvent::DirtyChanged(dirty));
        }
    }

    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.save_state == SaveState::Saving {
            return;
        }
        let Some(detail) = self.detail.clone() else {
            return;
        };
        let session = self.session.read(cx);
        let today = session.today();
        let default_currency = session.profile().default_currency.clone();
        let base = self.draft_base.unwrap_or(detail.record().revision);
        let mut update = RecordUpdate::new(self.rref.clone(), base);
        let mut errors = BTreeMap::new();
        for editor in self.editors.iter().filter(|e| e.is_dirty(cx)) {
            let Some(field) = detail.describe.field(&editor.field.api_name) else {
                continue;
            };
            let currency = match &editor.field.value {
                Some(FieldValue::Currency(money)) => money.currency().clone(),
                _ => default_currency.clone(),
            };
            match parse_field_input(field, &editor.text(cx), today, &currency) {
                Ok(FieldEdit::Set(value)) => update = update.set(field.api_name.clone(), value),
                Ok(FieldEdit::Clear) => update = update.clear(field.api_name.clone()),
                Ok(FieldEdit::Unchanged) => {}
                Err(error) => {
                    errors.insert(error.field.clone(), error.message());
                }
            }
        }
        if !errors.is_empty() {
            self.show_field_errors(errors, window, cx);
            return;
        }
        if update.is_empty() {
            return;
        }
        self.save_state = SaveState::Saving;
        cx.notify();
        let task = self
            .session
            .update(cx, |session, cx| session.save(detail, update, cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| this.finish_save(result, window, cx))
                .ok();
        })
        .detach();
    }

    fn show_field_errors(
        &mut self,
        errors: BTreeMap<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let summary = if errors.len() == 1 {
            errors.values().next().cloned().unwrap_or_default()
        } else {
            format!("Fix {} fields, then save again.", errors.len())
        };
        if let Some(first) = self
            .editors
            .iter()
            .find(|e| errors.contains_key(&e.field.api_name))
        {
            first.focus(window, cx);
        }
        self.errors = errors;
        self.save_state = SaveState::Invalid(summary);
        cx.notify();
    }

    fn finish_save(
        &mut self,
        result: Result<crm_core::Record, CrmError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(record) => {
                self.errors.clear();
                self.draft_base = None;
                let saved_at = Local::now();
                self.save_state = SaveState::Saved(saved_at);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SAVED_NOTICE).await;
                    this.update(cx, |this, cx| {
                        if this.save_state == SaveState::Saved(saved_at) {
                            this.save_state = SaveState::Idle;
                            cx.notify();
                        }
                    })
                    .ok();
                })
                .detach();
                if let Some(detail) = self.detail.clone() {
                    let mut next = (*detail).clone();
                    next.row.record = record.redacted(&detail.describe);
                    self.apply_detail(Arc::new(next), window, cx);
                }
            }
            Err(CrmError::Validation(errors)) => {
                let errors = errors
                    .into_iter()
                    .map(|e| (e.field.clone(), e.message()))
                    .collect();
                self.show_field_errors(errors, window, cx);
            }
            Err(CrmError::StaleRevision { .. }) => {
                self.save_state = SaveState::Conflict;
                self.reload(window, cx);
            }
            Err(error) => {
                self.save_state = SaveState::Failed {
                    message: error.user_message(),
                    retryable: error.is_retryable(),
                };
            }
        }
        cx.notify();
    }

    /// Keep the user's edits and save them over the latest version.
    fn overwrite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.draft_base = self.detail.as_ref().map(|d| d.record().revision);
        self.save_state = SaveState::Idle;
        self.save(window, cx);
    }

    pub fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for editor in &self.editors {
            let text = editor.field.input_text.clone();
            editor.set_text(&text, window, cx);
        }
        self.errors.clear();
        self.draft_base = None;
        self.save_state = SaveState::Idle;
        self.dirty_check(cx);
        cx.notify();
    }

    fn cancel(&mut self, _: &CancelEdits, window: &mut Window, cx: &mut Context<Self>) {
        if self.dirty_fields(cx) == 0 {
            cx.propagate();
            return;
        }
        let page = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let page = page.clone();
            alert
                .title("Discard unsaved changes?")
                .description("Your edits to this record will be lost.")
                .ok_text("Discard changes")
                .cancel_text("Keep editing")
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    page.update(cx, |page, cx| page.discard(window, cx)).ok();
                    true
                })
        });
    }

    fn save_action(&mut self, _: &SaveRecord, window: &mut Window, cx: &mut Context<Self>) {
        self.save(window, cx);
    }

    fn focus_note(&mut self, _: &FocusNote, window: &mut Window, cx: &mut Context<Self>) {
        self.note.update(cx, |state, cx| state.focus(window, cx));
    }

    fn focus_new_task(&mut self, _: &FocusNewTask, window: &mut Window, cx: &mut Context<Self>) {
        self.task_subject
            .update(cx, |state, cx| state.focus(window, cx));
    }

    pub fn focus_first_field(&self, window: &mut Window, cx: &mut App) {
        match self.editors.first() {
            Some(editor) => editor.focus(window, cx),
            None => self.focus_handle.focus(window, cx),
        }
    }

    pub fn add_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.note_state == ComposerState::Saving {
            return;
        }
        let body = self.note.read(cx).value().to_string();
        if body.trim().is_empty() {
            self.note_state = ComposerState::Failed("Write the note first.".into());
            cx.notify();
            return;
        }
        self.note_state = ComposerState::Saving;
        cx.notify();
        let parent = self.rref.clone();
        let task = self
            .session
            .update(cx, |session, cx| session.add_note(parent, body, cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(_) => {
                        this.note
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        let saved = this.session.read(cx).profile().saved_label();
                        this.note_state = ComposerState::Done(format!("Note added · {saved}"));
                    }
                    Err(error) => this.note_state = ComposerState::Failed(error.user_message()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn create_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.task_state == ComposerState::Saving {
            return;
        }
        let subject = self.task_subject.read(cx).value().to_string();
        let due = self.task_due.read(cx).value().to_string();
        self.task_state = ComposerState::Saving;
        self.task_errors.clear();
        cx.notify();
        let related = self.rref.clone();
        let task = self.session.update(cx, |session, cx| {
            session.create_task(subject, due, Some(related), cx)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(task) => {
                        this.task_subject
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        this.task_due
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        let saved = this.session.read(cx).profile().saved_label();
                        this.task_state =
                            ComposerState::Done(format!("Task “{}” added · {saved}", task.subject));
                    }
                    Err(CrmError::Validation(errors)) => {
                        this.task_errors = errors
                            .iter()
                            .map(|e| (e.field.clone(), e.message()))
                            .collect();
                        this.task_state = ComposerState::Idle;
                    }
                    Err(error) => this.task_state = ComposerState::Failed(error.user_message()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_task_done(
        &mut self,
        task: TaskItem,
        done: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_tasks.insert(task.rref.clone(), done);
        cx.notify();
        let rref = task.rref.clone();
        let write = self
            .session
            .update(cx, |session, cx| session.set_task_completed(task, done, cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = write.await;
            this.update_in(cx, |this, window, cx| {
                if let Err(error) = result {
                    this.pending_tasks.remove(&rref);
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

    fn link(
        &self,
        id: impl Into<SharedString>,
        label: &RecordLabel,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = label.rref.clone();
        h_flex()
            .child(
                Button::new(ElementId::Name(id.into()))
                    .link()
                    .label(label.name.clone())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(PageEvent::OpenRecord(target.clone()))
                    })),
            )
            .into_any_element()
    }

    fn render_header(&self, view: &RecordView, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let highlights: Vec<AnyElement> = view
            .highlights
            .iter()
            .map(|field| {
                let value: AnyElement = match &field.reference {
                    Some(label) => self.link(format!("hl-{}", field.api_name), label, cx),
                    None if field.display.is_empty() => div()
                        .text_color(theme.muted_foreground)
                        .child("—")
                        .into_any_element(),
                    None => div().child(field.display.clone()).into_any_element(),
                };
                v_flex()
                    .min_w(px(110.))
                    .gap_0p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(field.label.clone()),
                    )
                    .child(div().text_sm().font_medium().child(value))
                    .into_any_element()
            })
            .collect();
        v_flex()
            .gap_3()
            .pb_4()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .flex_none()
                            .size_10()
                            .rounded(theme.radius)
                            .bg(theme.accent)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(object_icon(&self.rref.object))
                                    .text_color(theme.accent_foreground),
                            ),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(view.object_label.clone()),
                            )
                            .child(
                                div()
                                    .id("record-title")
                                    .test_support()
                                    .role(Role::Heading)
                                    .aria_label(SharedString::from(view.title.clone()))
                                    .text_2xl()
                                    .font_semibold()
                                    .truncate()
                                    .child(view.title.clone()),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_x_8()
                    .gap_y_2()
                    .children(highlights),
            )
            .into_any_element()
    }

    fn render_save_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let dirty = self.dirty_fields(cx);
        let saved_label = self.session.read(cx).profile().saved_label();
        let (tone, icon, message): (Hsla, IconName, String) = match &self.save_state {
            SaveState::Saving => (theme.muted_foreground, IconName::Save, "Saving…".into()),
            SaveState::Saved(at) if dirty == 0 => (
                theme.success,
                IconName::CircleCheck,
                format!("{saved_label} at {}", at.format("%-I:%M %p")),
            ),
            SaveState::Invalid(message) => (theme.danger, IconName::TriangleAlert, message.clone()),
            SaveState::Conflict => (
                theme.warning,
                IconName::TriangleAlert,
                "This record changed elsewhere since you started editing.".into(),
            ),
            SaveState::Failed { message, .. } => (theme.danger, IconName::CircleX, message.clone()),
            _ if dirty > 0 => (
                theme.foreground,
                IconName::Info,
                if dirty == 1 {
                    "1 unsaved change".into()
                } else {
                    format!("{dirty} unsaved changes")
                },
            ),
            _ => return None,
        };
        let saving = self.save_state == SaveState::Saving;
        let retry = matches!(
            self.save_state,
            SaveState::Failed {
                retryable: true,
                ..
            }
        );
        let conflict = self.save_state == SaveState::Conflict;
        Some(
            h_flex()
                .id("save-bar")
                .test_support()
                .role(Role::Status)
                .aria_label(SharedString::from(message.clone()))
                .gap_3()
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .border_1()
                .border_color(tone.opacity(0.4))
                .bg(tone.opacity(0.08))
                .child(Icon::new(icon).small().text_color(tone))
                .child(div().flex_1().min_w_0().text_sm().child(message))
                .when(dirty > 0, |bar| {
                    bar.child(
                        Button::new("cancel-edits")
                            .ghost()
                            .small()
                            .label("Cancel")
                            .disabled(saving)
                            .on_click(cx.listener(|this, _, window, cx| this.discard(window, cx))),
                    )
                    .when(conflict, |bar| {
                        bar.child(
                            Button::new("overwrite")
                                .small()
                                .outline()
                                .label("Save my changes anyway")
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.overwrite(window, cx)),
                                ),
                        )
                    })
                    .when(!conflict, |bar| {
                        bar.child(
                            Button::new("save")
                                .primary()
                                .small()
                                .icon(if retry {
                                    IconName::RotateCcw
                                } else {
                                    IconName::Save
                                })
                                .label(if retry { "Try again" } else { "Save" })
                                .loading(saving)
                                .tooltip("Save (Ctrl+S)")
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        )
                    })
                })
                .into_any_element(),
        )
    }

    fn render_field(&self, field: &FieldView, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let editor = self
            .editors
            .iter()
            .find(|e| e.field.api_name == field.api_name);
        let dirty = editor.is_some_and(|e| e.is_dirty(cx));
        let error = self.errors.get(&field.api_name).cloned();
        let wide = matches!(field.editor, EditorKind::MultiLine)
            || (field.editor == EditorKind::None && field.display.len() > 60);
        let today = self.session.read(cx).today();

        let label = h_flex()
            .gap_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(field.label.clone())
            .when(field.required && field.is_editable(), |l| {
                l.child(div().text_color(theme.danger).child("*"))
            })
            .when(dirty, |l| {
                l.child(div().size_1p5().rounded_full().bg(theme.primary))
            })
            .when(!field.is_editable(), |l| {
                l.child(Icon::new(IconName::Lock).xsmall())
            });

        let control: AnyElement = match editor.map(|e| &e.control) {
            Some(Control::Line(state)) => Input::new(state)
                .small()
                .when(error.is_some(), |i| i.border_color(theme.danger))
                .into_any_element(),
            Some(Control::Area(state)) => Textarea::new(state).into_any_element(),
            Some(Control::Choice(state)) => Select::new(state).small().into_any_element(),
            None => match &field.reference {
                Some(label) => self.link(format!("ref-{}", field.api_name), label, cx),
                None if field.display.is_empty() => div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("—")
                    .into_any_element(),
                None => div()
                    .text_sm()
                    .whitespace_normal()
                    .child(field.display.clone())
                    .into_any_element(),
            },
        };

        let below: Option<AnyElement> = if let Some(error) = error {
            Some(
                div()
                    .id(SharedString::from(format!("error-{}", field.api_name)))
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(SharedString::from(error.clone()))
                    .text_xs()
                    .text_color(theme.danger)
                    .child(error)
                    .into_any_element(),
            )
        } else if field.unsupported {
            Some(
                hint(
                    IconName::Info,
                    "Shown read-only: this field type isn’t supported yet.",
                    cx,
                )
                .into_any_element(),
            )
        } else if field.editor == EditorKind::Date && dirty {
            let text = editor.map(|e| e.text(cx)).unwrap_or_default();
            Some(match parse_date_input(&text, today) {
                Some(date) => {
                    hint(IconName::Calendar, format_date_long(date), cx).into_any_element()
                }
                None if text.trim().is_empty() => {
                    hint(IconName::Info, "Clears the date", cx).into_any_element()
                }
                None => hint(IconName::TriangleAlert, "Not a date yet", cx).into_any_element(),
            })
        } else {
            field
                .help
                .clone()
                .filter(|_| !field.is_editable() || dirty)
                .map(|help| hint(IconName::Info, help, cx).into_any_element())
        };

        v_flex()
            .id(SharedString::from(format!("field-{}", field.api_name)))
            .test_support()
            .aria_label(SharedString::from(field.label.clone()))
            .gap_1()
            .min_w_0()
            .when(wide, |f| f.w_full())
            .when(!wide, |f| f.w(relative(0.48)))
            .child(label)
            .child(control)
            .children(below)
            .into_any_element()
    }

    fn render_tasks(&self, detail: &RecordDetail, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let today = self.session.read(cx).today();
        let entity = cx.entity().downgrade();
        let rows: Vec<AnyElement> = detail
            .tasks
            .iter()
            .map(|task| {
                let done = self
                    .pending_tasks
                    .get(&task.rref)
                    .copied()
                    .unwrap_or(task.completed);
                let target = task.rref.clone();
                let toggle_task = task.clone();
                let entity = entity.clone();
                h_flex()
                    .id(SharedString::from(format!("task-{}", task.rref.id)))
                    .test_support()
                    .role(Role::ListItem)
                    .aria_label(SharedString::from(task.subject.clone()))
                    .gap_3()
                    .py_1p5()
                    .child(
                        Checkbox::new(SharedString::from(format!("task-done-{}", task.rref.id)))
                            .checked(done)
                            .accessibility_label(SharedString::from(format!(
                                "Complete {}",
                                task.subject
                            )))
                            .on_click(move |checked, window, cx| {
                                let task = toggle_task.clone();
                                entity
                                    .update(cx, |this, cx| {
                                        this.set_task_done(task, *checked, window, cx)
                                    })
                                    .ok();
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("task-open-{}", task.rref.id)))
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .truncate()
                            .cursor_pointer()
                            .hover(|d| d.text_color(theme.link))
                            .when(done, |d| {
                                d.line_through().text_color(theme.muted_foreground)
                            })
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(PageEvent::OpenRecord(target.clone()))
                            }))
                            .child(task.subject.clone()),
                    )
                    .child(due_chip(task, today, cx))
                    .into_any_element()
            })
            .collect();

        let subject_error = self.task_errors.get("Subject").cloned();
        let due_error = self.task_errors.get("ActivityDate").cloned();
        let due_text = self.task_due.read(cx).value().to_string();
        let due_hint = (!due_text.trim().is_empty()).then(|| parse_date_input(&due_text, today));
        let saving = self.task_state == ComposerState::Saving;
        v_flex()
            .gap_2()
            .child(section_label(format!("Tasks ({})", detail.tasks.len()), cx))
            .children(rows)
            .when(detail.tasks.is_empty(), |s| {
                s.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("No tasks yet."),
                )
            })
            .child(
                v_flex()
                    .gap_1()
                    .child(Input::new(&self.task_subject).small())
                    .children(subject_error.map(|e| error_text("task-subject-error", e, cx))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(Input::new(&self.task_due).small())
                            .children(due_error.map(|e| error_text("task-due-error", e, cx)))
                            .children(due_hint.map(|parsed| match parsed {
                                Some(date) => hint(IconName::Calendar, format_date_long(date), cx),
                                None => hint(IconName::TriangleAlert, "Not a date yet", cx),
                            })),
                    )
                    .child(
                        Button::new("add-task")
                            .small()
                            .outline()
                            .icon(IconName::Plus)
                            .label("Add task")
                            .loading(saving)
                            .tooltip("Add task (Enter)")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.create_task(window, cx)),
                            ),
                    ),
            )
            .children(composer_status("task-status", &self.task_state, cx))
            .into_any_element()
    }

    fn render_note_composer(&self, cx: &mut Context<Self>) -> AnyElement {
        let saving = self.note_state == ComposerState::Saving;
        v_flex()
            .gap_2()
            .child(Textarea::new(&self.note).aria_label("New note"))
            .child(
                h_flex()
                    .gap_2()
                    .justify_between()
                    .child(div().flex_1().children(composer_status(
                        "note-status",
                        &self.note_state,
                        cx,
                    )))
                    .child(
                        Button::new("add-note")
                            .small()
                            .outline()
                            .icon(IconName::StickyNote)
                            .label("Add note")
                            .loading(saving)
                            .tooltip("Add note (Ctrl+Enter)")
                            .on_click(cx.listener(|this, _, window, cx| this.add_note(window, cx))),
                    ),
            )
            .into_any_element()
    }

    fn render_activity(&self, detail: &RecordDetail, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let entries: Vec<AnyElement> = detail
            .activity
            .iter()
            .enumerate()
            .map(|(ix, activity)| render_activity_entry(ix, activity, cx))
            .collect();
        v_flex()
            .id("activity")
            .test_support()
            .role(Role::List)
            .aria_label("Activity history")
            .gap_3()
            .child(section_label(
                format!("Activity ({})", detail.activity.len()),
                cx,
            ))
            .child(self.render_note_composer(cx))
            .children(entries)
            .when(detail.activity.is_empty(), |s| {
                s.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("No activity yet."),
                )
            })
            .into_any_element()
    }

    fn render_related(&self, detail: &RecordDetail, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        detail
            .related
            .iter()
            .map(|list| {
                let rows: Vec<AnyElement> = list
                    .rows
                    .iter()
                    .take(RELATED_PREVIEW_ROWS)
                    .map(|row| related_row(list.describe.as_ref(), row, cx))
                    .collect();
                let more = list.rows.len().saturating_sub(RELATED_PREVIEW_ROWS);
                v_flex()
                    .gap_1()
                    .child(section_label(
                        format!("{} ({})", list.label, list.rows.len()),
                        cx,
                    ))
                    .children(rows)
                    .when(list.rows.is_empty(), |s| {
                        s.child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("None yet."),
                        )
                    })
                    .when(more > 0, |s| {
                        s.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!("+{more} more")),
                        )
                    })
                    .into_any_element()
            })
            .collect()
    }
}

fn error_text(id: &'static str, message: String, cx: &App) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Alert)
        .aria_label(SharedString::from(message.clone()))
        .text_xs()
        .text_color(cx.theme().danger)
        .child(message)
        .into_any_element()
}

fn composer_status(id: &'static str, state: &ComposerState, cx: &App) -> Option<AnyElement> {
    let theme = cx.theme();
    let (color, icon, text) = match state {
        ComposerState::Done(text) => (theme.success, IconName::CircleCheck, text.clone()),
        ComposerState::Failed(text) => (theme.danger, IconName::TriangleAlert, text.clone()),
        _ => return None,
    };
    Some(
        h_flex()
            .id(id)
            .test_support()
            .role(Role::Status)
            .aria_label(SharedString::from(text.clone()))
            .gap_1()
            .text_xs()
            .text_color(color)
            .child(Icon::new(icon).xsmall())
            .child(text)
            .into_any_element(),
    )
}

fn related_row(
    describe: &crm_core::ObjectDescribe,
    row: &RecordRow,
    cx: &mut Context<RecordPage>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let target = row.record.rref.clone();
    let cells = list_cells(describe, row);
    h_flex()
        .id(SharedString::from(format!(
            "related-{}",
            row.record.rref.id
        )))
        .test_support()
        .role(Role::Link)
        .aria_label(SharedString::from(row.record.name.clone()))
        .gap_3()
        .px_2()
        .py_1p5()
        .rounded(theme.radius)
        .cursor_pointer()
        .hover(|r| r.bg(theme.list_hover))
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(PageEvent::OpenRecord(target.clone()))))
        .child(
            Icon::new(object_icon(&row.record.rref.object))
                .small()
                .text_color(theme.muted_foreground),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .truncate()
                .text_color(theme.link)
                .child(row.record.name.clone()),
        )
        .children(cells.into_iter().take(2).map(|cell| {
            div()
                .flex_none()
                .max_w(px(160.))
                .text_xs()
                .truncate()
                .text_color(theme.muted_foreground)
                .child(cell.display)
        }))
        .into_any_element()
}

fn timestamp(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local)
        .format("%b %-d, %Y · %-I:%M %p")
        .to_string()
}

fn render_activity_entry(
    ix: usize,
    activity: &Activity,
    cx: &mut Context<RecordPage>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let (icon, summary, body): (IconName, String, Option<String>) = match &activity.kind {
        ActivityKind::Note { note } => (
            IconName::StickyNote,
            format!("{} added a note", activity.actor),
            Some(note.body.clone()),
        ),
        ActivityKind::FieldChanged {
            field_label,
            from,
            to,
        } => (
            IconName::Pencil,
            match (from, to) {
                (Some(from), Some(to)) => format!(
                    "{} changed {field_label} from {from} to {to}",
                    activity.actor
                ),
                (None, Some(to)) => format!("{} set {field_label} to {to}", activity.actor),
                (Some(from), None) => {
                    format!("{} cleared {field_label} (was {from})", activity.actor)
                }
                (None, None) => format!("{} changed {field_label}", activity.actor),
            },
            None,
        ),
        ActivityKind::TaskCreated { subject, .. } => (
            IconName::ListTodo,
            format!("{} created task “{subject}”", activity.actor),
            None,
        ),
        ActivityKind::TaskCompleted { subject, .. } => (
            IconName::CircleCheck,
            format!("{} completed task “{subject}”", activity.actor),
            None,
        ),
        ActivityKind::TaskReopened { subject, .. } => (
            IconName::RotateCcw,
            format!("{} reopened task “{subject}”", activity.actor),
            None,
        ),
    };
    h_flex()
        .id(("activity-entry", ix))
        .test_support()
        .role(Role::ListItem)
        .aria_label(SharedString::from(match &body {
            Some(body) => format!("{summary}: {body}"),
            None => summary.clone(),
        }))
        .items_start()
        .gap_3()
        .child(
            div()
                .mt_0p5()
                .flex_none()
                .size_6()
                .rounded_full()
                .bg(theme.secondary)
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(icon).xsmall().text_color(theme.muted_foreground)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().child(summary))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(timestamp(activity.at)),
                )
                .children(body.map(|body| {
                    div()
                        .mt_1()
                        .p_2()
                        .rounded(theme.radius)
                        .bg(theme.secondary)
                        .text_sm()
                        .whitespace_normal()
                        .children(
                            body.lines()
                                .map(|line| div().min_h_4().child(line.to_owned()))
                                .collect::<Vec<_>>(),
                        )
                })),
        )
        .into_any_element()
}

impl Render for RecordPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let root = v_flex()
            .id(SharedString::from(format!("page-{}", self.rref.id)))
            .key_context(RECORD_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::save_action))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::focus_note))
            .on_action(cx.listener(Self::focus_new_task))
            .size_full()
            .bg(theme.background);

        let (Some(detail), Some(view)) = (self.detail.clone(), self.view.clone()) else {
            return root.child(match &self.load {
                Load::Failed(message) => empty_state(
                    IconName::TriangleAlert,
                    "Couldn’t open this record",
                    message.clone(),
                    cx,
                )
                .into_any_element(),
                _ => div().into_any_element(),
            });
        };

        let sections: Vec<AnyElement> = view
            .sections
            .iter()
            .map(|section| {
                let fields: Vec<AnyElement> = section
                    .fields
                    .iter()
                    .map(|f| self.render_field(f, cx))
                    .collect();
                v_flex()
                    .gap_2()
                    .child(section_label(section.label.clone(), cx))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_start()
                            .gap_x(relative(0.04))
                            .gap_y_3()
                            .children(fields),
                    )
                    .into_any_element()
            })
            .collect();
        let save_bar = self.render_save_bar(cx);
        let tasks = self.render_tasks(&detail, cx);
        let activity = self.render_activity(&detail, cx);
        let related = self.render_related(&detail, cx);
        let header = self.render_header(&view, cx);

        root.child(
            v_flex()
                .id("record-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(
                    v_flex()
                        .w_full()
                        .max_w(px(1100.))
                        .px_6()
                        .py_5()
                        .gap_5()
                        .child(header)
                        .children(save_bar)
                        .child(
                            h_flex()
                                .w_full()
                                .items_start()
                                .gap_6()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_5()
                                        .children(sections)
                                        .child(activity),
                                )
                                .child(
                                    v_flex()
                                        .w(px(320.))
                                        .flex_none()
                                        .gap_5()
                                        .child(tasks)
                                        .children(related),
                                ),
                        ),
                ),
        )
    }
}
