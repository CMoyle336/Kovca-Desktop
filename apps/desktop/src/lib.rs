//! CRM Desktop: a native, keyboard-first CRM workspace built with GPUI.
//!
//! The binary is a thin wrapper around [`run`]; views live here so UI tests
//! drive the production code.

pub mod actions;
pub mod app;
pub mod automation;
pub mod cli;
pub mod layout;
pub mod list_view;
pub mod record_page;
pub mod search;
pub mod session;
pub mod today;
pub mod ui;
pub mod workspace;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use demo_store::{DemoOrg, DemoStore, demo_database_path};

pub use cli::Cli;

/// The default per-user data directory, e.g.
/// `%LOCALAPPDATA%\Kovca\CRM Desktop\data` or
/// `~/Library/Application Support/com.Kovca.CRM-Desktop`.
pub fn default_data_dir() -> anyhow::Result<PathBuf> {
    directories::ProjectDirs::from("com", "Kovca", "CRM Desktop")
        .map(|dirs| dirs.data_local_dir().to_path_buf())
        .context("couldn't determine the user data directory")
}

/// Where a demo profile keeps its window layout and preferences.
pub fn demo_profile_dir(data_dir: &Path, org: DemoOrg) -> PathBuf {
    data_dir.join("profiles").join(format!("demo-{org}"))
}

/// Deletes the demo database and saved layouts so the next launch reseeds.
pub fn reset_demo(data_dir: &Path) -> anyhow::Result<()> {
    let db = demo_database_path(data_dir);
    for suffix in ["", "-wal", "-shm"] {
        let path = PathBuf::from(format!("{}{suffix}", db.display()));
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("couldn't remove {}", path.display()));
            }
        }
    }
    for org in DemoOrg::ALL {
        let layout = layout::layout_path(&demo_profile_dir(data_dir, org));
        if layout.exists() {
            std::fs::remove_file(&layout)
                .with_context(|| format!("couldn't remove {}", layout.display()))?;
        }
    }
    Ok(())
}

/// Opens the demo store, seeds or refreshes the selected org, and runs the app.
pub fn run(cli: Cli) -> anyhow::Result<()> {
    let data_dir = match &cli.data_dir {
        Some(dir) => dir.clone(),
        None => default_data_dir()?,
    };
    if cli.reset_demo {
        reset_demo(&data_dir)?;
    }
    let started = std::time::Instant::now();
    let db_path = demo_database_path(&data_dir);
    let store = DemoStore::open(&db_path)
        .with_context(|| format!("couldn't open {}", db_path.display()))?;
    let fixture = cli
        .org
        .fixture()
        .context("the bundled demo fixtures are invalid")?;
    let provider = Arc::new(
        store
            .install(&fixture)
            .context("couldn't prepare demo data")?,
    );
    let metadata = crm_core::CrmProvider::metadata(provider.as_ref())
        .map_err(|e| anyhow::anyhow!(e.user_message()))?;
    log::info!("demo store ready in {:?}", started.elapsed());

    let layout_path = layout::layout_path(&demo_profile_dir(&data_dir, cli.org));
    let automation = match &cli.automation {
        Some(path) => Some(automation::Script::load(path)?),
        None => None,
    };
    let notify = !cli.no_notifications;
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.set_app_identity(app::APP_ID, app::APP_NAME);
            let demo: Arc<dyn session::DemoControls> = provider.clone();
            app::start(
                app::Startup {
                    provider,
                    metadata,
                    demo: Some(demo),
                    layout_path: Some(layout_path),
                    notify_due_tasks: notify,
                },
                cx,
            );
            if let Some(script) = automation {
                automation::run(script, cx);
            }
            log::info!(
                "first window requested {:?} after launch",
                started.elapsed()
            );
        });
    Ok(())
}
