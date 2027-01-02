//! Each location is a folder under `Mountli` in the home folder, with a place of its own in the side bar of Explorer.

use std::path::{Path, PathBuf};

use mountli_cloudfiles::Mount;
use mountli_engine::system::{Setup, Shown, System};
use tokio::{runtime::Handle, sync::watch};

/// Another place for the folders, for tests.
const FOLDERS: &str = "MOUNTLI_FOLDERS";

pub struct Folders {
    root: Option<PathBuf>,
    /// Here are the data of all locations. Two copies of Mountli with different data never touch each other's folders.
    data: PathBuf,
}

impl Folders {
    pub fn new(data: &Path) -> Self {
        let usual = || dirs::home_dir().map(|home| home.join("Mountli"));
        Self { root: std::env::var_os(FOLDERS).map(PathBuf::from).or_else(usual), data: data.to_owned() }
    }

    /// The folders that Windows knows, each with the identifier of its location.
    fn known(&self) -> Vec<(PathBuf, String)> {
        // The same folder can be written in several ways.
        let (Some(root), Ok(all)) = (&self.root, self.data.canonicalize()) else { return Vec::new() };
        let mine = |data: &Path| data.starts_with(&all).then(|| data.file_name()?.to_str().map(str::to_owned))?;
        let folders = mountli_cloudfiles::all(root).into_iter();
        folders.filter_map(|(folder, data)| mine(&data).map(|id| (folder, id))).collect()
    }
}

struct Folder {
    path: PathBuf,
    mount: Mount,
}

/// Windows does not allow every name that a person can think of.
fn possible(name: &str) -> String {
    let name: String =
        name.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '-' } else { c }).collect();
    name.trim_end_matches(['.', ' ']).to_owned()
}

impl System for Folders {
    fn keeps_files(&self) -> bool {
        true
    }

    fn costly(&self) -> Option<watch::Receiver<bool>> {
        crate::network::costly()
    }

    fn show(&self, setup: Setup<'_>, runtime: &Handle) -> Result<Box<dyn Shown>, String> {
        let root = self.root.as_ref().ok_or("this user has no home folder")?;
        let path = root.join(possible(setup.name));
        for (folder, id) in self.known() {
            if id == setup.id && folder != path {
                tracing::info!("a location has a new name, so its old folder goes");
                let _ = mountli_cloudfiles::remove(&folder);
            }
        }
        let mount = Mount::new(setup.files, setup.name, &path, runtime.clone());
        let mount = mount.map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Box::new(Folder { path, mount }))
    }

    fn only(&self, ids: &[&str]) {
        for (folder, id) in self.known() {
            if !ids.contains(&id.as_str()) {
                tracing::info!("a folder that is left over in Explorer is removed");
                if let Err(error) = mountli_cloudfiles::remove(&folder) {
                    tracing::warn!("a folder cannot be removed: {error}");
                }
            }
        }
    }
}

impl Shown for Folder {
    fn folder(&self) -> Option<PathBuf> {
        Some(self.path.clone())
    }

    /// The folder stays, as Windows itself keeps what is in it.
    fn end(self: Box<Self>) -> Result<(), String> {
        self.mount.end().map_err(|error| error.to_string())
    }

    fn remove(self: Box<Self>) -> Result<(), String> {
        let path = self.path.clone();
        self.end()?;
        mountli_cloudfiles::remove(&path).map_err(|error| error.to_string())
    }
}
