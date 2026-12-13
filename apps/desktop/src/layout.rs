//! Persisted workspace layout: open windows with their bounds, sections, and
//! tabs, plus appearance preference. One JSON file per profile, written
//! atomically (temp file + rename) off the UI thread.

use std::path::{Path, PathBuf};

use crm_core::{ObjectApiName, RecordId};
use serde::{Deserialize, Serialize};

pub const LAYOUT_VERSION: u32 = 1;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub version: u32,
    #[serde(default)]
    pub theme: ThemePreference,
    #[serde(default)]
    pub windows: Vec<WindowLayout>,
    /// Task IDs already announced in a desktop notification, with the day.
    #[serde(default)]
    pub notified: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowLayout {
    #[serde(default)]
    pub bounds: Option<SavedBounds>,
    #[serde(default)]
    pub section: SavedSection,
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
    #[serde(default)]
    pub active_tab: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SavedSection {
    #[default]
    Today,
    Object {
        object: ObjectApiName,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTab {
    pub object: ObjectApiName,
    pub id: RecordId,
    #[serde(default)]
    pub preview: bool,
}

impl Layout {
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::empty();
        };
        match serde_json::from_str::<Layout>(&text) {
            Ok(layout) if layout.version == LAYOUT_VERSION => layout,
            Ok(_) | Err(_) => {
                log::warn!("ignoring unreadable layout file");
                Self::empty()
            }
        }
    }

    pub fn empty() -> Self {
        Self {
            version: LAYOUT_VERSION,
            ..Self::default()
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, text)?;
        std::fs::rename(&temp, path)
    }
}

/// Where a profile keeps its layout.
pub fn layout_path(profile_dir: &Path) -> PathBuf {
    profile_dir.join("layout.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_round_trips_through_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = layout_path(dir.path());
        let layout = Layout {
            version: LAYOUT_VERSION,
            theme: ThemePreference::Dark,
            windows: vec![WindowLayout {
                bounds: Some(SavedBounds {
                    x: -1200.0,
                    y: 40.0,
                    width: 1280.0,
                    height: 800.0,
                    maximized: false,
                }),
                section: SavedSection::Object {
                    object: ObjectApiName::opportunity(),
                },
                tabs: vec![SavedTab {
                    object: ObjectApiName::opportunity(),
                    id: RecordId::new("006A00000NSREXP"),
                    preview: false,
                }],
                active_tab: Some(0),
            }],
            notified: vec![],
        };
        layout.save(&path).unwrap();
        assert_eq!(Layout::load(&path), layout);
    }

    #[test]
    fn unreadable_layouts_fall_back_to_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = layout_path(dir.path());
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(Layout::load(&path), Layout::empty());
        assert_eq!(
            Layout::load(&dir.path().join("missing.json")),
            Layout::empty()
        );
    }
}
