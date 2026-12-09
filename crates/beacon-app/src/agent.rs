//! Agents: a coding agent started in a git worktree of its own, so that
//! several can work on one repository without touching each other's
//! files or the user's checkout.
//!
//! Starting the agent `fix-login` in the repository `C:\work\app` makes
//! the branch `agent/fix-login` (from HEAD, or a given base), checks it
//! out as a worktree at `C:\work\app.worktrees\fix-login`, and runs the
//! agent command there, in a pane named `fix-login`. Starting it again reuses the worktree. Nothing here ever deletes a
//! worktree or a branch: that is the user's work.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Where an agent works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The main checkout of the repository.
    pub repo: PathBuf,
    /// The agent's worktree.
    pub path: PathBuf,
    pub branch: String,
}

/// Check a name for an agent: it becomes a directory and a branch, so
/// it is kept to letters, digits and `-`, `_`, `.` between them.
pub fn check_name(name: &str) -> Result<(), String> {
    let plain = |c: char| c.is_alphanumeric();
    let problem = if name.is_empty() {
        "is empty"
    } else if name.chars().count() > 60 {
        "is longer than 60 characters"
    } else if !name.chars().all(|c| plain(c) || matches!(c, '-' | '_' | '.')) {
        "may only have letters, digits, '-', '_' and '.'"
    } else if !name.starts_with(plain) || !name.ends_with(plain) {
        "must start and end with a letter or digit"
    } else if name.contains("..") {
        "may not contain '..'"
    } else if name.to_ascii_lowercase().ends_with(".lock") {
        "may not end with '.lock'"
    } else {
        return Ok(());
    };
    Err(format!("the agent name \"{name}\" {problem}"))
}

/// Where the agent `name` of the repository at `repo` works.
pub fn place(repo: &Path, name: &str) -> Place {
    let folder = repo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "repository".into());
    let path = repo.parent().unwrap_or(repo).join(format!("{folder}.worktrees")).join(name);
    Place { repo: repo.to_path_buf(), path, branch: format!("agent/{name}") }
}

/// Run git in `dir` and return what it printed.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    #[cfg(windows)]
    {
        // This program has no console; do not let git open one.
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = command.output().map_err(|e| format!("could not run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if said.is_empty() { format!("git {} failed", args.join(" ")) } else { said })
    }
}

/// The directory holding a checkout's shared git data: the same for a
/// repository and all its worktrees.
fn common_dir(dir: &Path) -> Result<PathBuf, String> {
    let text = git(dir, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    Path::new(&text).canonicalize().map_err(|e| format!("{text}: {e}"))
}

/// The main checkout of the repository `dir` is in, also when `dir` is
/// inside one of its worktrees.
pub fn repository(dir: &Path) -> Result<PathBuf, String> {
    let common = common_dir(dir).map_err(|e| format!("{} is not in a git repository ({e})", dir.display()))?;
    match common.parent() {
        Some(root) if common.file_name().is_some_and(|n| n == ".git") => Ok(plain_path(root)),
        _ => Err(format!("{} is a bare repository; agents need one with a checkout", common.display())),
    }
}

/// Without the `\\?\` prefix Windows adds when making a path canonical,
/// which programs started in that directory do not all accept.
fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

/// Make sure the agent `name` has its worktree in the repository `dir`
/// belongs to, creating the branch (from `base`, or HEAD) and the
/// worktree when they do not exist. Returns the place, and whether the
/// worktree was made now.
pub fn prepare(dir: &Path, name: &str, base: Option<&str>) -> Result<(Place, bool), String> {
    check_name(name)?;
    let at = place(&repository(dir)?, name);
    if at.path.exists() {
        // Only reuse a directory that is this repository's worktree.
        return match (common_dir(&at.path), common_dir(&at.repo)) {
            (Ok(theirs), Ok(ours)) if theirs == ours => Ok((at, false)),
            _ => Err(format!("{} exists and is not a worktree of {}", at.path.display(), at.repo.display())),
        };
    }
    let path = at.path.to_string_lossy();
    let has_branch = git(&at.repo, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{}", at.branch)]).is_ok();
    let made = if has_branch {
        git(&at.repo, &["worktree", "add", &path, &at.branch])
    } else {
        let mut args = vec!["worktree", "add", "-b", &at.branch, &path];
        args.extend(base);
        git(&at.repo, &args)
    };
    made.map_err(|e| format!("could not make the worktree {path}: {e}"))?;
    Ok((at, true))
}

/// Start the agent `name` for the repository `dir` is in, as a pane of
/// the session daemon at `pipe` (started if it is not running).
/// Returns the pane, the place, and whether the worktree was made now.
#[cfg(windows)]
pub fn start(pipe: &str, dir: &Path, name: &str, base: Option<&str>, command: &str) -> Result<(u64, Place, bool), String> {
    let (at, made) = prepare(dir, name, base)?;
    let launch = std::env::current_exe().ok().map(|program| beacon_mux::Launch { program, args: vec!["--daemon".into(), "--pipe".into(), pipe.to_string()] });
    let mut client = beacon_mux::Client::connect(pipe, launch, std::sync::Arc::new(|| {})).map_err(|e| format!("session daemon: {e}"))?;
    let pane = client.spawn_wait_in(command, 120, 30, &at.path.to_string_lossy(), name).map_err(|e| format!("could not run \"{command}\": {e}"))?;
    Ok((pane, at, made))
}

/// Run `beacon agent`; `args` are the words after `agent`. Returns the exit code.
#[cfg(windows)]
pub fn run(args: &[String], config: &crate::config::Config) -> i32 {
    const USAGE: &str = "usage: beacon agent <name> [--repo directory] [--base branch-or-commit] [--command \"command line\"] [--pipe name]";
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let mut names = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--repo" | "--base" | "--command" | "--pipe" => i += 1,
            word => names.push(word),
        }
        i += 1;
    }
    let [name] = names[..] else {
        eprintln!("{USAGE}");
        return 2;
    };
    let dir = flag("--repo").map(PathBuf::from).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
    let pipe = flag("--pipe").unwrap_or_else(beacon_mux::default_pipe);
    let command = flag("--command").unwrap_or_else(|| config.agent.command.clone());
    match start(&pipe, &dir, name, flag("--base").as_deref(), &command) {
        Ok((pane, at, made)) => {
            println!("agent {name}: pane {pane}, branch {}, {} {}", at.branch, if made { "new worktree" } else { "existing worktree" }, at.path.display());
            0
        }
        Err(e) => {
            eprintln!("beacon: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_are_safe_as_a_folder_and_a_branch_pass() {
        for good in ["fix-login", "a", "v2.1_retry", "\u{e7}ay", "7"] {
            assert_eq!(check_name(good), Ok(()), "{good}");
        }
        for bad in ["", "-x", "x-", ".hidden", "a b", "a/b", "a\\b", "a..b", "x.lock", "a:b", "what?", &"n".repeat(61)] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_agent_works_beside_the_repository_on_its_own_branch() {
        let at = place(Path::new(r"C:\work\app"), "fix-login");
        assert_eq!(at.path, Path::new(r"C:\work\app.worktrees").join("fix-login"));
        assert_eq!(at.branch, "agent/fix-login");
        assert_eq!(at.repo, Path::new(r"C:\work\app"));
    }

    #[test]
    fn canonical_windows_paths_lose_their_prefix() {
        assert_eq!(plain_path(Path::new(r"\\?\C:\work\app")), Path::new(r"C:\work\app"));
        assert_eq!(plain_path(Path::new(r"\\?\UNC\server\share")), Path::new(r"\\?\UNC\server\share"));
        assert_eq!(plain_path(Path::new("/home/me/app")), Path::new("/home/me/app"));
    }
}
