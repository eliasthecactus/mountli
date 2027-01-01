//! The answers to the kernel.

use std::{
    collections::HashMap,
    ffi::OsStr,
    io,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use fuser::{
    Errno, FileHandle, Filesystem, FopenFlags, Generation, INodeNo, InitFlags, KernelConfig, LockOwner, OpenFlags,
    ReplyAttr, ReplyData, ReplyDirectory, ReplyDirectoryPlus, ReplyEmpty, ReplyEntry, ReplyOpen, ReplyStatx, Request,
    StatxMask,
};
use mountli_storage::{Error, Storage};
use tokio::{runtime::Handle, sync::mpsc};

use crate::tree::{FRESH, Listing, Tree};

/// One question about the content of an open file.
struct Question {
    offset: u64,
    size: u32,
    reply: ReplyData,
}

struct Shared {
    storage: Storage,
    tree: Mutex<Tree>,
}

pub struct Files {
    shared: Arc<Shared>,
    runtime: Handle,
    open: Mutex<(u64, HashMap<u64, mpsc::UnboundedSender<Question>>)>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn number(error: &Error) -> Errno {
    match error {
        Error::Absent => Errno::ENOENT,
        Error::Login | Error::Refused => Errno::EACCES,
        Error::Unreachable(_) | Error::Address(_) => Errno::EIO,
    }
}

impl Shared {
    async fn list(&self, folder: u64) -> Result<Arc<Listing>, Errno> {
        let path = {
            let tree = lock(&self.tree);
            if let Some(listing) = tree.listing(folder) {
                return Ok(listing);
            }
            tree.get(folder).ok_or(Errno::ENOENT)?.path.clone()
        };
        let entries = self.storage.list(&path).await.map_err(|error| {
            tracing::warn!("a folder cannot be listed: {}", kind(&error));
            number(&error)
        })?;
        Ok(lock(&self.tree).store(folder, entries))
    }
}

/// For the log, which never contains names or addresses.
fn kind(error: &Error) -> &'static str {
    match error {
        Error::Absent => "it is not there",
        Error::Login => "the login is not accepted",
        Error::Refused => "the server refuses",
        Error::Unreachable(_) => "the server is not reachable",
        Error::Address(_) => "the address is wrong",
    }
}

impl Files {
    pub fn new(storage: Storage, runtime: Handle) -> Self {
        let shared = Arc::new(Shared { storage, tree: Mutex::new(Tree::new()) });
        Self { shared, runtime, open: Mutex::default() }
    }
}

impl Filesystem for Files {
    fn init(&mut self, _: &Request, config: &mut KernelConfig) -> io::Result<()> {
        // Without this the kernel asks for every single file of a folder again.
        let _ = config.add_capabilities(InitFlags::FUSE_DO_READDIRPLUS | InitFlags::FUSE_READDIRPLUS_AUTO);
        let _ = config.set_max_readahead(1 << 20);
        Ok(())
    }

    fn lookup(&self, _: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let Some(name) = name.to_str().map(str::to_owned) else { return reply.error(Errno::ENOENT) };
        let shared = self.shared.clone();
        self.runtime.spawn(async move {
            let listing = match shared.list(parent.0).await {
                Ok(listing) => listing,
                Err(error) => return reply.error(error),
            };
            let tree = lock(&shared.tree);
            match listing.names.get(&name).and_then(|child| Some(tree.get(*child)?.about(*child))) {
                Some(about) => reply.entry(&FRESH, &about, Generation(0)),
                None => reply.error(Errno::ENOENT),
            }
        });
    }

    fn getattr(&self, _: &Request, file: INodeNo, _: Option<FileHandle>, reply: ReplyAttr) {
        match lock(&self.shared.tree).get(file.0) {
            Some(node) => reply.attr(&FRESH, &node.about(file.0)),
            None => reply.error(Errno::ENOENT),
        }
    }

    fn open(&self, _: &Request, file: INodeNo, _: OpenFlags, _: bool, reply: ReplyOpen) {
        let Some((path, size)) = lock(&self.shared.tree).get(file.0).map(|node| (node.path.clone(), node.entry.size))
        else {
            return reply.error(Errno::ENOENT);
        };
        let mut reader = self.shared.storage.open(&path, size);
        // One task for each open file. It answers in the order in which the kernel asks.
        let (sender, mut questions) = mpsc::unbounded_channel::<Question>();
        self.runtime.spawn(async move {
            while let Some(Question { offset, size, reply }) = questions.recv().await {
                match reader.read(offset..offset + u64::from(size)).await {
                    Ok(bytes) => reply.data(&bytes),
                    Err(error) => {
                        tracing::warn!("a file cannot be read: {}", kind(&error));
                        reply.error(number(&error));
                    }
                }
            }
        });
        let mut open = lock(&self.open);
        open.0 += 1;
        let handle = open.0;
        open.1.insert(handle, sender);
        reply.opened(FileHandle(handle), FopenFlags::FOPEN_KEEP_CACHE);
    }

    fn read(
        &self,
        _: &Request,
        _: INodeNo,
        handle: FileHandle,
        offset: u64,
        size: u32,
        _: OpenFlags,
        _: Option<LockOwner>,
        reply: ReplyData,
    ) {
        match lock(&self.open).1.get(&handle.0) {
            // If the task is gone, so is the reply, and the kernel gets an error for it.
            Some(questions) => drop(questions.send(Question { offset, size, reply })),
            None => reply.error(Errno::EBADF),
        }
    }

    /// The kernel then uses `getattr`, which says the same.
    fn statx(&self, _: &Request, _: INodeNo, _: Option<FileHandle>, _: StatxMask, reply: ReplyStatx) {
        reply.error(Errno::ENOSYS);
    }

    /// There is nothing to write. The kernel remembers this answer and does not ask again.
    fn flush(&self, _: &Request, _: INodeNo, _: FileHandle, _: LockOwner, reply: ReplyEmpty) {
        reply.error(Errno::ENOSYS);
    }

    fn release(
        &self,
        _: &Request,
        _: INodeNo,
        handle: FileHandle,
        _: OpenFlags,
        _: Option<LockOwner>,
        _: bool,
        reply: ReplyEmpty,
    ) {
        lock(&self.open).1.remove(&handle.0);
        reply.ok();
    }

    fn readdir(&self, _: &Request, folder: INodeNo, _: FileHandle, offset: u64, mut reply: ReplyDirectory) {
        let shared = self.shared.clone();
        self.runtime.spawn(async move {
            let listing = match shared.list(folder.0).await {
                Ok(listing) => listing,
                Err(error) => return reply.error(error),
            };
            let tree = lock(&shared.tree);
            for (place, child, name) in rows(&tree, folder.0, &listing).skip(offset as usize) {
                let Some(node) = tree.get(child) else { continue };
                if reply.add(INodeNo(child), place, node.kind(), name) {
                    break;
                }
            }
            reply.ok();
        });
    }

    fn readdirplus(&self, _: &Request, folder: INodeNo, _: FileHandle, offset: u64, mut reply: ReplyDirectoryPlus) {
        let shared = self.shared.clone();
        self.runtime.spawn(async move {
            let listing = match shared.list(folder.0).await {
                Ok(listing) => listing,
                Err(error) => return reply.error(error),
            };
            let tree = lock(&shared.tree);
            for (place, child, name) in rows(&tree, folder.0, &listing).skip(offset as usize) {
                let Some(node) = tree.get(child) else { continue };
                if reply.add(place, name, &FRESH, &node.about(child), Generation(0)) {
                    break;
                }
            }
            reply.ok();
        });
    }
}

/// Everything in a folder, each with the place where the next question goes on.
fn rows<'a>(tree: &'a Tree, folder: u64, listing: &'a Listing) -> impl Iterator<Item = (u64, u64, &'a str)> {
    let parent = tree.get(folder).map_or(1, |node| node.parent);
    let names =
        listing.order.iter().map(|child| (*child, tree.get(*child).map_or("", |node| node.entry.name.as_str())));
    let all = [(folder, "."), (parent, "..")].into_iter().chain(names);
    all.enumerate().map(|(place, (child, name))| (place as u64 + 1, child, name))
}
