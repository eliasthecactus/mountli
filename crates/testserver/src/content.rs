//! The files that the server invents. Every byte follows from the name of the file and its place, so a gigabyte needs
//! no disk, and a test can check any part of it.

/// The folder of the first page.
pub struct Item {
    pub path: String,
    /// `None` is a folder.
    pub size: Option<u64>,
}

pub const BIG: &str = "/Big film.mov";
pub const BIG_SIZE: u64 = 1 << 30;
pub const MANY: &str = "/Many files";
pub const MANY_COUNT: usize = 1000;
/// Everything that is easy to get wrong in an address or a file name.
pub const ODD: &str = "/Grüsse & more #1 100% 📎.txt";

pub fn items() -> Vec<Item> {
    let file = |path: &str, size| Item { path: path.to_owned(), size: Some(size) };
    let folder = |path: &str| Item { path: path.to_owned(), size: None };
    let mut items = vec![file(BIG, BIG_SIZE), file(ODD, 4_321), file("/Empty.txt", 0), folder(MANY), folder("/Notes")];
    items.push(file("/Notes/Deep.txt", 100_000));
    items.extend((1..=MANY_COUNT).map(|n| file(&format!("{MANY}/File {n:04}.txt"), 1_000 + n as u64)));
    items
}

/// Fills `part` with what the file holds from `offset` on.
pub fn fill(path: &str, offset: u64, part: &mut [u8]) {
    let seed = path
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3));
    let mut block = offset / 8;
    let mut skip = (offset % 8) as usize;
    let mut rest = part;
    while !rest.is_empty() {
        // splitmix64: every block of eight bytes stands on its own.
        let mut z = seed.wrapping_add(block.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let bytes = (z ^ (z >> 31)).to_le_bytes();
        let count = (8 - skip).min(rest.len());
        let (now, later) = rest.split_at_mut(count);
        now.copy_from_slice(&bytes[skip..skip + count]);
        rest = later;
        skip = 0;
        block += 1;
    }
}
