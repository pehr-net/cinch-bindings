//! `cinch-project describe SPEC [--from PATH] [--out DIR]`: the page for a Python or Rust
//! package, written by cinch-describe (project/describe), a crate of its own because it needs
//! no Cinch compiler. This runs it with the same arguments: the program `CINCH_DESCRIBE`
//! names, else `cinch-describe` beside this one, else on PATH. project/README.md,
//! "Describing a package".
use std::{env, path::PathBuf, process::{self, Command}};

pub fn forward() -> ! {
    let beside = env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("cinch-describe"))).filter(|p| p.is_file());
    let program = env::var_os("CINCH_DESCRIBE").map(PathBuf::from).or(beside).unwrap_or_else(|| "cinch-describe".into());
    let status = Command::new(&program).args(env::args_os().skip(2)).status().unwrap_or_else(|e| {
        eprintln!("cinch-project describe: {}: {e} (build project/describe, or name it in CINCH_DESCRIBE)", program.display());
        process::exit(1)
    });
    process::exit(status.code().unwrap_or(128))
}
