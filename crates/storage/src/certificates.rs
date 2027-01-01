//! The certificates that Android trusts.
//!
//! Everywhere else, rustls-platform-verifier asks the system. On Android it would need a Java library of its own, and a
//! call from the app before the first connection. The certificates are also plain files there, so rustls checks the
//! servers with them. As in most apps, those that a person has added do not count.

use std::{fs, os::unix::fs::MetadataExt, path::PathBuf, sync::LazyLock};

use tokio_rustls::rustls::pki_types::{CertificateDer, pem::PemObject};

/// From Android 14 on, the first one gets updates without a new version of the system.
const FOLDERS: [&str; 2] = ["/apex/com.android.conscrypt/cacerts", "/system/etc/security/cacerts"];

/// Without those that a person has switched off in the settings. If there are none at all, no server is trusted.
pub static TRUSTED: LazyLock<Vec<CertificateDer<'static>>> = LazyLock::new(|| {
    let person = fs::metadata("/proc/self").map_or(0, |process| process.uid() / 100_000);
    let switched_off = PathBuf::from(format!("/data/misc/user/{person}/cacerts-removed"));
    let files = FOLDERS.iter().find_map(|folder| fs::read_dir(folder).ok()).into_iter().flatten().flatten();
    files
        .filter(|file| !switched_off.join(file.file_name()).exists())
        .filter_map(|file| CertificateDer::from_pem_file(file.path()).ok())
        .collect()
});
