//! The side of the extension: asks the app.

use std::{
    io::{BufRead, BufReader, ErrorKind, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use serde::Deserialize;

use crate::ask::{Ask, Question, Refusal, Reply};

/// Longer than the app itself waits for a server that says nothing.
const PATIENCE: Duration = Duration::from_secs(50);

/// One location, as the extension sees it.
pub struct Desk {
    pub socket: PathBuf,
    pub location: String,
}

/// One question. Somebody else can take it back.
#[derive(Default)]
pub struct Call(Mutex<State>);

#[derive(Default)]
struct State {
    cancelled: bool,
    stream: Option<UnixStream>,
}

impl Call {
    pub fn cancel(&self) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.cancelled = true;
        if let Some(stream) = &state.stream {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).cancelled
    }

    fn begin(&self, stream: &UnixStream) -> std::io::Result<()> {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.cancelled {
            return Err(ErrorKind::ConnectionAborted.into());
        }
        state.stream = Some(stream.try_clone()?);
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Line {
    /// Bytes of a file that are here so far.
    Arrived(u64),
    Reply(Reply),
    Refusal(Refusal),
}

impl Desk {
    /// Waits for the answer.
    pub fn ask(&self, ask: Ask, call: &Call, mut arrived: impl FnMut(u64)) -> Result<Reply, Refusal> {
        let lost = |error: std::io::Error| match call.is_cancelled() {
            true => Refusal::new("cancelled", "this was cancelled"),
            false => Refusal::new("asleep", format!("Mountli is not running ({error})")),
        };
        let question = Question { location: self.location.clone(), ask };
        let mut text = serde_json::to_string(&question).map_err(|error| Refusal::new("question", error))?;
        text.push('\n');
        let mut stream = UnixStream::connect(&self.socket).map_err(lost)?;
        call.begin(&stream).map_err(lost)?;
        stream.set_read_timeout(Some(PATIENCE)).map_err(lost)?;
        stream.write_all(text.as_bytes()).map_err(lost)?;
        for line in BufReader::new(stream).lines() {
            let line = serde_json::from_str(&line.map_err(lost)?);
            match line.map_err(|error| Refusal::new("question", error))? {
                Line::Arrived(bytes) => arrived(bytes),
                Line::Reply(reply) => return Ok(reply),
                Line::Refusal(refusal) => return Err(refusal),
            }
        }
        Err(lost(ErrorKind::UnexpectedEof.into()))
    }
}
