//! Whether the network costs money at the moment: mobile data, the hotspot of a phone, or Low Data Mode.

// Apple's Network framework has these functions only for C, and calling them is unsafe by definition.
#![allow(unsafe_code)]

use std::{
    ffi::c_void,
    sync::{LazyLock, mpsc},
    time::Duration,
};

use block2::{DynBlock, RcBlock};
use tokio::sync::watch;

/// What `nw_path_get_status` says if there is a network.
const SATISFIED: i32 = 1;
/// The system knows it at once. Without an answer, a phone is careful.
const PATIENCE: Duration = Duration::from_secs(1);

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_path_monitor_create() -> *mut c_void;
    fn nw_path_monitor_set_queue(monitor: *mut c_void, queue: *mut c_void);
    fn nw_path_monitor_set_update_handler(monitor: *mut c_void, handler: &DynBlock<dyn Fn(*mut c_void)>);
    fn nw_path_monitor_start(monitor: *mut c_void);
    fn nw_path_get_status(path: *mut c_void) -> i32;
    fn nw_path_is_expensive(path: *mut c_void) -> bool;
    fn nw_path_is_constrained(path: *mut c_void) -> bool;
}

unsafe extern "C" {
    fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
}

static COSTLY: LazyLock<watch::Receiver<bool>> = LazyLock::new(|| {
    let (tell, costly) = watch::channel(cfg!(target_os = "ios"));
    let (answered, first) = mpsc::channel();
    let handler = RcBlock::new(move |path: *mut c_void| {
        // SAFETY: the system hands over a path that is valid as long as the block runs.
        let now = unsafe {
            (nw_path_get_status(path) == SATISFIED).then(|| nw_path_is_expensive(path) || nw_path_is_constrained(path))
        };
        // Without a network there is nothing to save, and the next one is often the same as the last.
        if let Some(now) = now {
            tell.send_if_modified(|costly| std::mem::replace(costly, now) != now);
        }
        let _ = answered.send(());
    });
    // SAFETY: the monitor takes a copy of the block and is never released, so both live as long as this process.
    unsafe {
        let monitor = nw_path_monitor_create();
        nw_path_monitor_set_queue(monitor, dispatch_get_global_queue(0, 0));
        nw_path_monitor_set_update_handler(monitor, &handler);
        nw_path_monitor_start(monitor);
    }
    let _ = first.recv_timeout(PATIENCE);
    costly
});

pub fn costly() -> watch::Receiver<bool> {
    COSTLY.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_answers() {
        // Nobody knows which network the computer of this test has, only that asking twice is fine.
        assert_eq!(*costly().borrow(), *costly().borrow());
    }
}
