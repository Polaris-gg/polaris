//! What Polaris runs, for Settings → Diagnostics (`DiagnosticsSettings.tsx`, "Live Processes"): its
//! own process and all below it, with what each takes of the computer.

use anyhow::{Result, ensure};
use std::time::Duration;

/// What the system knows of a process.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    pub name: String,
    /// With its arguments, as far as this user may know them.
    pub command: String,
    /// When it began, in a measure of the system's own.
    pub began: u64,
    /// The processor time it has used so far.
    pub time: Duration,
    /// The bytes of memory it has at the moment.
    pub memory: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub id: u32,
    /// How far below the first one it is.
    pub depth: usize,
    pub known: Known,
}

/// The process `root` and those below it, each after the one that started it. Blocking.
pub fn below(root: u32) -> Vec<Process> {
    let now = system::Now::read();
    tree(root, &now.parents(), |id| now.known(id))
}

/// Ends a process below `root`, on Windows with all that it started. Blocking.
pub fn end(root: u32, id: u32, began: u64) -> Result<()> {
    // Its number may be another one's by now.
    ensure!(id != root && below(root).iter().any(|p| p.id == id && p.known.began == began), "It is over already.");
    system::end(id)
}

/// `parents`: every process with the one that started it.
fn tree(root: u32, parents: &[(u32, u32)], known: impl Fn(u32) -> Option<Known>) -> Vec<Process> {
    let mut all: Vec<Process> = vec![];
    let mut todo: Vec<Process> = known(root).map(|known| Process { id: root, depth: 0, known }).into_iter().collect();
    while let Some(it) = todo.pop() {
        let below = parents.iter().filter(|(id, parent)| *parent == it.id && *id != it.id && all.iter().all(|p| p.id != *id));
        // One that is older than who is said to have started it was started by another one, whose
        // number was free again.
        let below = below.filter_map(|(id, _)| Some(Process { id: *id, depth: it.depth + 1, known: known(*id)? })).filter(|p| p.known.began >= it.known.began);
        let mut below: Vec<Process> = below.collect();
        below.sort_by_key(|p| std::cmp::Reverse((p.known.began, p.id)));
        all.push(it);
        todo.extend(below);
    }
    all
}

#[cfg(target_os = "linux")]
mod system {
    use super::Known;
    use std::time::Duration;

    pub struct Now;

    impl Now {
        pub fn read() -> Now {
            Now
        }

        pub fn parents(&self) -> Vec<(u32, u32)> {
            let all = std::fs::read_dir("/proc").into_iter().flatten().flatten();
            let ids = all.filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok());
            ids.filter_map(|id| Some((id, super::of_stat(&std::fs::read_to_string(format!("/proc/{id}/stat")).ok()?)?.parent))).collect()
        }

        pub fn known(&self, id: u32) -> Option<Known> {
            let read = |file: &str| std::fs::read(format!("/proc/{id}/{file}")).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).ok();
            let stat = super::of_stat(&read("stat")?)?;
            let command = read("cmdline").unwrap_or_default().replace('\0', " ").trim_end().to_owned();
            let memory = read("status").and_then(|all| all.lines().find_map(|line| line.strip_prefix("VmRSS:")?.trim().strip_suffix(" kB")?.trim().parse::<u64>().ok()));
            // Linux counts in hundredths of a second for programs, whatever the machine.
            Some(Known { name: stat.name, command, began: stat.began, time: Duration::from_millis(stat.time * 10), memory: memory.unwrap_or_default() * 1024 })
        }
    }

    pub(super) use super::end_by_signal as end;
}

#[cfg(all(unix, not(target_os = "linux")))]
mod system {
    use super::Known;
    use std::collections::HashMap;

    pub struct Now(HashMap<u32, (u32, Known)>);

    impl Now {
        pub fn read() -> Now {
            let ps = crate::platform::cmd("ps").args(["-axo", "pid=,ppid=,rss=,time=,command="]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn();
            let Ok(ps) = ps else { return Now(HashMap::new()) };
            let own = ps.id();
            let said = ps.wait_with_output().map(|out| String::from_utf8_lossy(&out.stdout).into_owned()).unwrap_or_default();
            Now(said.lines().filter_map(super::of_ps).filter(|(id, ..)| *id != own).map(|(id, parent, known)| (id, (parent, known))).collect())
        }

        pub fn parents(&self) -> Vec<(u32, u32)> {
            self.0.iter().map(|(id, (parent, _))| (*id, *parent)).collect()
        }

        pub fn known(&self, id: u32) -> Option<Known> {
            self.0.get(&id).map(|(_, known)| known.clone())
        }
    }

    pub(super) use super::end_by_signal as end;
}

#[cfg(windows)]
mod system {
    use super::Known;
    use std::ffi::c_void;
    use std::time::Duration;

    pub struct Now(Vec<crate::platform::Process>);

    /// `PROCESS_MEMORY_COUNTERS`.
    #[repr(C)]
    #[derive(Default)]
    struct Memory {
        size: u32,
        faults: u32,
        peak: usize,
        now: usize,
        pools: [usize; 4],
        page_file: [usize; 2],
    }

    /// `UNICODE_STRING`: its lengths are in bytes.
    #[repr(C)]
    struct Words {
        length: u16,
        room: u16,
        at: *const u16,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, id: u32) -> isize;
        fn GetExitCodeProcess(process: isize, code: *mut u32) -> i32;
        fn GetProcessTimes(process: isize, began: *mut u64, ended: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        fn K32GetProcessMemoryInfo(process: isize, memory: *mut Memory, size: u32) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(process: isize, what: u32, out: *mut c_void, size: u32, needs: *mut u32) -> i32;
    }

    impl Now {
        pub fn read() -> Now {
            Now(crate::platform::processes())
        }

        pub fn parents(&self) -> Vec<(u32, u32)> {
            self.0.iter().map(|p| (p.id, p.parent)).collect()
        }

        pub fn known(&self, id: u32) -> Option<Known> {
            /// `PROCESS_QUERY_LIMITED_INFORMATION`.
            const ASK: u32 = 0x1000;
            /// `STILL_ACTIVE`. One that is over stays in the list while something holds on to it.
            const RUNS: u32 = 259;
            let name = self.0.iter().find(|p| p.id == id)?.name.clone();
            let (mut began, mut ended, mut kernel, mut user, mut code) = (0, 0, 0, 0, 0);
            let mut memory = Memory { size: size_of::<Memory>() as u32, ..Memory::default() };
            // SAFETY: the process is open until it is closed here, and the calls only fill what they
            // are given, whose size is told where it is not fixed. A `FILETIME` has eight bytes.
            unsafe {
                let process = OpenProcess(ASK, 0, id);
                if process == 0 {
                    return None;
                }
                let runs = GetExitCodeProcess(process, &mut code) != 0 && code == RUNS;
                GetProcessTimes(process, &mut began, &mut ended, &mut kernel, &mut user);
                K32GetProcessMemoryInfo(process, &mut memory, size_of::<Memory>() as u32);
                let command = command_of(process);
                CloseHandle(process);
                runs.then(|| Known { command: command.unwrap_or_else(|| name.clone()), name, began, time: Duration::from_nanos((kernel + user) * 100), memory: memory.now as u64 })
            }
        }
    }

    /// The command line of an open process.
    ///
    /// # Safety
    /// `process` is open, with the right to ask it.
    unsafe fn command_of(process: isize) -> Option<String> {
        /// `ProcessCommandLineInformation`.
        const COMMAND: u32 = 60;
        let mut needs = 0;
        // SAFETY: no room is given, so nothing is written but how much it takes.
        unsafe { NtQueryInformationProcess(process, COMMAND, std::ptr::null_mut(), 0, &mut needs) };
        // `u64` for the place of what it points to.
        let mut room = vec![0u64; (needs as usize).div_ceil(8).max(2)];
        // SAFETY: the room is as large as it says. What comes back is the struct with the text right
        // behind it, in the same room.
        unsafe {
            if NtQueryInformationProcess(process, COMMAND, room.as_mut_ptr().cast(), (room.len() * 8) as u32, &mut needs) < 0 {
                return None;
            }
            let words = &*room.as_ptr().cast::<Words>();
            (!words.at.is_null()).then(|| String::from_utf16_lossy(std::slice::from_raw_parts(words.at, words.length as usize / 2)))
        }
    }

    pub fn end(id: u32) -> anyhow::Result<()> {
        let done = crate::platform::cmd("taskkill").args(["/T", "/F", "/PID", &id.to_string()]).stdin(std::process::Stdio::null()).output()?;
        // The words are in the language of the system. Part of the tree can be over by itself.
        anyhow::ensure!(done.status.success() || Now::read().known(id).is_none(), "{}", String::from_utf8_lossy(&done.stderr).trim());
        Ok(())
    }
}

/// Asks a process to end, and ends it when it is still there after three seconds.
#[cfg(unix)]
fn end_by_signal(id: u32) -> Result<()> {
    let signal = |how: &str| crate::platform::cmd("kill").args([how, &id.to_string()]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
    ensure!(signal("-TERM"), "It did not take the signal.");
    let until = std::time::Instant::now() + Duration::from_secs(3);
    while signal("-0") {
        if std::time::Instant::now() >= until {
            signal("-KILL");
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// What `/proc/<id>/stat` says.
#[cfg(any(test, target_os = "linux"))]
struct Stat {
    name: String,
    parent: u32,
    /// In hundredths of a second.
    time: u64,
    began: u64,
}

/// `4242 (tmux: server) S 1 …`: the name can have spaces and brackets in it.
#[cfg(any(test, target_os = "linux"))]
fn of_stat(line: &str) -> Option<Stat> {
    let (start, rest) = line.rsplit_once(')')?;
    let name = start.split_once('(')?.1.to_owned();
    let rest: Vec<&str> = rest.split_whitespace().collect();
    let number = |at: usize| rest.get(at)?.parse::<u64>().ok();
    Some(Stat { name, parent: number(1)? as u32, time: number(11)? + number(12)?, began: number(19)? })
}

/// `  501   499  12345   1:02.34 /Applications/Some App.app/Contents/MacOS/Some App --flag`
#[cfg(any(test, all(unix, not(target_os = "linux"))))]
fn of_ps(line: &str) -> Option<(u32, u32, Known)> {
    let mut rest = line;
    let mut word = || {
        let (word, after) = rest.trim_start().split_once(' ')?;
        rest = after;
        Some(word)
    };
    let (id, parent, memory, time) = (word()?.parse().ok()?, word()?.parse().ok()?, word()?.parse::<u64>().ok()?, word()?);
    // Days, hours, minutes and seconds: `2-03:04:05`, `1:02.34`.
    let (days, time) = time.split_once('-').map_or((0.0, time), |(days, time)| (days.parse::<f64>().unwrap_or_default(), time));
    let secs = time.split(':').filter_map(|part| part.parse::<f64>().ok()).fold(0.0, |all, part| all * 60.0 + part) + days * 86_400.0;
    let command = rest.trim().to_owned();
    // Options begin behind a space and a line; what is before is the program, whose folders can have
    // spaces, too.
    let program = command.split(" -").next().unwrap_or_default();
    let name = program.rsplit('/').next().unwrap_or(program).to_owned();
    Some((id, parent, Known { name, command, began: 0, time: Duration::from_secs_f64(secs), memory: memory * 1024 }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_comes_after_the_one_that_started_it() {
        let began = |id: u32| Known { began: if id == 7 { 1 } else { 10 + u64::from(id) }, ..Known::default() };
        // 7 is older than 3, whose number was another one's before. 6 is over by now.
        let parents = [(1, 0), (2, 1), (3, 1), (4, 2), (5, 3), (6, 2), (7, 3), (8, 1), (9, 9)];
        let all = tree(1, &parents, |id| (id != 6).then(|| began(id)));
        assert_eq!(all.iter().map(|p| (p.id, p.depth)).collect::<Vec<_>>(), [(1, 0), (2, 1), (4, 2), (3, 1), (5, 2), (8, 1)]);
        assert!(tree(99, &parents, |_| None).is_empty());
        // Two that name each other are listed once.
        assert_eq!(tree(1, &[(1, 2), (2, 1)], |id| Some(began(id))).len(), 2);
    }

    #[test]
    fn the_systems_lists_are_read() {
        let it = of_stat("4242 (tmux: server (1)) S 17 4242 4242 0 -1 4194624 900 0 0 0 250 50 0 0 20 0 1 0 98765 12345678 900 18446744073709551615").unwrap();
        assert_eq!((it.name.as_str(), it.parent, it.time, it.began), ("tmux: server (1)", 17, 300, 98765));
        assert!(of_stat("").is_none() && of_stat("1 (a) S 2").is_none());
        let (id, parent, known) = of_ps("  501   499  12345   1:02.34 /Applications/Some App.app/Contents/MacOS/Some App --flag one").unwrap();
        assert_eq!((id, parent, known.name.as_str(), known.memory), (501, 499, "Some App", 12345 * 1024));
        assert_eq!((known.time, known.command.ends_with("--flag one")), (Duration::from_millis(62_340), true));
        assert_eq!(of_ps("7 1 10 2-03:04:05 login").unwrap().2.time, Duration::from_secs(2 * 86_400 + 3 * 3600 + 4 * 60 + 5));
        assert!(of_ps("").is_none() && of_ps("a b c d e").is_none());
    }

    #[test]
    fn this_program_and_what_it_started_are_in_the_list() {
        let me = std::process::id();
        // Something that runs until it is ended.
        let mut c = if cfg!(windows) { crate::platform::cmd("ping") } else { crate::platform::cmd("sleep") };
        let mut child = c.args(if cfg!(windows) { &["-n", "60", "127.0.0.1"][..] } else { &["60"][..] }).stdout(std::process::Stdio::null()).spawn().unwrap();
        let all = below(me);
        assert_eq!((all[0].id, all[0].depth), (me, 0));
        assert!(all[0].known.memory > 1 << 20 && all[0].known.command.contains("polaris_core"), "{:?}", all[0]);
        let it = all.iter().find(|p| p.id == child.id()).unwrap_or_else(|| panic!("{all:?}")).clone();
        assert!(it.depth == 1 && it.known.name.to_lowercase().contains(if cfg!(windows) { "ping" } else { "sleep" }) && it.known.command.contains("60"), "{it:?}");
        assert!(end(me, me, all[0].known.began).is_err(), "not this program itself");
        assert!(end(me, it.id, it.known.began + 1).is_err(), "another one with its number");
        // Ending waits until it is over, and a parent has to be told of that.
        let over = std::thread::spawn(move || child.wait().unwrap());
        end(me, it.id, it.known.began).unwrap();
        assert!(!over.join().unwrap().success());
        assert!(end(me, it.id, it.known.began).is_err(), "it is over");
    }
}
