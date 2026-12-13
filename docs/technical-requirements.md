# Technical requirements

## M0 · Build now

### T01 · Native application

Use Rust, Cargo, and GPUI for a native desktop UI. Target Windows first and keep macOS buildable. Use platform-appropriate modifiers, fonts, directories, and window behavior. No WebView, Electron, DOM, local web server, or browser-based UI. Keep the build reproducible with a compatible Rust toolchain and checked-in `Cargo.lock`. Prefer released dependencies. Pin any necessary Git dependency to a tested commit and document why.

Start with a small Cargo workspace. The following are responsibilities, not a requirement to create a crate for every folder.

- `apps/desktop` owns the GPUI window, views, focus, actions, tabs, and presentation state.
- `crates/crm-core` owns records, metadata, validation, use cases, and the provider contract. It must be testable without a display, SQLite, or the network.
- `crates/demo-store` owns fixture loading, SQLite migrations, local queries, and transactional writes.
- `fixtures/` holds small, versioned, synthetic examples for two orgs. `docs/` holds requirements, architecture decisions, and verification notes.

Wire the provider at startup. The UI calls application operations and receives typed results. Keep SQL, HTTP payloads, and Salesforce-specific wire formats out of views. Avoid empty placeholder crates, a separate backend, a plugin system, and generic support for unrelated CRMs.

### T02 · Interaction and visual design

Build a focused desktop tool that feels comfortable for eight hours of use. Use the first screen to show useful work immediately.

- Use a narrow navigation rail with Today, Accounts, Contacts, Opportunities, and Tasks. Put search and open record tabs at the top. Use a compact, scrollable list beside the selected record. Allow the detail view to take over at narrow widths.
- In a deal, lead with the customer, stage, amount, and close date. Put the next step and relevant editable fields above the activity history. Keep note entry and task creation within reach. Show the demo org and save status unobtrusively.
- Favor aligned columns, restrained separators, clear type hierarchy, one accent color, and visible selection and keyboard focus. Avoid giant cards, decorative charts, gratuitous animation, and inactive controls.
- Use real text controls with selection, paste, and multiline support. Support Tab traversal, Ctrl/Cmd+S to save, Escape to cancel or dismiss, and focus restoration. Ensure standard text shortcuts win when editing. Every main action must also work with a pointer.
- Handle loading, first use, empty lists, no results, validation errors, and failed saves. Test resizing and scaling. Preserve readable contrast and communicate state with text in addition to color.

### T03 · Records and metadata

Use stable record references scoped by org, user, object API name, and opaque record ID. Model Account, Contact, Opportunity, Task, and a linked note. Keep money as an exact decimal or scaled integer with currency. Keep date-only values separate from UTC timestamps. Represent missing, unchanged, and explicitly cleared fields distinctly on updates.

Define a small provider interface for listing, searching, fetching record details and layout, applying changed fields, adding a note, and creating or completing a task. A local implementation must actually perform these operations. Use typed errors for validation, denied access, stale revision, missing record, and storage failures where applicable.

Render opportunity fields from an ordered layout with API name, label, type, visibility, editability, required status, and allowed choices. Include text, date, picklist, and currency display. Render unknown readable types safely as read-only. Exclude inaccessible fields from the view model, search results, and update payloads. Validate permissions again at the provider boundary.

| Fixture | Stage choices | Layout differences |
| --- | --- | --- |
| `alpha` | Discovery, Proposal, Closed Won, Closed Lost | Editable `Renewal_Risk__c` picklist with Low, Medium, High. Amount is read-only. |
| `beta` | Qualify, Evaluate, Contract, Won, Lost | Hide `Renewal_Risk__c`. Show editable `Region__c` text. Amount is read-only. |

Use the same rendering path for both. Reuse at least one synthetic ID across orgs to test isolation. No org-name conditionals in views. A fixture-only label change should appear on a fresh demo database without changing Rust code.

### T04 · Storage and responsiveness

Use SQLite in the OS app data directory, outside the repository. Scope demo data by profile. Use schema migrations, atomic changes, parameterized queries, and idempotent seeding. Provide a temporary database for tests. Keep synthetic data separate from any future connected profile. Do not log record contents.

Keep database work off the GPUI event thread. Use a bounded worker or compatible background executor. Ignore stale search responses and prevent results from a closed tab or old profile replacing current state. Avoid an extra async runtime unless justified. Start with SQLite for search and measure before adding a separate index.

Proposed release-build targets are a usable warm launch in under two seconds and p95 local search under 100 ms over 10,000 synthetic records. Provide a repeatable opt-in benchmark using generated data, outside normal startup. Report hardware, build mode, sample size, and whether results measure a query or the visible UI. Flag unmeasured targets honestly.

### T05 · Verification and handoff

Default `cargo run -p crm-desktop` to alpha and support `cargo run -p crm-desktop -- --demo-org beta`. No network call or sign-in is required at runtime. Document installation prerequisites, commands for each OS, fixture reset instructions limited to demo data, and how to reproduce a failed save in a test.

Run `cargo fmt --all -- --check`, `cargo check --workspace`, `cargo test --workspace`, and `cargo clippy --workspace --all-targets -- -D warnings`. If the GUI cannot build on the host, run core and store tests separately. Record actual command results. For a new project, supply a minimal Windows and macOS GitHub Actions build and test matrix. Adapt to the existing CI provider if present. Do not publish artifacts.

| Acceptance check | Evidence expected |
| --- | --- |
| B01–B03 | Search and relationship tests plus a keyboard and tab walkthrough on a running desktop. Verify focus, cancellation, and empty results. |
| B04, B07 | Tests for a valid edit, invalid stage, missing required field, read-only change, hidden field injection, and alternate layout. |
| B05–B06 | Integration test that saves a note and task, reopens the database, completes the task, and verifies the correct parent and activity. |
| B07–B08 | Tests for org isolation with colliding IDs, repeat startup without duplicate seeds, and a failed write with no partial mutation. Manually verify the draft remains retryable. |

Deliver a README, the two requirements documents, and concise architecture and verification notes. Include a checklist mapping B01–B08 to code and evidence. Distinguish implemented, verified, blocked, and deferred work. A green core test suite alone does not establish that the desktop workflow runs.

## T06 · Salesforce integration design for M1

Document the following boundaries now. Do not build a live connector in M0.

- Verify org and user API access and obtain administrator approval for an External Client App. Use the system browser with OAuth authorization code flow, PKCE S256, state verification, and a registered native redirect. Never bundle a client secret. Keep refresh credentials in the OS credential store. Redact tokens and CRM data from diagnostics.
- Start with one approved sandbox and no persistent customer data cache. Scope all state to org and user, invalidate it on sign-out, and specify revocation behavior. Require explicit data retention and encryption decisions before persisting real data.
- Evaluate Salesforce UI API for layouts, record types, allowed picklists, permissions, and supported records. Confirm coverage per object and operation before choosing REST alternatives. Verify Task relationships and Notes versus Enhanced Notes semantics separately. Demo notes are a local abstraction.
- Keep Salesforce authoritative. Submit only intended, allowed field changes. Enforce server validation, preserve drafts on rejection, handle stale edits explicitly, and verify successful saves. Plan for expired sessions, limited API capacity, and ambiguous write outcomes. Avoid blind retries of creates.
- Make the first proof concrete. Open one permitted Opportunity from a sandbox, compare visible fields with Lightning for the same user, and show which workflows require a deep link. Keep production disabled.

## Primary references

Check current examples and API documentation before implementation. Record the versions actually used.

- [GPUI documentation and examples](https://gpui.rs/)
- [Salesforce UI API overview](https://developer.salesforce.com/docs/platform/user-interface/guide/ui-api-get-started.html) and [record support](https://developer.salesforce.com/docs/platform/user-interface/guide/ui-api-features-records.html)
- [Salesforce API access prerequisites](https://developer.salesforce.com/docs/platform/api-rest/guide/intro-rest-compatible-editions.html)
- [Salesforce OAuth authorization code flow](https://help.salesforce.com/s/articleView?id=sf.remoteaccess_oauth_web_server_flow.htm&language=en_US&type=5) and [OAuth for Native Apps](https://www.rfc-editor.org/rfc/rfc8252.html)
