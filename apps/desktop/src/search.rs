//! The Ctrl+K palette: local full-text search across accounts, contacts, and
//! opportunities, recent records when empty, and commands after `>`.

use crm_core::RecordRef;
use crm_core::record::SearchHit;
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::{ActiveTheme as _, IndexPath, h_flex, v_flex};
use gpui_kit::*;

use crate::actions::{
    FailNextSave, NewWindow, Refresh, ShowAccounts, ShowContacts, ShowOpportunities, ShowTasks,
    ShowToday, UseDarkTheme, UseLightTheme, UseSystemTheme,
};
use crate::session::Session;
use crate::ui::object_icon;

pub type ActionFactory = fn() -> Box<dyn Action>;

pub enum PaletteEvent {
    Open(RecordRef),
    /// Run a command once the palette has closed and focus is back in the
    /// workspace, where its handlers live.
    Run(ActionFactory),
    Dismiss,
}

#[derive(Clone)]
enum Entry {
    Record {
        rref: RecordRef,
        title: SharedString,
        kind: SharedString,
        context: Option<SharedString>,
    },
    Command {
        label: &'static str,
        action: ActionFactory,
    },
}

const COMMANDS: &[(&str, ActionFactory)] = &[
    ("Go to Today", || Box::new(ShowToday)),
    ("Go to Accounts", || Box::new(ShowAccounts)),
    ("Go to Contacts", || Box::new(ShowContacts)),
    ("Go to Opportunities", || Box::new(ShowOpportunities)),
    ("Go to Tasks", || Box::new(ShowTasks)),
    ("New window", || Box::new(NewWindow)),
    ("Refresh", || Box::new(Refresh)),
    ("Theme: match system", || Box::new(UseSystemTheme)),
    ("Theme: light", || Box::new(UseLightTheme)),
    ("Theme: dark", || Box::new(UseDarkTheme)),
    ("Demo: make the next save fail", || Box::new(FailNextSave)),
];

pub struct SearchPalette {
    session: Entity<Session>,
    state: Entity<CommandState>,
    query: String,
    entries: Vec<Entry>,
    /// Only the response to the newest query is shown.
    generation: u64,
    error: Option<String>,
    _search: Option<Task<()>>,
}

impl EventEmitter<PaletteEvent> for SearchPalette {}

impl SearchPalette {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| CommandState::new(window, cx));
        let mut this = Self {
            session,
            state,
            query: String::new(),
            entries: Vec::new(),
            generation: 0,
            error: None,
            _search: None,
        };
        this.show_recent(cx);
        this
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| state.focus(window, cx));
    }

    /// Clears the query so the palette opens fresh.
    pub fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state
            .update(cx, |state, cx| state.set_query("", window, cx));
        self.query.clear();
        self.show_recent(cx);
    }

    fn show_recent(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let session = self.session.read(cx);
        self.entries = session
            .recent()
            .iter()
            .map(|label| Entry::Record {
                rref: label.rref.clone(),
                title: label.name.clone().into(),
                kind: session
                    .describe(&label.rref.object)
                    .map(|d| d.label.clone())
                    .unwrap_or_else(|| label.rref.object.to_string())
                    .into(),
                context: None,
            })
            .collect();
        self.error = None;
        cx.notify();
    }

    fn set_query(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        if query == self.query {
            return;
        }
        self.query = query.clone();
        let trimmed = query.trim();
        if trimmed.is_empty() {
            self._search = None;
            self.show_recent(cx);
            return;
        }
        if let Some(filter) = trimmed.strip_prefix('>') {
            self.generation += 1;
            let filter = filter.trim().to_lowercase();
            self.entries = COMMANDS
                .iter()
                .filter(|(label, _)| filter.is_empty() || label.to_lowercase().contains(&filter))
                .map(|(label, action)| Entry::Command {
                    label,
                    action: *action,
                })
                .collect();
            cx.notify();
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        let search = self
            .session
            .update(cx, |session, cx| session.search(trimmed.to_owned(), cx));
        self.state
            .update(cx, |state, cx| state.set_loading(true, window, cx));
        self._search = Some(cx.spawn_in(window, async move |this, cx| {
            let result = search.await;
            this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                this.state
                    .update(cx, |state, cx| state.set_loading(false, window, cx));
                match result {
                    Ok(hits) => {
                        this.error = None;
                        this.entries = hits.into_iter().map(hit_entry).collect();
                    }
                    Err(error) => {
                        this.error = Some(error.user_message());
                        this.entries.clear();
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn confirm(&mut self, ix: IndexPath, cx: &mut Context<Self>) {
        match self.entries.get(ix.row).cloned() {
            Some(Entry::Record { rref, .. }) => cx.emit(PaletteEvent::Open(rref)),
            Some(Entry::Command { action, .. }) => cx.emit(PaletteEvent::Run(action)),
            None => {}
        }
    }
}

fn hit_entry(hit: SearchHit) -> Entry {
    let context = match (hit.account, hit.detail) {
        (Some(account), Some(detail)) if account.name != hit.title => {
            Some(format!("{} · {detail}", account.name))
        }
        (Some(account), _) if account.name != hit.title => Some(account.name),
        (_, Some(detail)) => Some(detail),
        _ => None,
    };
    Entry::Record {
        rref: hit.rref,
        title: hit.title.into(),
        kind: hit.object_label.into(),
        context: context.map(Into::into),
    }
}

impl Render for SearchPalette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let weak = cx.entity().downgrade();
        let items: Vec<CommandItem> = self
            .entries
            .iter()
            .enumerate()
            .map(|(ix, entry)| match entry {
                Entry::Record {
                    rref,
                    title,
                    kind,
                    context,
                } => {
                    let (title, kind, context, object) = (
                        title.clone(),
                        kind.clone(),
                        context.clone(),
                        rref.object.clone(),
                    );
                    CommandItem::new()
                        .label(title.clone())
                        .icon(object_icon(&object))
                        .child(move |_, cx| {
                            let theme = cx.theme();
                            h_flex()
                                .id(("search-hit", ix))
                                .w_full()
                                .gap_3()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .child(div().text_sm().truncate().child(title.clone()))
                                        .children(context.clone().map(|c| {
                                            div()
                                                .text_xs()
                                                .truncate()
                                                .text_color(theme.muted_foreground)
                                                .child(c)
                                        })),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .px_1p5()
                                        .rounded(theme.radius)
                                        .bg(theme.secondary)
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(kind.clone()),
                                )
                                .into_any_element()
                        })
                }
                Entry::Command { label, .. } => CommandItem::new().label(*label),
            })
            .collect();
        let heading = if self.query.trim().is_empty() {
            "Recent records · ↑↓ to move · Enter to open · > for commands"
        } else if self.query.trim_start().starts_with('>') {
            "Commands · Enter to run"
        } else {
            "↑↓ to move · Enter to open · Esc to close"
        };
        let empty_text: SharedString = match (&self.error, self.query.trim().is_empty()) {
            (Some(error), _) => error.clone().into(),
            (None, true) => {
                "Search accounts, contacts, and opportunities. Type > for commands.".into()
            }
            (None, false) => format!("No matches for “{}”", self.query.trim()).into(),
        };
        let on_query = weak.clone();
        let on_confirm = weak.clone();
        let on_cancel = weak;
        v_flex().id("search-palette").w_full().child(
            Command::new(&self.state)
                .filterable(false)
                .placeholder("Search records, or > for commands")
                .aria_label("Search")
                .max_h(px(440.))
                .footer(move |_, _, _| {
                    div()
                        .px_3()
                        .py_1p5()
                        .text_xs()
                        .text_color(muted)
                        .child(heading)
                })
                .items(items)
                .empty(move |_, _, _| {
                    div()
                        .p_4()
                        .text_sm()
                        .text_color(muted)
                        .child(empty_text.clone())
                })
                .on_query(move |query, window, cx| {
                    let query = query.to_owned();
                    on_query
                        .update(cx, |this, cx| this.set_query(query, window, cx))
                        .ok();
                })
                .on_confirm(move |ix, _, cx| {
                    on_confirm.update(cx, |this, cx| this.confirm(ix, cx)).ok();
                })
                .on_cancel(move |_, cx| {
                    on_cancel
                        .update(cx, |_, cx| cx.emit(PaletteEvent::Dismiss))
                        .ok();
                }),
        )
    }
}
