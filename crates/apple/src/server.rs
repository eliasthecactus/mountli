//! The side of the app: answers the extension. Every question has a connection of its own, so that a slow one does not
//! hold up the others, and so that hanging up means that nobody wants the answer any more.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use mountli_files::Files;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
};

use crate::ask::{Question, Refusal, answer};

/// No question is longer. Names have 255 bytes, paths about a thousand.
const LONGEST: u64 = 64 << 10;

/// Runs until it is dropped. `files` finds the files of a location by its number.
pub async fn serve(listener: UnixListener, files: impl Fn(&str) -> Option<Files> + Send + Sync + 'static) {
    let files = Arc::new(files);
    let mut calls = tokio::task::JoinSet::new();
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let files = files.clone();
                calls.spawn(async move { converse(stream, &*files).await });
            }
            Err(error) => {
                tracing::warn!("a question of the system got lost: {error}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        while calls.try_join_next().is_some() {}
    }
}

async fn converse(stream: UnixStream, files: &(impl Fn(&str) -> Option<Files> + ?Sized)) {
    let (read, mut write) = stream.into_split();
    let mut read = BufReader::new(read.take(LONGEST));
    let mut line = String::new();
    if read.read_line(&mut line).await.is_err() || line.is_empty() {
        return;
    }
    let arrived = AtomicU64::new(0);
    let work = async {
        let question: Question = serde_json::from_str(&line).map_err(|error| Refusal::new("question", error))?;
        let files = files(&question.location)
            .ok_or_else(|| Refusal::new("unknown", "Mountli does not know this location, or it is not connected"))?;
        answer(&files, question.ask, |bytes| {
            arrived.fetch_add(bytes, Ordering::Relaxed);
        })
        .await
    };
    tokio::pin!(work);
    let mut told = 0;
    let result = loop {
        let mut nothing = [0; 1];
        tokio::select! {
            result = &mut work => break result,
            // The other side never says a second thing. If this ends, it has hung up.
            _ = read.read(&mut nothing) => return,
            () = tokio::time::sleep(Duration::from_millis(200)) => {
                let now = arrived.load(Ordering::Relaxed);
                if now > told {
                    told = now;
                    if say(&mut write, &json!({ "arrived": now })).await.is_err() {
                        return;
                    }
                }
            }
        }
    };
    let end = match result {
        Ok(reply) => json!({ "reply": reply }),
        Err(refusal) => {
            tracing::debug!("a question of the system is refused: {}", refusal.code());
            json!({ "refusal": refusal })
        }
    };
    let _ = say(&mut write, &end).await;
}

async fn say(write: &mut (impl AsyncWriteExt + Unpin), value: &Value) -> std::io::Result<()> {
    let mut line = value.to_string();
    line.push('\n');
    write.write_all(line.as_bytes()).await
}
