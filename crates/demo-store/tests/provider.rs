//! Provider behaviour against a real SQLite file in a temporary directory.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use crm_core::record::ActivityKind;
use crm_core::update::RecordUpdate;
use crm_core::view_model::record_view;
use crm_core::{
    CrmError, CrmProvider, FieldErrorKind, FieldValue, ListQuery, ObjectApiName, RecordId,
    RecordRef, usecases,
};
use demo_store::{Clock, DemoOrg, DemoProvider, DemoStore, Fixture};

const EXPANSION: &str = "006A00000NSREXP";
const MAYA: &str = "003A00000MCHEN1";

/// Starts mid-afternoon on 2026-12-13 and advances one second per reading,
/// monotonically across reopened stores.
fn clock() -> Clock {
    static TICKS: AtomicI64 = AtomicI64::new(0);
    let start: DateTime<Utc> = Utc.with_ymd_and_hms(2026, 12, 13, 15, 0, 0).unwrap();
    Arc::new(move || start + Duration::seconds(TICKS.fetch_add(1, Ordering::SeqCst)))
}

fn open(path: &Path) -> DemoStore {
    DemoStore::open_with_clock(path, clock()).unwrap()
}

fn install(store: &DemoStore, org: DemoOrg) -> DemoProvider {
    store.install(&org.fixture().unwrap()).unwrap()
}

fn deal(provider: &DemoProvider) -> RecordRef {
    provider
        .profile()
        .scope
        .record(ObjectApiName::opportunity(), RecordId::new(EXPANSION))
}

fn temp_db() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("demo.sqlite3");
    (dir, path)
}

#[test]
fn seeding_is_idempotent_across_launches() {
    let (_dir, path) = temp_db();
    let count = |provider: &DemoProvider| {
        provider
            .list(&ListQuery::new(ObjectApiName::opportunity()))
            .unwrap()
            .len()
    };
    let first = {
        let store = open(&path);
        count(&install(&store, DemoOrg::Alpha))
    };
    let store = open(&path);
    let provider = install(&store, DemoOrg::Alpha);
    assert_eq!(count(&provider), first);
    assert_eq!(
        provider
            .search("Northstar Robotics Expansion", 10)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn orgs_sharing_record_ids_stay_isolated() {
    let (_dir, path) = temp_db();
    let store = open(&path);
    let alpha = install(&store, DemoOrg::Alpha);
    let beta = install(&store, DemoOrg::Beta);

    let alpha_deal = alpha.record_detail(&deal(&alpha)).unwrap();
    let beta_deal = beta.record_detail(&deal(&beta)).unwrap();
    assert_eq!(alpha_deal.record().rref.id, beta_deal.record().rref.id);
    assert_eq!(alpha_deal.record().name, "Northstar Robotics — Expansion");
    assert_eq!(
        beta_deal.record().name,
        "Northstar Robotik — Plant Retrofit"
    );

    let update = RecordUpdate::new(deal(&alpha), alpha_deal.record().revision)
        .set("NextStep", FieldValue::Text("Alpha-only next step".into()));
    alpha.apply_changes(&update).unwrap();
    usecases::add_note(&alpha, &deal(&alpha), "Alpha-only note").unwrap();
    usecases::create_task(
        &alpha,
        "Alpha-only task",
        "tomorrow",
        alpha.today(),
        Some(&deal(&alpha)),
    )
    .unwrap();

    let beta_after = beta.record_detail(&deal(&beta)).unwrap();
    assert_eq!(beta_after, beta_deal, "nothing from alpha leaks into beta");
    assert!(beta.search("Alpha-only", 10).unwrap().is_empty());
    assert!(
        beta.agenda(beta.today())
            .unwrap()
            .upcoming
            .iter()
            .all(|t| t.subject != "Alpha-only task")
    );

    // A reference from another org's scope is never resolved.
    assert!(matches!(
        beta.record_detail(&deal(&alpha)),
        Err(CrmError::NotFound(_))
    ));
}

#[test]
fn search_finds_records_with_type_and_account() {
    let (_dir, path) = temp_db();
    let alpha = install(&open(&path), DemoOrg::Alpha);
    let hits = alpha.search("north", 20).unwrap();
    let titles: Vec<&str> = hits.iter().map(|h| h.title.as_str()).collect();
    assert!(titles.contains(&"Northstar Robotics"));
    assert!(titles.contains(&"Northstar Logistics"));
    assert!(titles.contains(&"Northgate Foods"));
    let expansion = hits
        .iter()
        .find(|h| h.title == "Northstar Robotics — Expansion")
        .expect("deal found");
    assert_eq!(expansion.object_label, "Opportunity");
    assert_eq!(
        expansion.account.as_ref().unwrap().name,
        "Northstar Robotics"
    );
    assert!(
        hits.iter().all(|h| h.object_label != "Task"),
        "tasks are not searchable"
    );

    let maya = alpha.search("maya", 5).unwrap();
    assert_eq!(maya[0].title, "Maya Chen");
    assert_eq!(maya[0].object_label, "Contact");
    assert_eq!(maya[0].account.as_ref().unwrap().name, "Northstar Robotics");

    assert!(alpha.search("\" OR *", 5).unwrap().is_empty());
}

#[test]
fn restricted_fields_never_reach_views_search_or_writes() {
    let (_dir, path) = temp_db();
    let store = open(&path);
    let beta = install(&store, DemoOrg::Beta);
    let detail = beta.record_detail(&deal(&beta)).unwrap();
    assert!(detail.record().get("Renewal_Risk__c").is_none());
    let view = record_view(&detail.describe, &detail.row);
    assert!(view.field("Renewal_Risk__c").is_none());
    assert!(view.field("Region__c").unwrap().is_editable());
    for row in beta
        .list(&ListQuery::new(ObjectApiName::opportunity()))
        .unwrap()
    {
        assert!(row.record.get("Renewal_Risk__c").is_none());
    }
    // Every beta deal with a risk value of High would match if it were indexed.
    assert!(beta.search("High", 10).unwrap().is_empty());

    let crafted = RecordUpdate::new(deal(&beta), detail.record().revision)
        .set("NextStep", FieldValue::Text("Should not save".into()))
        .set("Renewal_Risk__c", FieldValue::Picklist("Low".into()));
    let err = beta.apply_changes(&crafted).unwrap_err();
    assert!(matches!(err, CrmError::AccessDenied { .. }), "{err:?}");
    assert_eq!(beta.record_detail(&deal(&beta)).unwrap(), detail);

    // Alpha can read and edit the same field.
    let alpha = install(&store, DemoOrg::Alpha);
    let alpha_detail = alpha.record_detail(&deal(&alpha)).unwrap();
    let view = record_view(&alpha_detail.describe, &alpha_detail.row);
    assert!(view.field("Renewal_Risk__c").unwrap().is_editable());
    assert!(view.field("Region__c").is_none());
}

#[test]
fn layouts_and_choices_come_from_each_org() {
    let (_dir, path) = temp_db();
    let store = open(&path);
    let stage_options = |provider: &DemoProvider| {
        let detail = provider.record_detail(&deal(provider)).unwrap();
        let view = record_view(&detail.describe, &detail.row);
        let stage = view.field("StageName").unwrap();
        (
            stage.label.clone(),
            stage
                .options
                .iter()
                .map(|o| o.value.clone())
                .collect::<Vec<_>>(),
            view.field("Amount").unwrap().is_editable(),
        )
    };
    let (alpha_label, alpha_stages, alpha_amount_editable) =
        stage_options(&install(&store, DemoOrg::Alpha));
    let (beta_label, beta_stages, beta_amount_editable) =
        stage_options(&install(&store, DemoOrg::Beta));
    assert_eq!(alpha_label, "Stage");
    assert_eq!(
        alpha_stages,
        ["Discovery", "Proposal", "Closed Won", "Closed Lost"]
    );
    assert_eq!(beta_label, "Sales stage");
    assert_eq!(
        beta_stages,
        ["Qualify", "Evaluate", "Contract", "Won", "Lost"]
    );
    assert!(!alpha_amount_editable && !beta_amount_editable);
}

#[test]
fn signature_edit_saves_and_records_history() {
    let (_dir, path) = temp_db();
    let alpha = install(&open(&path), DemoOrg::Alpha);
    let before = alpha.record_detail(&deal(&alpha)).unwrap();
    let close = alpha.today() + Duration::days(30);
    let update = RecordUpdate::new(deal(&alpha), before.record().revision)
        .set("StageName", FieldValue::Picklist("Proposal".into()))
        .set(
            "NextStep",
            FieldValue::Text("Send revised terms Friday".into()),
        )
        .set("CloseDate", FieldValue::Date(close));
    let saved = usecases::save_record(&alpha, &before, &update).unwrap();
    assert_eq!(saved.revision, before.record().revision.next());

    let after = alpha.record_detail(&deal(&alpha)).unwrap();
    assert_eq!(after.record().text("StageName"), Some("Proposal"));
    assert_eq!(after.record().date("CloseDate"), Some(close));
    let changes: Vec<_> = after
        .activity
        .iter()
        .filter_map(|a| match &a.kind {
            ActivityKind::FieldChanged {
                field_label,
                from,
                to,
            } => Some((field_label.as_str(), from.clone(), to.clone())),
            _ => None,
        })
        .collect();
    assert!(changes.contains(&("Stage", Some("Discovery".into()), Some("Proposal".into()))));
    assert_eq!(changes.len(), 3);

    // The list and search reflect the save.
    let rows = alpha
        .list(&ListQuery::new(ObjectApiName::opportunity()))
        .unwrap();
    let row = rows.iter().find(|r| r.record.rref == deal(&alpha)).unwrap();
    assert_eq!(row.record.text("StageName"), Some("Proposal"));
    assert_eq!(
        alpha.search("revised terms", 5).unwrap()[0].rref,
        deal(&alpha)
    );
}

#[test]
fn invalid_edits_report_field_errors_and_change_nothing() {
    let (_dir, path) = temp_db();
    let alpha = install(&open(&path), DemoOrg::Alpha);
    let before = alpha.record_detail(&deal(&alpha)).unwrap();
    let rev = before.record().revision;
    let invalid = RecordUpdate::new(deal(&alpha), rev)
        .set("StageName", FieldValue::Picklist("Evaluate".into()))
        .clear("CloseDate")
        .set(
            "Amount",
            FieldValue::Currency(
                crm_core::Money::from_major(1, crm_core::CurrencyCode::new("USD")).unwrap(),
            ),
        );
    let err = alpha.apply_changes(&invalid).unwrap_err();
    let kinds: Vec<_> = err
        .field_errors()
        .iter()
        .map(|e| (e.field.as_str(), e.kind.clone()))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (
                "StageName",
                FieldErrorKind::InvalidChoice {
                    value: "Evaluate".into()
                }
            ),
            ("Amount", FieldErrorKind::ReadOnly),
            ("CloseDate", FieldErrorKind::Required),
        ]
    );
    assert_eq!(alpha.record_detail(&deal(&alpha)).unwrap(), before);
}

#[test]
fn stale_revisions_are_rejected() {
    let (_dir, path) = temp_db();
    let alpha = install(&open(&path), DemoOrg::Alpha);
    let rev = alpha
        .record_detail(&deal(&alpha))
        .unwrap()
        .record()
        .revision;
    let edit = |text: &str| {
        RecordUpdate::new(deal(&alpha), rev).set("NextStep", FieldValue::Text(text.into()))
    };
    alpha.apply_changes(&edit("first")).unwrap();
    assert!(matches!(
        alpha.apply_changes(&edit("second")),
        Err(CrmError::StaleRevision { .. })
    ));
}

#[test]
fn failed_writes_leave_no_partial_mutation() {
    let (_dir, path) = temp_db();
    let store = open(&path);
    let alpha = install(&store, DemoOrg::Alpha);
    let before = alpha.record_detail(&deal(&alpha)).unwrap();
    let update = RecordUpdate::new(deal(&alpha), before.record().revision)
        .set("StageName", FieldValue::Picklist("Proposal".into()))
        .set(
            "NextStep",
            FieldValue::Text("Send revised terms Friday".into()),
        );

    store.fail_next_writes(3);
    let err = alpha.apply_changes(&update).unwrap_err();
    assert!(err.is_retryable());
    assert!(usecases::add_note(&alpha, &deal(&alpha), "lost?").is_err());
    assert!(
        usecases::create_task(
            &alpha,
            "lost?",
            "tomorrow",
            alpha.today(),
            Some(&deal(&alpha))
        )
        .is_err()
    );
    assert_eq!(alpha.record_detail(&deal(&alpha)).unwrap(), before);
    assert!(
        alpha.search("revised", 5).unwrap().is_empty(),
        "search index rolled back"
    );

    // Retrying the same update succeeds once storage recovers.
    alpha.apply_changes(&update).unwrap();
}

#[test]
fn notes_and_tasks_survive_reopening() {
    let (_dir, path) = temp_db();
    let body = "Maya approved the scope.\nProcurement needs revised terms.";
    let task_ref = {
        let alpha = install(&open(&path), DemoOrg::Alpha);
        usecases::add_note(&alpha, &deal(&alpha), body).unwrap();
        let task = usecases::create_task(
            &alpha,
            "Send revised terms",
            "tomorrow",
            alpha.today(),
            Some(&deal(&alpha)),
        )
        .unwrap();
        assert_eq!(task.due, alpha.today().succ_opt());
        assert_eq!(
            task.related.as_ref().unwrap().name,
            "Northstar Robotics — Expansion"
        );
        task.rref
    };

    let alpha = install(&open(&path), DemoOrg::Alpha);
    let detail = alpha.record_detail(&deal(&alpha)).unwrap();
    assert!(
        matches!(&detail.activity[0].kind, ActivityKind::TaskCreated { subject, .. } if subject == "Send revised terms")
    );
    let ActivityKind::Note { note } = &detail.activity[1].kind else {
        panic!(
            "the note precedes the task, got {:?}",
            detail.activity[1].kind
        );
    };
    assert_eq!(note.body, body);
    assert_eq!(note.parent, deal(&alpha));
    assert!(
        detail
            .tasks
            .iter()
            .any(|t| t.rref == task_ref && !t.completed)
    );
    let agenda = alpha.agenda(alpha.today()).unwrap();
    assert!(agenda.upcoming.iter().any(|t| t.rref == task_ref));

    let done = usecases::set_task_completed(&alpha, &task_ref, true).unwrap();
    assert!(done.completed);
    let agenda = alpha.agenda(alpha.today()).unwrap();
    assert!(agenda.upcoming.iter().all(|t| t.rref != task_ref));
    let detail = alpha.record_detail(&deal(&alpha)).unwrap();
    assert!(matches!(
        &detail.activity[0].kind,
        ActivityKind::TaskCompleted { subject, .. } if subject == "Send revised terms"
    ));
    assert!(
        detail
            .tasks
            .iter()
            .any(|t| t.rref == task_ref && t.completed)
    );

    let reopened = usecases::set_task_completed(&alpha, &task_ref, false).unwrap();
    assert!(!reopened.completed);
}

#[test]
fn agenda_groups_tasks_relative_to_today() {
    let (_dir, path) = temp_db();
    let alpha = install(&open(&path), DemoOrg::Alpha);
    let today = alpha.today();
    let agenda = alpha.agenda(today).unwrap();
    let subjects =
        |tasks: &[crm_core::TaskItem]| tasks.iter().map(|t| t.subject.clone()).collect::<Vec<_>>();
    assert_eq!(
        subjects(&agenda.overdue),
        [
            "Confirm security review date",
            "Follow up on substation site visit"
        ]
    );
    assert_eq!(
        subjects(&agenda.due_today),
        [
            "Call Priya about pilot timeline",
            "Send pricing deck to Helix"
        ]
    );
    assert!(agenda.upcoming.iter().all(|t| t.due.unwrap() > today));
    assert!(agenda.overdue.iter().all(|t| t.due.unwrap() < today));
    assert!(!agenda.recent_deals.is_empty());
    assert!(agenda.recent_deals.iter().all(|d| !matches!(
        d.record.text("StageName"),
        Some("Closed Won" | "Closed Lost")
    )));
    // Seed dates are relative, so a later install day shifts them too.
    let later = DemoStore::open_in_memory(Arc::new(|| {
        Utc.with_ymd_and_hms(2030, 6, 1, 15, 0, 0).unwrap()
    }))
    .unwrap();
    let later_alpha = install(&later, DemoOrg::Alpha);
    let later_agenda = later_alpha.agenda(later_alpha.today()).unwrap();
    assert_eq!(later_agenda.overdue.len(), agenda.overdue.len());
    assert_eq!(later_agenda.due_today.len(), agenda.due_today.len());
}

#[test]
fn fixture_label_changes_need_no_code_change() {
    let org = include_str!("../../../fixtures/alpha/org.json");
    let records = include_str!("../../../fixtures/alpha/records.json");
    let relabelled = org.replace("\"label\": \"Next step\"", "\"label\": \"Next action\"");
    assert_ne!(org, relabelled);

    // Fresh database.
    let fresh = DemoStore::open_in_memory(clock()).unwrap();
    let provider = fresh
        .install(&Fixture::from_json(&relabelled, records).unwrap())
        .unwrap();
    let detail = provider.record_detail(&deal(&provider)).unwrap();
    assert_eq!(
        record_view(&detail.describe, &detail.row)
            .field("NextStep")
            .unwrap()
            .label,
        "Next action"
    );

    // Existing database keeps its data and adopts the new metadata.
    let (_dir, path) = temp_db();
    let store = open(&path);
    let original = install(&store, DemoOrg::Alpha);
    usecases::add_note(&original, &deal(&original), "kept").unwrap();
    let refreshed = store
        .install(&Fixture::from_json(&relabelled, records).unwrap())
        .unwrap();
    let detail = refreshed.record_detail(&deal(&refreshed)).unwrap();
    assert_eq!(
        record_view(&detail.describe, &detail.row)
            .field("NextStep")
            .unwrap()
            .label,
        "Next action"
    );
    assert!(
        detail
            .activity
            .iter()
            .any(|a| matches!(&a.kind, ActivityKind::Note { note } if note.body == "kept"))
    );
}

#[test]
fn related_lists_and_lookups_resolve_within_the_org() {
    let (_dir, path) = temp_db();
    let alpha = install(&open(&path), DemoOrg::Alpha);
    let scope = alpha.profile().scope.clone();
    let account = alpha
        .record_detail(&scope.record(ObjectApiName::account(), RecordId::new("001A00000NSTROB")))
        .unwrap();
    let opps = account
        .related
        .iter()
        .find(|r| r.label == "Opportunities")
        .unwrap();
    assert_eq!(opps.rows.len(), 2);
    let contacts = account
        .related
        .iter()
        .find(|r| r.label == "Contacts")
        .unwrap();
    assert!(contacts.rows.iter().any(|r| r.record.name == "Maya Chen"));

    let detail = alpha.record_detail(&deal(&alpha)).unwrap();
    let contact = detail.row.reference_label("ContactId").unwrap();
    assert_eq!(
        contact.rref,
        scope.record(ObjectApiName::contact(), RecordId::new(MAYA))
    );
    assert_eq!(contact.name, "Maya Chen");
}

#[test]
fn unknown_field_types_render_read_only() {
    let (_dir, path) = temp_db();
    let alpha = install(&open(&path), DemoOrg::Alpha);
    let detail = alpha.record_detail(&deal(&alpha)).unwrap();
    let view = record_view(&detail.describe, &detail.row);
    let site = view.field("Site_Location__c").unwrap();
    assert!(site.unsupported && !site.is_editable());
    assert!(!site.display.is_empty());
    let attempt = RecordUpdate::new(deal(&alpha), detail.record().revision)
        .set("Site_Location__c", FieldValue::Unknown("0,0".into()));
    assert_eq!(
        alpha.apply_changes(&attempt).unwrap_err().field_errors()[0].kind,
        FieldErrorKind::ReadOnly
    );
}

#[test]
fn today_is_the_local_calendar_date() {
    let store = DemoStore::open_in_memory(clock()).unwrap();
    let today = store.today();
    let utc = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    assert!((today - utc).num_days().abs() <= 1);
}
