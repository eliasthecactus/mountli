//! Goes back to an earlier version that the server has kept.

use std::{fs::File, io::Write, time::Duration};

use futures_util::StreamExt;
use mountli_storage::{Error, Expect, Progress, Result, Source, Storage, Version};

use crate::{Files, here, here_or_full};

impl Files {
    pub async fn versions(&self, id: u64) -> Result<Vec<Version>> {
        let (storage, path) = {
            let core = self.shared.core();
            (core.storage.clone(), core.db.server_path(id as i64)?)
        };
        storage.versions(&path).await
    }

    /// Sends the old content as a new version. So nothing is lost, and every device hears about it in the usual way.
    pub async fn restore(&self, id: u64, version: &str) -> Result<()> {
        self.shared.may_change()?;
        let (storage, path, mark, folder, store) = {
            let core = self.shared.core();
            let row = core.db.get(id as i64)?;
            let settled = !row.changed() && !core.written(row.id) && core.db.alive(row.id)?;
            let (Some(mark), Some((folder, _))) = (row.mark.filter(|_| settled), row.there) else {
                return Err(Error::Refused("the last changes of this file are not on the server yet".to_owned()));
            };
            (core.storage.clone(), core.db.server_path(row.id)?, mark, folder, core.db.next_store()?)
        };
        let found =
            storage.versions(&path).await?.into_iter().find(|found| found.id == version).ok_or(Error::Absent)?;
        let copy = self.shared.content_path(store);
        let sent = async {
            fetch(&storage, &path, &found, &copy).await?;
            let source = Source::file(&copy, None)?;
            storage.replace(&path, &Expect::Same(mark), &source, &Progress::default()).await
        }
        .await;
        self.shared.core().discard(&self.shared, 0, store);
        sent?;
        self.shared.clone().look_at(folder, Duration::ZERO).await
    }
}

async fn fetch(storage: &Storage, path: &str, version: &Version, to: &std::path::Path) -> Result<()> {
    let mut file = File::create(to).map_err(here)?;
    let mut pieces = storage.version(path, version).await?;
    let mut size = 0;
    while let Some(piece) = pieces.next().await {
        let piece = piece?;
        file.write_all(&piece).map_err(here_or_full)?;
        size += piece.len() as u64;
    }
    // Half of it would be worse than nothing.
    if size == version.size {
        Ok(())
    } else {
        Err(Error::Unreachable("the version did not arrive completely".to_owned()))
    }
}
