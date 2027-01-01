//! A call to Windows that `cloud-filter` does not offer.

#![allow(unsafe_code)]

use std::{os::windows::ffi::OsStrExt, path::Path};

use windows::{
    Win32::Storage::CloudFilters::{CF_SYNC_ROOT_INFO_PROVIDER, CF_SYNC_ROOT_PROVIDER_INFO, CfGetSyncRootInfoByPath},
    core::PCWSTR,
};

/// The name of the cloud program that this folder belongs to. The function of `cloud-filter` for this does not work
/// everywhere, for example not in the folder for temporary files.
pub fn provider(folder: &Path) -> Option<String> {
    let path: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut found = CF_SYNC_ROOT_PROVIDER_INFO::default();
    let size = size_of_val(&found) as u32;
    let buffer = (&raw mut found).cast();
    // Path and buffer live until the call is over, and Windows gets the real size of the buffer.
    unsafe { CfGetSyncRootInfoByPath(PCWSTR(path.as_ptr()), CF_SYNC_ROOT_INFO_PROVIDER, buffer, size, None) }.ok()?;
    let name = &found.ProviderName;
    let end = name.iter().position(|letter| *letter == 0).unwrap_or(name.len());
    Some(String::from_utf16_lossy(&name[..end]))
}
