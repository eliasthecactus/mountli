//! A few calls to Windows that `cloud-filter` and the standard library do not offer.

#![allow(unsafe_code)]

use std::{
    ffi::OsString,
    fs::File,
    io,
    mem::ManuallyDrop,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
};

use cloud_filter::{ext::FileExt, placeholder::Placeholder};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::{
            CloudFilters::{CF_SYNC_ROOT_INFO_PROVIDER, CF_SYNC_ROOT_PROVIDER_INFO, CfGetSyncRootInfoByPath},
            FileSystem::{FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, MOVE_FILE_FLAGS, MoveFileExW},
        },
    },
    core::PCWSTR,
};

use crate::disk;

/// The name of the cloud program that this folder belongs to. The function of `cloud-filter` for this does not work
/// everywhere, for example not in the folder for temporary files.
pub fn provider(folder: &Path) -> Option<String> {
    let path: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut found = CF_SYNC_ROOT_PROVIDER_INFO::default();
    let size = size_of_val(&found) as u32;
    let buffer = (&raw mut found).cast();
    // SAFETY: path and buffer live until the call is over, and Windows gets the real size of the buffer.
    unsafe { CfGetSyncRootInfoByPath(PCWSTR(path.as_ptr()), CF_SYNC_ROOT_INFO_PROVIDER, buffer, size, None) }.ok()?;
    let name = &found.ProviderName;
    let end = name.iter().position(|letter| *letter == 0).unwrap_or(name.len());
    Some(String::from_utf16_lossy(&name[..end]))
}

/// The path as it is written on the disk, with capital and small letters.
pub fn real_path(file: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0_u16; 512];
    loop {
        // SAFETY: the handle is open as long as `file`, and the length of the buffer is passed along with it.
        let length =
            unsafe { GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut buffer, FILE_NAME_NORMALIZED) };
        match length as usize {
            0 => return Err(io::Error::last_os_error()),
            length if length < buffer.len() => return Ok(OsString::from_wide(&buffer[..length]).into()),
            needed => buffer.resize(needed + 1, 0),
        }
    }
}

/// Gives something a new name, but never takes the place of anything.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both texts end with a zero and live until the call is over.
    unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVE_FILE_FLAGS(0)) }.map_err(disk::plain)
}

/// The number that Windows gives to every change of a file.
pub fn usn(placeholder: &Placeholder) -> io::Result<i64> {
    let handle = placeholder.win32_handle().map_err(disk::plain)?;
    // SAFETY: the handle stays open until the end of this function, and `ManuallyDrop` leaves closing it to its owner.
    let file = ManuallyDrop::new(unsafe { File::from_raw_handle(handle.as_raw_handle()) });
    file.usn().map_err(disk::plain)
}
