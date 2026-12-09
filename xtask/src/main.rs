//! Project tasks, run as `cargo xtask <task>`.
//!
//!   cargo xtask install [--dir <directory>]
//!       Build Beacon in release mode and copy it to `~/.local/bin`
//!       (or the directory given).
//!
//!   cargo xtask icon
//!       Draw the development icon again into `assets/icon`.

mod icon;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs};

const USAGE: &str = "usage: cargo xtask install [--dir <directory>] | icon";

fn home() -> Option<PathBuf> {
    env::var_os("USERPROFILE").or_else(|| env::var_os("HOME")).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Whether `dir` is one of the directories on PATH.
fn on_path(dir: &Path) -> bool {
    let same = |a: &Path, b: &Path| match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    };
    env::var_os("PATH").is_some_and(|path| env::split_paths(&path).any(|p| same(&p, dir)))
}

/// Copy `from` to `to`. A program that is running cannot be overwritten
/// on Windows, but it can be renamed: move the old one aside and try
/// again, so installing works while Beacon or its session daemon runs.
fn replace(from: &Path, to: &Path) -> std::io::Result<Option<PathBuf>> {
    let Err(first) = fs::copy(from, to) else { return Ok(None) };
    if !to.exists() {
        return Err(first);
    }
    let aside = to.with_extension("old");
    let _ = fs::remove_file(&aside);
    fs::rename(to, &aside).map_err(|_| first)?;
    fs::copy(from, to)?;
    Ok(Some(aside))
}

fn install(dir: Option<PathBuf>) -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().ok_or("cannot find the workspace")?.to_path_buf();
    let dir = match dir {
        Some(dir) => dir,
        None => home().ok_or("cannot find the home directory")?.join(".local").join("bin"),
    };

    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo).args(["build", "--release", "--package", "beacon-app"]).current_dir(&root).status().map_err(|e| format!("could not run cargo: {e}"))?;
    if !status.success() {
        return Err("the release build failed".into());
    }

    let name = format!("beacon{}", env::consts::EXE_SUFFIX);
    let target = env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root.join("target"));
    let built = target.join("release").join(&name);
    if !built.is_file() {
        return Err(format!("the build did not produce {}", built.display()));
    }
    fs::create_dir_all(&dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let dest = dir.join(&name);
    let aside = replace(&built, &dest).map_err(|e| format!("could not write {}: {e}", dest.display()))?;

    println!("installed {}", dest.display());
    if let Some(aside) = aside {
        println!("note: the previous copy was in use and was moved to {}; a running Beacon or session daemon keeps using it until restarted (`beacon --end-sessions` ends the daemon's shells)", aside.display());
    }
    if !on_path(&dir) {
        println!("note: {} is not on your PATH; add it to run `beacon` from anywhere", dir.display());
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("install") => match &args[1..] {
            [] => install(None),
            [flag, dir] if flag == "--dir" => install(Some(PathBuf::from(dir))),
            _ => Err(USAGE.into()),
        },
        Some("icon") => {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap_or(Path::new(".")).join("assets").join("icon");
            icon::write(&dir).map(|files| println!("wrote {} to {}", files.join(", "), dir.display())).map_err(|e| format!("could not write the icon: {e}"))
        }
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: {e}");
            ExitCode::FAILURE
        }
    }
}
