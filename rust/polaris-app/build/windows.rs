//! What Windows shows of the program: the icon in the taskbar, the Start menu and the Explorer, and
//! the name and version in the Task Manager and in the file's properties. The linker takes a file
//! of such resources as it is (<https://learn.microsoft.com/windows/win32/menurc/resourceheader>),
//! so no resource compiler is needed.

const NAME: &str = "Polaris Rust";
const ICON: u16 = 3;
const ICONS: u16 = 14;
const VERSION: u16 = 16;
/// English, for what has no language of its own.
const LANGUAGE: u16 = 0x0409;

/// The resource file, from the icon in all its sizes (an `.ico` file) and the version ("0.2.0").
pub fn resources(ico: &[u8], version: &str) -> Vec<u8> {
    // The first entry is empty: it says that this is a file of resources.
    let mut all = entry(0, 0, &[]);
    let (head, list) = ico.split_at(6);
    let count = usize::from(u16::from_le_bytes([head[4], head[5]]));
    let mut group = head.to_vec();
    for (n, about) in (1u16..).zip(list[..16 * count].chunks(16)) {
        let number = |at: usize| u32::from_le_bytes([about[at], about[at + 1], about[at + 2], about[at + 3]]) as usize;
        let (long, from) = (number(8), number(12));
        all.extend(entry(ICON, n, &ico[from..from + long]));
        // In the list its place in the file gives way to its number.
        group.extend(&about[..12]);
        group.extend(n.to_le_bytes());
    }
    all.extend(entry(ICONS, 1, &group));
    all.extend(entry(VERSION, 1, &about(version)));
    all
}

fn entry(kind: u16, id: u16, data: &[u8]) -> Vec<u8> {
    let mut e = vec![];
    e.extend((data.len() as u32).to_le_bytes());
    e.extend(32u32.to_le_bytes());
    // A kind and a name that are numbers begin with this mark. No flags; no versions of its own.
    for half in [0xFFFF, kind, 0xFFFF, id, 0, 0, 0, if kind == 0 { 0 } else { LANGUAGE }, 0, 0, 0, 0] {
        e.extend(half.to_le_bytes());
    }
    e.extend(data);
    even(&mut e);
    e
}

/// The version, as numbers and in words.
fn about(version: &str) -> Vec<u8> {
    let mut parts = version.split(['.', '-', '+']).map(|n| n.parse::<u16>().unwrap_or(0)).chain(std::iter::repeat(0));
    let mut two = || u32::from(parts.next().unwrap_or(0)) << 16 | u32::from(parts.next().unwrap_or(0));
    let (high, low) = (two(), two());
    // A program for Windows, with no flags and no date.
    let numbers: Vec<u8> = [0xFEEF_04BD, 0x0001_0000, high, low, high, low, 0x3F, 0, 0x0004_0004, 1, 0, 0, 0].into_iter().flat_map(u32::to_le_bytes).collect();
    let words = [("FileDescription", NAME), ("FileVersion", version), ("InternalName", "polaris"), ("OriginalFilename", "polaris.exe"), ("ProductName", NAME), ("ProductVersion", version)];
    let words: Vec<Vec<u8>> = words.into_iter().map(|(key, said)| block(key, true, &wide(said), &[])).collect();
    // English in UTF-16, as the name of the list and as numbers.
    let list = block("StringFileInfo", true, &[], &[block("040904B0", true, &[], &words)]);
    let languages: Vec<u8> = [LANGUAGE, 1200].into_iter().flat_map(u16::to_le_bytes).collect();
    let translation = block("VarFileInfo", true, &[], &[block("Translation", false, &languages, &[])]);
    block("VS_VERSION_INFO", false, &numbers, &[list, translation])
}

/// A block of the version's tree: how long it is, how long its value is (text in letters, anything
/// else in bytes), its name, its value and the blocks below it.
fn block(name: &str, text: bool, value: &[u8], below: &[Vec<u8>]) -> Vec<u8> {
    let long = if text { value.len() / 2 } else { value.len() };
    let mut b = vec![0, 0];
    b.extend((long as u16).to_le_bytes());
    b.extend(u16::from(text).to_le_bytes());
    b.extend(wide(name));
    even(&mut b);
    b.extend(value);
    for one in below {
        even(&mut b);
        b.extend(one);
    }
    let long = b.len() as u16;
    b[..2].copy_from_slice(&long.to_le_bytes());
    b
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// Everything begins at a multiple of four bytes.
fn even(b: &mut Vec<u8>) {
    b.resize(b.len().next_multiple_of(4), 0);
}
