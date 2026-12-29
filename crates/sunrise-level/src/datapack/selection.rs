//! What a world's saved pack selection and its pack folders say, or why they cannot be read.
use super::DataPack;
use std::{
    fmt,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

/// Why a world's packs or its saved selection are not fully known.
#[derive(Debug)]
pub enum PackSelectionError {
    /// A pack folder, or something in it, could not be read.
    Discover { path: PathBuf, source: io::Error },
    /// `datapacks.json` exists but could not be read.
    Read { path: PathBuf, source: io::Error },
    /// `datapacks.json` holds no valid selection.
    Parse {
        path: PathBuf,
        source: serde_json::Error,
    },
}
impl PackSelectionError {
    pub(super) fn discover(path: &Path, source: io::Error) -> Self {
        Self::Discover {
            path: path.to_path_buf(),
            source,
        }
    }
}
impl fmt::Display for PackSelectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Discover { path, source } => {
                write!(f, "failed to list packs in {}: {source}", path.display())
            }
            Self::Read { path, source } => {
                write!(f, "failed to read {}: {source}", path.display())
            }
            Self::Parse { path, source } => {
                write!(f, "failed to parse {}: {source}", path.display())
            }
        }
    }
}
impl std::error::Error for PackSelectionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Discover { source, .. } | Self::Read { source, .. } => Some(source),
            Self::Parse { source, .. } => Some(source),
        }
    }
}

/// A discovery that could not read everything: a pack missing from `packs` may still exist.
pub struct IncompleteDiscovery {
    pub packs: Vec<DataPack>,
    pub errors: Vec<PackSelectionError>,
}
impl IncompleteDiscovery {
    /// Logs the errors and returns the packs found, for a caller that saves no selection.
    pub fn warn_and_take_packs(self) -> Vec<DataPack> {
        for error in &self.errors {
            log::warn!("Sunrise: {error}");
        }
        self.packs
    }
}
impl fmt::Debug for IncompleteDiscovery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids: Vec<&str> = self.packs.iter().map(|pack| pack.id.as_str()).collect();
        f.debug_struct("IncompleteDiscovery")
            .field("packs", &ids)
            .field("errors", &self.errors)
            .finish()
    }
}

/// `packs` when nothing failed, else what was found with the errors.
pub(super) fn discovered(
    packs: Vec<DataPack>,
    errors: Vec<PackSelectionError>,
) -> Result<Vec<DataPack>, IncompleteDiscovery> {
    if errors.is_empty() {
        Ok(packs)
    } else {
        Err(IncompleteDiscovery { packs, errors })
    }
}

/// The paths in `dir`; a missing folder is empty, and every failed read goes to `errors`.
pub(super) fn entries(dir: &Path, errors: &mut Vec<PackSelectionError>) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            errors.push(PackSelectionError::discover(dir, error));
            return Vec::new();
        }
    };
    let mut paths = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => paths.push(entry.path()),
            Err(error) => errors.push(PackSelectionError::discover(dir, error)),
        }
    }
    paths
}

/// A folder pack's `pack.mcmeta`; `None` when it has no such regular file.
pub(super) fn read_metadata(pack: &Path) -> Result<Option<Vec<u8>>, PackSelectionError> {
    let path = pack.join("pack.mcmeta");
    match std::fs::read(&path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::IsADirectory
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(PackSelectionError::discover(&path, error)),
    }
}

/// `DataPackConfig`: the pack ids a world enables, lowest priority first, and those it disables.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct SavedSelection {
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
}
impl SavedSelection {
    /// The selection in `<world>/datapacks.json`; empty when the world has no such file.
    pub fn read(world: &Path) -> Result<Self, PackSelectionError> {
        let path = world.join("datapacks.json");
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => return Err(PackSelectionError::Read { path, source }),
        };
        serde_json::from_slice(&bytes).map_err(|source| PackSelectionError::Parse { path, source })
    }
    /// [`Self::read`] for a caller that saves no selection: a failure is logged and selects nothing.
    pub fn read_or_warn(world: &Path) -> Self {
        Self::read(world).unwrap_or_else(|error| {
            log::warn!("Sunrise: {error}; using the default data pack selection");
            Self::default()
        })
    }
    /// `enabled` out of the repository `available`: every other available pack is disabled
    /// (`MinecraftServer.getSelectedPacks`), so a pack that is gone leaves the lists.
    pub fn of<'a>(
        available: impl Iterator<Item = &'a str>,
        enabled: &[String],
        vanilla_disabled: bool,
    ) -> Self {
        Self {
            enabled: enabled.to_vec(),
            disabled: available
                .filter(|id| !enabled.iter().any(|on| on == id))
                .chain(vanilla_disabled.then_some("vanilla"))
                .map(str::to_owned)
                .collect(),
        }
    }
    /// Whether the built-in `vanilla` pack is off (`DataPackConfig` keeps it in `Disabled`).
    pub fn vanilla_disabled(&self) -> bool {
        self.disabled.iter().any(|id| id == "vanilla")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datapack::{discover_folder_with, temp_folder};
    use crate::pack_meta::DirectoryValidator;

    #[test]
    fn only_a_missing_pack_folder_is_an_empty_one() {
        let world = temp_folder().unwrap();
        let folder = world.join("datapacks");
        let missing = discover_folder_with(&folder, &DirectoryValidator::default());
        std::fs::write(&folder, "not a folder").unwrap();
        let unreadable = discover_folder_with(&folder, &DirectoryValidator::default());
        std::fs::remove_dir_all(&world).unwrap();
        assert!(missing.unwrap().is_empty());
        let Err(incomplete) = unreadable else {
            panic!("a pack folder that cannot be listed was taken as empty");
        };
        assert!(matches!(
            incomplete.errors.as_slice(),
            [PackSelectionError::Discover { path, .. }] if *path == folder
        ));
    }

    #[test]
    fn only_a_missing_selection_is_an_empty_one() {
        let world = temp_folder().unwrap();
        let missing = SavedSelection::read(&world);
        let file = world.join("datapacks.json");
        let read = |text: &str| {
            std::fs::write(&file, text).unwrap();
            SavedSelection::read(&world)
        };
        let malformed = [r#"{"enabled":["file/a""#, r#"{"enabled":"file/a"}"#].map(read);
        let partial = read(r#"{"disabled":["vanilla"]}"#);
        std::fs::remove_dir_all(&world).unwrap();
        assert_eq!(missing.unwrap(), SavedSelection::default());
        for result in malformed {
            assert!(matches!(
                result,
                Err(PackSelectionError::Parse { path, .. }) if path == file
            ));
        }
        assert!(partial.unwrap().vanilla_disabled());
    }
}
