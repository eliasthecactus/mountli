//! Where the browsers come in, with or without encryption.

use std::{
    collections::HashMap,
    io,
    net::IpAddr,
    path::Path,
    pin::Pin,
    sync::{Arc, Mutex, PoisonError},
    task::{Context, Poll},
    time::Duration,
};

use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    task::JoinSet,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
    server::TlsStream,
};

use crate::sessions::whole;

/// Whoever needs longer to say hello has no good reason.
pub const HELLO: Duration = Duration::from_secs(10);
/// So many may say hello at the same time. The others wait at the door.
const GREETINGS: usize = 200;
/// A browser opens about six connections, so this is enough for a family behind one address. Without a limit, a single
/// computer could take every place and keep all others out.
pub const FROM_ONE: usize = 60;

pub struct Door {
    listener: TcpListener,
    tls: Option<TlsAcceptor>,
    greetings: JoinSet<Option<Guest>>,
    places: Arc<Places>,
    /// Behind a proxy, everybody comes from the same address, and counting is up to the proxy.
    proxy: bool,
}

/// Somebody who came in. The place is free again when this is gone.
pub struct Guest {
    pub stream: Stream,
    pub peer: Peer,
    pub place: Option<Place>,
}

#[derive(Default)]
struct Places(Mutex<HashMap<IpAddr, usize>>);

pub struct Place(Arc<Places>, IpAddr);

impl Places {
    fn take(self: &Arc<Self>, from: IpAddr) -> Option<Place> {
        let from = whole(from);
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let taken = all.entry(from).or_default();
        if *taken >= FROM_ONE {
            return None;
        }
        *taken += 1;
        Some(Place(self.clone(), from))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut all = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(taken) = all.get_mut(&self.1) {
            *taken -= 1;
            if *taken == 0 {
                all.remove(&self.1);
            }
        }
    }
}

pub enum Stream {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

/// Who is at the other end.
#[derive(Clone, Copy)]
pub struct Peer(pub IpAddr);

impl Door {
    pub fn new(listener: TcpListener, tls: Option<TlsAcceptor>, proxy: bool) -> Self {
        Self { listener, tls, greetings: JoinSet::new(), places: Arc::default(), proxy }
    }

    /// The next one who said hello. Nobody is lost if this is dropped while it waits.
    pub async fn next(&mut self) -> Guest {
        loop {
            tokio::select! {
                Some(greeted) = self.greetings.join_next() => {
                    if let Ok(Some(guest)) = greeted {
                        return guest;
                    }
                }
                arrived = self.listener.accept(), if self.greetings.len() < GREETINGS => {
                    let (stream, from) = match arrived {
                        Ok(arrived) => arrived,
                        // Mostly, too many files are open. That gets better, and not by asking again at once.
                        Err(error) => {
                            tracing::warn!("nobody can come in: {error}");
                            tokio::time::sleep(Duration::from_millis(200)).await;
                            continue;
                        }
                    };
                    let place = if self.proxy { None } else { Some(self.places.take(from.ip())) };
                    let place = match place {
                        Some(None) => continue,
                        place => place.flatten(),
                    };
                    let _ = stream.set_nodelay(true);
                    let peer = Peer(from.ip());
                    let Some(tls) = self.tls.clone() else {
                        return Guest { stream: Stream::Plain(stream), peer, place };
                    };
                    self.greetings.spawn(async move {
                        let stream = tokio::time::timeout(HELLO, tls.accept(stream)).await.ok()?.ok()?;
                        Some(Guest { stream: Stream::Tls(Box::new(stream)), peer, place })
                    });
                }
            }
        }
    }
}

/// The certificate with everything that belongs to it, and its key.
pub fn certificate(certificate: &Path, key: &Path) -> io::Result<TlsAcceptor> {
    let wrong = |path: &Path, error: &dyn std::fmt::Display| {
        io::Error::other(format!("Mountli cannot use {}: {error}", path.display()))
    };
    let chain = CertificateDer::pem_file_iter(certificate)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|error| wrong(certificate, &error))?;
    let secret = PrivateKeyDer::from_pem_file(key).map_err(|error| wrong(key, &error))?;
    let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .and_then(|config| config.with_no_client_auth().with_single_cert(chain, secret))
        .map_err(|error| wrong(certificate, &error))?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(config)))
}

impl AsyncRead for Stream {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, into: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_read(cx, into),
            Self::Tls(stream) => Pin::new(stream).poll_read(cx, into),
        }
    }
}

impl AsyncWrite for Stream {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, bytes: &[u8]) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_write(cx, bytes),
            Self::Tls(stream) => Pin::new(stream).poll_write(cx, bytes),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
            Self::Tls(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::Tls(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}
