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

use cloud_filter::placeholder::Placeholder;
use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, MOVE_FILE_FLAGS, MoveFileExW},
    },
    core::PCWSTR,
};

use crate::disk;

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

/// The same file for the functions of the standard library.
pub fn as_file<T>(placeholder: &Placeholder, ask: impl FnOnce(&File) -> io::Result<T>) -> io::Result<T> {
    let handle = placeholder.win32_handle().map_err(disk::plain)?;
    // SAFETY: the handle stays open until the end of this function, and `ManuallyDrop` leaves closing it to its owner.
    let file = ManuallyDrop::new(unsafe { File::from_raw_handle(handle.as_raw_handle()) });
    ask(&file)
}
