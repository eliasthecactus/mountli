//! Each location is a folder under `~/Mountli`.

use std::{
    fs,
    path::{Path, PathBuf},
};

use mountli_engine::system::{Setup, Shown, System};
use mountli_fuse::Mount;
use tokio::{runtime::Handle, sync::watch};

/// Another place for the folders, for tests and for servers.
const FOLDERS: &str = "MOUNTLI_FOLDERS";

pub struct Folders {
    root: Option<PathBuf>,
}

impl Folders {
    pub fn new() -> Self {
        let usual = || dirs::home_dir().map(|home| home.join("Mountli"));
        Self { root: std::env::var_os(FOLDERS).map(PathBuf::from).or_else(usual) }
    }
}

struct Folder {
    path: PathBuf,
    mount: Mount,
}

impl System for Folders {
    fn costly(&self) -> Option<watch::Receiver<bool>> {
        crate::network::costly()
    }

    fn show(&self, setup: Setup<'_>, runtime: &Handle) -> Result<Box<dyn Shown>, String> {
        let root = self.root.as_ref().ok_or("this user has no home folder")?;
        let path = root.join(setup.name);
        let mount = Mount::new(setup.files, setup.name, &path, setup.read_only, runtime.clone());
        let mount = mount.map_err(|error| explain(&error, &path))?;
        Ok(Box::new(Folder { path, mount }))
    }
}

fn explain(error: &std::io::Error, path: &Path) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "FUSE is missing. Install the package fuse3.".to_owned(),
        _ => format!("{}: {error}", path.display()),
    }
}

impl Shown for Folder {
    fn folder(&self) -> Option<PathBuf> {
        Some(self.path.clone())
    }

    fn end(self: Box<Self>) -> Result<(), String> {
        if let Err(error) = self.mount.end() {
            // Some program still uses it. Then the folder disappears as soon as that ends.
            tracing::info!("the folder is still in use: {error}");
            mountli_fuse::remove(&self.path).map_err(|error| error.to_string())?;
        }
        // Only goes if it is empty, and that is all that is wanted.
        let _ = fs::remove_dir(&self.path);
        Ok(())
    }
}
