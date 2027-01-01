//! Listens to servers that say when somebody else has changed something.

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use futures_util::{StreamExt, stream};
use mountli_storage::{Heard, Result};

use crate::{Shared, db::ROOT};

/// After the connection has ended, or while there is none.
const AGAIN: Duration = Duration::from_secs(30);
/// A server that says something all the time is not asked more often than this.
const BREATH: Duration = Duration::from_secs(1);
/// So many folders are looked at if the server does not say where something has changed, those in use first.
const SOME: usize = 24;
const AT_ONCE: usize = 4;
const PATIENCE: Duration = Duration::from_secs(20);

pub async fn listen(shared: Arc<Shared>) {
    loop {
        let another = shared.another.notified();
        let storage = shared.core().storage.clone();
        let breath = BREATH.min(shared.options.ask);
        let work = async {
            match storage.watch().await {
                Ok(Some(mut watch)) => {
                    shared.core().told = watch.complete().then(|| watch.exact());
                    // Nobody has listened until now.
                    let mut heard = Ok(Heard::Somewhere);
                    while let Ok(news) = heard {
                        shared.look_where(news).await;
                        tokio::time::sleep(breath).await;
                        heard = watch.next(shared.options.ask).await;
                    }
                }
                // This server will never say anything.
                Ok(None) => std::future::pending().await,
                Err(_) => {}
            }
        };
        tokio::select! {
            () = work => {
                shared.core().told = None;
                tokio::time::sleep(AGAIN.min(shared.options.ask * 2)).await;
            }
            () = another => shared.core().told = None,
        }
    }
}

impl Shared {
    async fn look_where(self: &Arc<Self>, heard: Heard) {
        let folders = match heard {
            Heard::Folders(paths) => self.known(&paths),
            Heard::Somewhere => self.core().db.visited(SOME),
        };
        let looks =
            folders.unwrap_or_default().into_iter().map(|folder| self.refresh(folder, Duration::ZERO, PATIENCE));
        stream::iter(looks).buffer_unordered(AT_ONCE).for_each(async |_| {}).await;
    }

    /// Folders that somebody here has already looked into. All others show what they have when they are opened.
    fn known(&self, paths: &BTreeSet<String>) -> Result<Vec<i64>> {
        let core = self.core();
        let mut found = Vec::new();
        'paths: for path in paths {
            let mut at = ROOT;
            for name in path.split('/').filter(|name| !name.is_empty()) {
                let row = match core.db.at_server(at, name)? {
                    Some(row) => Some(row),
                    // Dropbox and Windows are not exact about big and small letters.
                    None => {
                        let all = core.db.children_on_server(at)?.into_iter();
                        let alike = |called: &str| called.to_lowercase() == name.to_lowercase();
                        all.into_iter().find(|row| row.there.as_ref().is_some_and(|(_, called)| alike(called)))
                    }
                };
                match row {
                    Some(row) if row.folder => at = row.id,
                    _ => continue 'paths,
                }
            }
            if at == ROOT || core.db.get(at)?.listed {
                found.push(at);
            }
        }
        Ok(found)
    }
}
