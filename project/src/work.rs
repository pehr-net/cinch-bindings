//! Where a build works, so that builds into one OUT at the same time do not meet.
//!
//! Everything a build writes has a fixed name: `pass/`, `base/`, `lib/`, `route/`, the program.
//! The first build works in OUT itself, and finds there what the last one left to reuse. One that
//! starts while another works there takes the first free number N from 1 and works in
//! `OUT/.work/N.PID`, from nothing but the shared cache. A place is in use for as long as a lock
//! on `OUT/.work/N.lock` is held (0 for OUT itself): until the build ends, and until the program
//! ends that `--run` started. The lock is the kernel's: it ends with this process, however that
//! ends. The process's number is in the name because a killed build's compiler may still write to
//! its directory, which therefore never becomes another build's.
//!
//! What a build is asked for is made under `made/` in its place and takes its name in OUT by
//! rename, the files of one build together: a reader sees a whole file, the old or the new, and
//! the last build to finish has the name.
//!
//! *Lifetime*: `OUT/.work/N.PID` is working state, removed when its build or program ends, a failed
//! one too. A killed process leaves its own, which the next build into OUT removes: it takes the
//! lock N first, and leaves the directory alone when it cannot. One it cannot remove, since that
//! process's compiler may still write there, it names on stderr and leaves to the build after it.
//! The empty lock files stay, since a removed one could be locked by two.
use cinch_bootstrap::sys::{flock_file, LOCK_EX, LOCK_NB};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process,
};

pub struct Work {
    /// The directory results are delivered to.
    pub out: PathBuf,
    /// The directory this build works in: `out`, or one of its own under it.
    pub dir: PathBuf,
    /// Where results are made before they are delivered.
    pub made: PathBuf,
    number: usize,
    _lock: fs::File,
}

fn at<T>(what: &str, path: &Path, result: io::Result<T>) -> Result<T, String> {
    result.map_err(|e| format!("{what} {}: {e}", path.display()))
}

/// Removes a directory that may not be there.
fn clear(dir: &Path) -> Result<(), String> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(format!("remove {}: {e}", dir.display())),
        _ => Ok(()),
    }
}

fn open(path: &Path) -> Result<fs::File, String> {
    at("open", path, fs::OpenOptions::new().create(true).truncate(false).write(true).open(path))
}

/// The lock on place `number`, or None while another process has it.
fn lock(places: &Path, number: usize) -> Result<Option<fs::File>, String> {
    let path = places.join(format!("{number}.lock"));
    let file = open(&path)?;
    match flock_file(&file, LOCK_EX | LOCK_NB) {
        Ok(()) => Ok(Some(file)),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
        Err(e) => Err(format!("lock {}: {e}", path.display())),
    }
}

impl Work {
    /// A place to build into `out`: `out` itself when it is free, else one of its own. With
    /// `wait`, `out` itself, once the build there has ended.
    pub fn take(out: &Path, wait: bool) -> Result<Work, String> {
        let places = out.join(".work");
        at("create", &places, fs::create_dir_all(&places))?;
        Self::sweep(&places)?;
        if let Some(held) = lock(&places, 0)? {
            return Self::at_place(out, 0, held);
        }
        if wait {
            eprintln!("cinch-project: waiting for the build in {} to end", out.display());
            let path = places.join("0.lock");
            let held = open(&path)?;
            at("lock", &path, flock_file(&held, LOCK_EX))?;
            return Self::at_place(out, 0, held);
        }
        let own = Self::take_own(out)?;
        eprintln!("cinch-project: another build is in {}, so this one works in {}, and OUT/pass is not its own", out.display(), own.dir.display());
        Ok(own)
    }

    /// A place that is not `out` itself.
    fn take_own(out: &Path) -> Result<Work, String> {
        let places = out.join(".work");
        for number in 1.. {
            if let Some(held) = lock(&places, number)? {
                return Self::at_place(out, number, held);
            }
        }
        unreachable!("the numbers do not end")
    }

    fn at_place(out: &Path, number: usize, held: fs::File) -> Result<Work, String> {
        let dir = if number == 0 { out.to_owned() } else { out.join(".work").join(format!("{number}.{}", process::id())) };
        if number > 0 {
            clear(&dir)?;
        }
        let made = dir.join("made");
        clear(&made)?;
        at("create", &made, fs::create_dir_all(&made))?;
        Ok(Work { out: out.to_owned(), dir, made, number, _lock: held })
    }

    /// Removes the places that killed processes left. One that will not go fails no build: it is
    /// said, and left to the next.
    fn sweep(places: &Path) -> Result<(), String> {
        for entry in at("read", places, fs::read_dir(places))?.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            let Some(number) = entry.file_name().to_str().and_then(|n| n.split('.').next()?.parse().ok()) else { continue };
            if let Some(_held) = lock(places, number)? {
                if let Err(e) = clear(&entry.path()) {
                    eprintln!("cinch-project: left for the next build: {e}");
                }
            }
        }
        Ok(())
    }

    /// Gives the files `names`, made under `made/`, their names in OUT, all of them before any
    /// other build's. This build keeps its own copy.
    pub fn deliver(&self, names: &[String]) -> Result<(), String> {
        let path = self.out.join(".work/deliver.lock");
        let held = open(&path)?;
        at("lock", &path, flock_file(&held, LOCK_EX))?;
        for name in names {
            let (from, to) = (self.made.join(name), self.out.join(name));
            let part = to.with_file_name(format!(".{}.{}", to.file_name().unwrap_or_default().to_string_lossy(), process::id()));
            if let Some(parent) = to.parent() {
                at("create", parent, fs::create_dir_all(parent))?;
            }
            let _ = fs::remove_file(&part);
            // One file under two names, or a copy where the filesystem has no such thing.
            at("write", &part, fs::hard_link(&from, &part).or_else(|_| fs::copy(&from, &part).map(|_| ())))?;
            at("write", &to, fs::rename(&part, &to))?;
        }
        Ok(())
    }

    /// The program `name` this build made, to be run, and the place that holds it meanwhile. That
    /// is never OUT itself, so the next build there need not wait for the program to end.
    pub fn own_copy(self, name: &str) -> Result<(PathBuf, Work), String> {
        if self.number > 0 {
            return Ok((self.made.join(name), self));
        }
        let own = Self::take_own(&self.out)?;
        let (from, to) = (self.made.join(name), own.made.join(name));
        at("write", &to, fs::rename(&from, &to))?;
        Ok((to, own))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(if self.number > 0 { &self.dir } else { &self.made });
    }
}

#[cfg(test)]
mod tests {
    use super::Work;
    use std::{fs, path::PathBuf};

    /// A fresh OUT under the system's temporary directory, named for the test.
    fn out(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cinch-work-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make(work: &Work, name: &str, text: &str) {
        fs::write(work.made.join(name), text).unwrap();
        work.deliver(&[name.to_owned()]).unwrap();
    }

    #[test]
    fn a_build_alone_works_in_out() {
        let out = out("alone");
        for _ in 0..2 {
            let work = Work::take(&out, false).unwrap();
            assert_eq!(work.dir, out);
            make(&work, "p", "one");
        }
        assert_eq!(fs::read_to_string(out.join("p")).unwrap(), "one");
        assert!(!out.join("made").exists());
        fs::remove_dir_all(&out).unwrap();
    }

    #[test]
    fn builds_at_once_keep_their_own_program() {
        let out = out("two");
        let first = Work::take(&out, false).unwrap();
        let second = Work::take(&out, false).unwrap();
        assert_ne!(first.dir, second.dir);
        make(&first, "p", "first");
        make(&second, "p", "second");
        assert_eq!(fs::read_to_string(out.join("p")).unwrap(), "second");
        let (program, held) = first.own_copy("p").unwrap();
        assert_eq!(fs::read_to_string(&program).unwrap(), "first");
        // OUT itself is free again while the first one's program runs.
        assert_eq!(Work::take(&out, false).unwrap().dir, out);
        drop((held, second));
        assert!(!program.exists());
        assert_eq!(fs::read_dir(out.join(".work")).unwrap().flatten().filter(|e| e.path().is_dir()).count(), 0);
        fs::remove_dir_all(&out).unwrap();
    }

    #[test]
    fn what_a_killed_build_left_goes_with_the_next() {
        let out = out("killed");
        let left = out.join(".work/3.1");
        fs::create_dir_all(left.join("pass")).unwrap();
        // A live one beside it, which stays.
        let first = Work::take(&out, false).unwrap();
        assert!(!left.exists());
        let live = Work::take(&out, false).unwrap();
        fs::create_dir_all(&left).unwrap();
        drop(Work::take(&out, false).unwrap());
        assert!(!left.exists() && live.dir.is_dir());
        drop((first, live));
        fs::remove_dir_all(&out).unwrap();
    }

    /// Not to be run as root, whom a directory's mode does not stop.
    #[test]
    fn a_leftover_that_will_not_go_fails_no_build() {
        use std::os::unix::fs::PermissionsExt;
        let out = out("stuck");
        let (left, other) = (out.join(".work/3.1"), out.join(".work/4.1"));
        let mode = |bits| fs::set_permissions(&left, fs::Permissions::from_mode(bits)).unwrap();
        fs::create_dir_all(left.join("pass")).unwrap();
        fs::create_dir_all(&other).unwrap();
        mode(0o500);
        let first = Work::take(&out, false).unwrap();
        assert!(first.dir == out && left.exists() && !other.exists());
        drop(first);
        mode(0o700);
        drop(Work::take(&out, false).unwrap());
        assert!(!left.exists());
        fs::remove_dir_all(&out).unwrap();
    }
}
