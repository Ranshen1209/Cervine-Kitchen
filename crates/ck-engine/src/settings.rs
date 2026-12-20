use ck_common::{write_file_atomic, CkResult};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectStructure {
    #[default]
    Layered,
    Split,
    Single,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KitchenSettings {
    pub work_root: String,
    pub project_structure: ProjectStructure,
    pub auto_unpack: bool,
    pub keep_imported_archive: bool,
    pub selinux_patch: bool,
    pub threads: usize,
    pub external_tools_dir: String,
    pub active_project: Option<String>,
}

fn default_work_root_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let trimmed = profile.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed)
                .join("Documents")
                .join("Cervine-Kitchen");
        }
    }

    #[cfg(not(target_os = "windows"))]
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed)
                .join("Documents")
                .join("Cervine-Kitchen");
        }
    }

    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("work")
}

impl Default for KitchenSettings {
    fn default() -> Self {
        let default_work = default_work_root_dir();
        Self {
            work_root: default_work.display().to_string(),
            project_structure: ProjectStructure::Layered,
            auto_unpack: false,
            keep_imported_archive: false,
            selinux_patch: true,
            threads: 0,
            external_tools_dir: String::new(),
            active_project: None,
        }
    }
}

/// Partial settings update payload for `PUT /api/settings`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    pub work_root: Option<String>,
    pub project_structure: Option<ProjectStructure>,
    pub auto_unpack: Option<bool>,
    pub keep_imported_archive: Option<bool>,
    pub selinux_patch: Option<bool>,
    pub threads: Option<usize>,
    pub external_tools_dir: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub active_project: Option<Option<String>>,
}

fn deserialize_double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(Option::deserialize(deserializer)?))
}

impl KitchenSettings {
    pub fn with_work_root(work_root: impl Into<PathBuf>) -> Self {
        let root: PathBuf = work_root.into();
        Self {
            work_root: root.display().to_string(),
            ..Self::default()
        }
    }

    pub fn work_root_path(&self) -> PathBuf {
        let trimmed = self.work_root.trim();
        if trimmed.is_empty() {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join("work")
        } else {
            PathBuf::from(trimmed)
        }
    }

    pub fn external_tools_path(&self) -> Option<PathBuf> {
        let trimmed = self.external_tools_dir.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(PathBuf::from(trimmed))
        }
    }

    pub fn load(config_path: &Path) -> CkResult<Self> {
        let raw = fs::read_to_string(config_path)?;
        let settings: Self = serde_json::from_str(&raw)?;
        Ok(settings)
    }

    pub fn load_or_default(config_path: &Path) -> Self {
        Self::load(config_path).unwrap_or_default()
    }

    pub fn save(&self, config_path: &Path) -> CkResult<()> {
        let bytes = serde_json::to_vec_pretty(self)?;
        write_file_atomic(config_path, &bytes)
    }

    pub fn apply_patch(&mut self, patch: SettingsPatch) {
        if let Some(work_root) = patch.work_root {
            if !work_root.trim().is_empty() {
                self.work_root = work_root;
            }
        }
        if let Some(structure) = patch.project_structure {
            self.project_structure = structure;
        }
        if let Some(auto_unpack) = patch.auto_unpack {
            self.auto_unpack = auto_unpack;
        }
        if let Some(keep_imported_archive) = patch.keep_imported_archive {
            self.keep_imported_archive = keep_imported_archive;
        }
        if let Some(selinux_patch) = patch.selinux_patch {
            self.selinux_patch = selinux_patch;
        }
        if let Some(threads) = patch.threads {
            self.threads = threads;
        }
        if let Some(external_tools_dir) = patch.external_tools_dir {
            self.external_tools_dir = external_tools_dir;
        }
        if let Some(active_project) = patch.active_project {
            self.active_project = active_project;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn settings_roundtrip_and_patch() {
        let dir = tempdir().unwrap();
        let cfg_path = dir.path().join("settings.json");

        let mut settings = KitchenSettings::with_work_root(dir.path().join("work"));
        settings.project_structure = ProjectStructure::Split;
        settings.active_project = Some("demo".to_string());
        settings.save(&cfg_path).unwrap();

        let loaded = KitchenSettings::load(&cfg_path).unwrap();
        assert_eq!(loaded, settings);

        let patch: SettingsPatch =
            serde_json::from_str(r#"{"autoUnpack": true, "activeProject": null}"#).unwrap();
        let mut patched = loaded;
        patched.apply_patch(patch);
        assert!(patched.auto_unpack);
        assert_eq!(patched.active_project, None);
    }
}
