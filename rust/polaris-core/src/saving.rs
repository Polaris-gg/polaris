//! Writes the state to its file, off the thread that changes it, so that the window does not stop
//! for it. The newest state is what counts: one that is replaced before its turn comes is never
//! written.

use crate::left_out::LeftOut;
use crate::model::State;
use crate::store::write_private;
use anyhow::{Result, anyhow};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How long the end of the program waits for the last state.
const LIMIT: Duration = Duration::from_secs(20);
/// How often a file that something else holds is tried again: on Windows virus scanners and the
/// search look at what is new.
const TRIES: usize = 6;
const PAUSE: Duration = Duration::from_millis(50);

#[derive(Default)]
struct Desk {
    /// What is to be written, by file, with what of the file this version cannot read.
    waits: HashMap<PathBuf, (State, Arc<LeftOut>)>,
    /// The file that is being written.
    at: Option<PathBuf>,
    /// The files whose newest state could not be written, and why, until somebody was told.
    failed: HashMap<PathBuf, Option<anyhow::Error>>,
    /// Whether the thread that writes is there.
    staffed: bool,
}

/// The second part tells of every change.
static DESK: LazyLock<(Mutex<Desk>, Condvar)> = LazyLock::new(Default::default);

fn desk() -> MutexGuard<'static, Desk> {
    DESK.0.lock().unwrap_or_else(PoisonError::into_inner)
}

/// This is to be in the file from now on.
pub(crate) fn hand_over(path: &Path, state: State, left_out: Arc<LeftOut>) {
    let mut at = desk();
    if let Some(why) = at.failed.get_mut(path) {
        *why = None;
    }
    let older = at.waits.insert(path.to_owned(), (state, left_out));
    if !at.staffed {
        at.staffed = std::thread::Builder::new().name("saving".into()).spawn(work).is_ok();
    }
    let staffed = at.staffed;
    drop(at);
    drop(older);
    if staffed {
        DESK.1.notify_all();
    } else {
        next();
    }
}

fn work() {
    loop {
        if !next() {
            drop(DESK.1.wait_while(desk(), |desk| desk.waits.is_empty()));
        }
    }
}

/// Writes one of the states that wait. Says whether there was one.
fn next() -> bool {
    let mut at = desk();
    let Some(path) = at.waits.keys().next().cloned() else { return false };
    let Some((state, left_out)) = at.waits.remove(&path) else { return false };
    at.at = Some(path.clone());
    drop(at);
    let done = catch_unwind(AssertUnwindSafe(|| write(&path, &state, &left_out))).unwrap_or_else(|_| Err(anyhow!("{} could not be written", path.display())));
    // This may be the last copy of a talk that was deleted meanwhile.
    drop((state, left_out));
    let mut at = desk();
    at.at = None;
    // A newer state gets its own try.
    let newer = at.waits.contains_key(&path);
    match done {
        Ok(()) => drop(at.failed.remove(&path)),
        Err(why) => drop(at.failed.insert(path, Some(why).filter(|_| !newer))),
    }
    drop(at);
    DESK.1.notify_all();
    true
}

/// Whoever reads the file, or loses power meanwhile, has the old state or the new one.
fn write(path: &Path, state: &State, left_out: &LeftOut) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    let all = if left_out.is_empty() { serde_json::to_vec_pretty(state) } else { left_out.with(state).and_then(|all| serde_json::to_vec_pretty(&all)) };
    write_private(&tmp, &all?)?;
    let mut tries = 1;
    while let Err(why) = std::fs::rename(&tmp, path) {
        if tries == TRIES {
            return Err(why.into());
        }
        tries += 1;
        std::thread::sleep(PAUSE);
    }
    Ok(())
}

/// Waits until nothing is to be written to this file any more.
pub(crate) fn idle(path: &Path) {
    let busy = |desk: &mut Desk| desk.waits.contains_key(path) || desk.at.as_deref() == Some(path);
    drop(DESK.1.wait_while(desk(), busy));
}

/// Waits until the newest state is in this file, and says what went wrong with it.
pub(crate) fn written(path: &Path) -> Result<()> {
    idle(path);
    trouble(path)
}

/// What went wrong with this file since the last time somebody asked.
pub(crate) fn trouble(path: &Path) -> Result<()> {
    desk().failed.get_mut(path).and_then(Option::take).map_or(Ok(()), Err)
}

/// Whether the file is without the newest state, because that could not be written.
pub(crate) fn behind(path: &Path) -> bool {
    desk().failed.contains_key(path)
}

/// Waits until everything is written, for the end of the program and before another one has the
/// files. Not for ever, though.
pub fn all_written() {
    drop(DESK.1.wait_timeout_while(desk(), LIMIT, |desk| desk.at.is_some() || !desk.waits.is_empty()));
}

#[cfg(test)]
mod tests {
    use crate::model::{Message, ProviderKind};
    use crate::store::Store;

    #[test]
    fn the_newest_state_is_what_is_in_the_file() {
        let dir = std::env::temp_dir().join(format!("polaris-saving-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("harbor")).unwrap();
        let file = dir.join("s.json");
        let mut store = Store::open(file.clone()).unwrap();
        let project = store.add_project(&dir.join("harbor")).unwrap();
        let id = store.add_thread(&project, ProviderKind::Claude).unwrap();
        for i in 0..200 {
            store.thread_mut(&id).unwrap().messages.push(Message::Thinking { text: format!("pier {i}") });
            store.save().unwrap();
        }
        // Whoever opens it now waits for the last one.
        let read = |file: &std::path::Path| Store::open(file.to_owned()).unwrap().state.threads[0].messages.len();
        assert_eq!(read(&file), 200);
        // And so does whoever saves at once.
        store.thread_mut(&id).unwrap().messages.truncate(3);
        store.save_now().unwrap();
        let on_disk: crate::model::State = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(on_disk.threads[0].messages.len(), 3);

        // What goes wrong is told by the save after it, once, and mended by the next one that
        // works: a folder is in its place.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(file.join("in the way")).unwrap();
        assert!(store.save_now().is_err());
        store.save().unwrap();
        super::all_written();
        assert!(store.trouble().is_err());
        // It is told once, but known for as long as the file is behind.
        assert!(store.trouble().is_ok() && store.behind());
        std::fs::remove_dir_all(&file).unwrap();
        store.save_now().unwrap();
        assert!(!store.behind());
        assert_eq!(read(&file), 3);
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_copy_shares_the_talk_until_one_changes() {
        let mut talk: crate::model::Talk = vec![Message::Thinking { text: "one".into() }].into();
        let copy = talk.clone();
        assert!(std::ptr::eq(talk.as_slice(), copy.as_slice()));
        talk.push(Message::Thinking { text: "two".into() });
        assert_eq!((talk.len(), copy.len()), (2, 1));
        // In the file it is the list it always was.
        assert_eq!(serde_json::to_string(&copy).unwrap(), r#"[{"kind":"thinking","text":"one"}]"#);
    }
}
