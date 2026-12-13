//! The signed-in profile shared by every window: provider, metadata, and an
//! in-memory cache that makes previously opened records render instantly.
//!
//! All provider calls run on GPUI's background executor. Results are cached
//! here and broadcast as [`SessionEvent`]s so every window refreshes in place
//! instead of reloading.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Local, NaiveDate};
use crm_core::metadata::{ObjectDescribe, OrgMetadata, OrgProfile};
use crm_core::record::{
    Agenda, Note, Record, RecordDetail, RecordLabel, RecordRow, SearchHit, TaskItem,
};
use crm_core::update::RecordUpdate;
use crm_core::{CrmError, CrmProvider, CrmResult, ListQuery, ObjectApiName, RecordRef, usecases};
use gpui_kit::{App, Context, Entity, EventEmitter, Global, Task};

/// How often Today and open lists revalidate in the background.
const REVALIDATE_INTERVAL: Duration = Duration::from_secs(60);
const RECENT_LIMIT: usize = 12;

/// Demo-only controls that a connected provider would not offer.
pub trait DemoControls: Send + Sync {
    fn fail_next_writes(&self, count: u32);
    fn today(&self) -> NaiveDate;
}

impl DemoControls for demo_store::DemoProvider {
    fn fail_next_writes(&self, count: u32) {
        self.store().fail_next_writes(count);
    }

    fn today(&self) -> NaiveDate {
        demo_store::DemoProvider::today(self)
    }
}

#[derive(Clone, Debug)]
pub enum SessionEvent {
    /// Records changed. Views showing or listing them revalidate quietly.
    Changed(ChangeSet),
    /// The calendar day rolled over.
    DayChanged,
}

/// What a committed write touched.
#[derive(Clone, Debug, Default)]
pub struct ChangeSet {
    pub records: HashSet<RecordRef>,
    pub objects: HashSet<ObjectApiName>,
}

impl ChangeSet {
    fn record(mut self, rref: &RecordRef) -> Self {
        self.objects.insert(rref.object.clone());
        self.records.insert(rref.clone());
        self
    }

    pub fn touches(&self, rref: &RecordRef) -> bool {
        self.records.contains(rref)
    }
}

pub struct Session {
    provider: Arc<dyn CrmProvider>,
    demo: Option<Arc<dyn DemoControls>>,
    metadata: Arc<OrgMetadata>,
    details: HashMap<RecordRef, Arc<RecordDetail>>,
    lists: HashMap<ObjectApiName, Arc<Vec<RecordRow>>>,
    agenda: Option<Arc<Agenda>>,
    recent: Vec<RecordLabel>,
    today: NaiveDate,
    last_saved: Option<DateTime<Local>>,
    _revalidate: Option<Task<()>>,
}

impl EventEmitter<SessionEvent> for Session {}

/// The session for this process.
pub struct GlobalSession(pub Entity<Session>);

impl Global for GlobalSession {}

impl Session {
    /// `metadata` comes from `provider.metadata()`, read before any window
    /// opens so a failure can be reported instead of showing an empty app.
    pub fn new(
        provider: Arc<dyn CrmProvider>,
        metadata: Arc<OrgMetadata>,
        demo: Option<Arc<dyn DemoControls>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let today = demo
            .as_ref()
            .map(|demo| demo.today())
            .unwrap_or_else(|| Local::now().date_naive());
        Self {
            provider,
            demo,
            metadata,
            details: HashMap::new(),
            lists: HashMap::new(),
            agenda: None,
            recent: Vec::new(),
            today,
            last_saved: None,
            _revalidate: Some(Self::start_revalidation(cx)),
        }
    }

    pub fn global(cx: &App) -> Entity<Session> {
        cx.global::<GlobalSession>().0.clone()
    }

    fn start_revalidation(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REVALIDATE_INTERVAL).await;
                let Ok(()) = this.update(cx, |this, cx| this.revalidate(cx)) else {
                    break;
                };
            }
        })
    }

    /// Background synchronization: picks up a new calendar day and refreshes
    /// Today and cached lists without disturbing what is on screen.
    fn revalidate(&mut self, cx: &mut Context<Self>) {
        let today = self
            .demo
            .as_ref()
            .map(|demo| demo.today())
            .unwrap_or_else(|| Local::now().date_naive());
        if today != self.today {
            self.today = today;
            cx.emit(SessionEvent::DayChanged);
        }
        self.fetch_agenda(cx).detach();
        let objects: Vec<_> = self.lists.keys().cloned().collect();
        for object in objects {
            self.fetch_list(object, cx).detach();
        }
    }

    pub fn profile(&self) -> &OrgProfile {
        &self.metadata.profile
    }

    pub fn metadata(&self) -> &Arc<OrgMetadata> {
        &self.metadata
    }

    pub fn describe(&self, object: &ObjectApiName) -> Option<&Arc<ObjectDescribe>> {
        self.metadata.object(object)
    }

    pub fn today(&self) -> NaiveDate {
        self.today
    }

    pub fn is_demo(&self) -> bool {
        self.demo.is_some()
    }

    pub fn last_saved(&self) -> Option<DateTime<Local>> {
        self.last_saved
    }

    pub fn cached_detail(&self, rref: &RecordRef) -> Option<Arc<RecordDetail>> {
        self.details.get(rref).cloned()
    }

    pub fn cached_list(&self, object: &ObjectApiName) -> Option<Arc<Vec<RecordRow>>> {
        self.lists.get(object).cloned()
    }

    pub fn cached_agenda(&self) -> Option<Arc<Agenda>> {
        self.agenda.clone()
    }

    /// Recently opened records, newest first.
    pub fn recent(&self) -> &[RecordLabel] {
        &self.recent
    }

    pub fn note_opened(&mut self, label: RecordLabel, cx: &mut Context<Self>) {
        self.recent.retain(|r| r.rref != label.rref);
        self.recent.insert(0, label);
        self.recent.truncate(RECENT_LIMIT);
        cx.notify();
    }

    pub fn fail_next_writes(&self, count: u32) -> bool {
        match &self.demo {
            Some(demo) => {
                demo.fail_next_writes(count);
                true
            }
            None => false,
        }
    }

    /// Runs a provider call off the UI thread.
    fn run<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        op: impl FnOnce(&dyn CrmProvider) -> CrmResult<T> + Send + 'static,
    ) -> Task<CrmResult<T>> {
        let provider = self.provider.clone();
        cx.background_executor()
            .spawn(async move { op(provider.as_ref()) })
    }

    pub fn fetch_detail(
        &mut self,
        rref: RecordRef,
        cx: &mut Context<Self>,
    ) -> Task<CrmResult<Arc<RecordDetail>>> {
        let task = self.run(cx, {
            let rref = rref.clone();
            move |p| p.record_detail(&rref)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.map(Arc::new);
            this.update(cx, |this, _| match &result {
                Ok(detail) => {
                    this.details.insert(rref.clone(), detail.clone());
                }
                Err(CrmError::NotFound(_)) => {
                    this.details.remove(&rref);
                }
                Err(_) => {}
            })
            .ok();
            result
        })
    }

    pub fn fetch_list(
        &mut self,
        object: ObjectApiName,
        cx: &mut Context<Self>,
    ) -> Task<CrmResult<Arc<Vec<RecordRow>>>> {
        let task = self.run(cx, {
            let object = object.clone();
            move |p| p.list(&ListQuery::new(object))
        });
        cx.spawn(async move |this, cx| {
            let rows = Arc::new(task.await?);
            this.update(cx, |this, cx| {
                let changed = this.lists.get(&object).is_none_or(|old| **old != *rows);
                this.lists.insert(object.clone(), rows.clone());
                if changed {
                    cx.emit(SessionEvent::Changed(ChangeSet {
                        objects: [object].into(),
                        ..ChangeSet::default()
                    }));
                }
            })
            .ok();
            Ok(rows)
        })
    }

    pub fn fetch_agenda(&mut self, cx: &mut Context<Self>) -> Task<CrmResult<Arc<Agenda>>> {
        let today = self.today;
        let task = self.run(cx, move |p| p.agenda(today));
        cx.spawn(async move |this, cx| {
            let agenda = Arc::new(task.await?);
            this.update(cx, |this, cx| {
                if this.agenda.as_deref() != Some(&*agenda) {
                    this.agenda = Some(agenda.clone());
                    cx.notify();
                }
            })
            .ok();
            Ok(agenda)
        })
    }

    pub fn search(&self, text: String, cx: &mut Context<Self>) -> Task<CrmResult<Vec<SearchHit>>> {
        self.run(cx, move |p| p.search(&text, 20))
    }

    pub fn save(
        &mut self,
        detail: Arc<RecordDetail>,
        update: RecordUpdate,
        cx: &mut Context<Self>,
    ) -> Task<CrmResult<Record>> {
        let task = self.run(cx, move |p| usecases::save_record(p, &detail, &update));
        cx.spawn(async move |this, cx| {
            let record = task.await?;
            this.update(cx, |this, cx| {
                this.committed(ChangeSet::default().record(&record.rref), cx)
            })
            .ok();
            Ok(record)
        })
    }

    pub fn add_note(
        &mut self,
        parent: RecordRef,
        body: String,
        cx: &mut Context<Self>,
    ) -> Task<CrmResult<Note>> {
        let task = self.run(cx, {
            let parent = parent.clone();
            move |p| usecases::add_note(p, &parent, &body)
        });
        cx.spawn(async move |this, cx| {
            let note = task.await?;
            this.update(cx, |this, cx| {
                this.committed(ChangeSet::default().record(&parent), cx)
            })
            .ok();
            Ok(note)
        })
    }

    pub fn create_task(
        &mut self,
        subject: String,
        due_text: String,
        related: Option<RecordRef>,
        cx: &mut Context<Self>,
    ) -> Task<CrmResult<TaskItem>> {
        let today = self.today;
        let task = self.run(cx, {
            let related = related.clone();
            move |p| usecases::create_task(p, &subject, &due_text, today, related.as_ref())
        });
        cx.spawn(async move |this, cx| {
            let item = task.await?;
            let mut changes = ChangeSet::default().record(&item.rref);
            if let Some(related) = &related {
                changes = changes.record(related);
            }
            this.update(cx, |this, cx| this.committed(changes, cx)).ok();
            Ok(item)
        })
    }

    pub fn set_task_completed(
        &mut self,
        task: TaskItem,
        completed: bool,
        cx: &mut Context<Self>,
    ) -> Task<CrmResult<TaskItem>> {
        let call = self.run(cx, {
            let rref = task.rref.clone();
            move |p| usecases::set_task_completed(p, &rref, completed)
        });
        cx.spawn(async move |this, cx| {
            let item = call.await?;
            let mut changes = ChangeSet::default().record(&item.rref);
            if let Some(related) = &item.related {
                changes = changes.record(&related.rref);
            }
            this.update(cx, |this, cx| this.committed(changes, cx)).ok();
            Ok(item)
        })
    }

    /// After a committed write: drop stale cache entries, refresh what is
    /// shared (Today, lists), and tell every window what changed.
    fn committed(&mut self, changes: ChangeSet, cx: &mut Context<Self>) {
        self.last_saved = Some(Local::now());
        self.details
            .retain(|rref, detail| !changes.touches(rref) && !mentions_any(detail, &changes));
        self.fetch_agenda(cx).detach();
        for object in changes.objects.iter().cloned() {
            if self.lists.contains_key(&object) {
                self.fetch_list(object, cx).detach();
            }
        }
        cx.emit(SessionEvent::Changed(changes));
        cx.notify();
    }
}

/// Whether a cached page shows any of the changed records.
pub fn mentions_any(detail: &RecordDetail, changes: &ChangeSet) -> bool {
    detail
        .row
        .references
        .values()
        .any(|l| changes.touches(&l.rref))
        || detail
            .related
            .iter()
            .flat_map(|list| list.rows.iter())
            .any(|row| {
                changes.touches(&row.record.rref)
                    || row.references.values().any(|l| changes.touches(&l.rref))
            })
        || detail.tasks.iter().any(|t| changes.touches(&t.rref))
        || changes.objects.iter().any(|object| {
            detail
                .related
                .iter()
                .any(|list| list.describe.api_name == *object)
        })
}
