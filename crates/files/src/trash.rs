//! Brings back what was deleted, where the server keeps it.

use std::time::Duration;

use mountli_storage::{Error, Result, Trash};

use crate::{Files, db::ROOT};

impl Files {
    pub async fn trash(&self) -> Result<Trash> {
        let storage = self.shared.core().storage.clone();
        storage.trash().await
    }

    /// Answers with the path that it has now. Every program sees it at once.
    pub async fn recover(&self, id: &str) -> Result<String> {
        self.shared.may_change()?;
        let storage = self.shared.core().storage.clone();
        let path = storage.recover(id).await?;
        // It is back, whatever happens to this look. The next one shows it as well.
        if let Err(error) = self.look_around(&path).await {
            tracing::info!("what came back from the trash is not to be seen yet: {}", error.kind());
        }
        Ok(path)
    }

    /// Asks the server for the folder around this path, and on the way there for every folder that is new.
    async fn look_around(&self, path: &str) -> Result<()> {
        let mut folder = ROOT;
        let (above, _) = path.rsplit_once('/').unwrap_or_default();
        for name in above.split('/').filter(|name| !name.is_empty()) {
            let known = self.shared.core().db.at_server(folder, name)?;
            let found = match known {
                Some(row) => Some(row),
                None => {
                    self.shared.clone().look_at(folder, Duration::ZERO).await?;
                    self.shared.core().db.at_server(folder, name)?
                }
            };
            folder = found.filter(|row| row.folder).ok_or(Error::Absent)?.id;
        }
        self.shared.clone().look_at(folder, Duration::ZERO).await
    }
}
