//! Agents: a coding agent started in a git worktree of its own, so that
//! several can work on one repository without touching each other's
//! files or the user's checkout.
//!
//! Starting the agent `fix-login` in the repository `C:\work\app` makes
//! the branch `agent/fix-login` (from HEAD, or a given base), checks it
//! out as a worktree at `C:\work\app.worktrees\fix-login`, and runs the
//! agent command there, in a pane named `fix-login`. Starting it again reuses the worktree.
//!
//! When the agent is done its branch can be merged into the branch the
//! main checkout is on, and its worktree and branch removed. Both are
//! only done when the user says so, and a merge that does not go through
//! cleanly is undone, leaving the main checkout as it was.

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
pub(crate) fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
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
pub fn start(pipe: &str, dir: &Path, name: &str, base: Option<&str>, command: &str) -> Result<(u64, Place, bool), String> {
    let (at, made) = prepare(dir, name, base)?;
    let launch = std::env::current_exe().ok().map(|program| beacon_mux::Launch { program, args: vec!["--daemon".into(), "--pipe".into(), pipe.to_string()] });
    let mut client = beacon_mux::Client::connect(pipe, launch, std::sync::Arc::new(|| {})).map_err(|e| format!("session daemon: {e}"))?;
    let pane = client.spawn_wait_in(command, 120, 30, &at.path.to_string_lossy(), name).map_err(|e| format!("could not run \"{command}\": {e}"))?;
    Ok((pane, at, made))
}

/// An agent's worktree and the main checkout, each with its branch.
struct Pair {
    repo: PathBuf,
    tree: PathBuf,
    branch: String,
    into: String,
}

fn pair(dir: &Path) -> Result<Pair, String> {
    let repo = repository(dir)?;
    let top = git(dir, &["rev-parse", "--show-toplevel"])?;
    let tree = plain_path(&Path::new(&top).canonicalize().map_err(|e| format!("{top}: {e}"))?);
    if tree == repo {
        return Err(format!("{} is the repository's main checkout, not an agent's worktree", tree.display()));
    }
    let on = |dir: &Path, what: &str| git(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"]).map_err(|_| format!("{what} {} is not on a branch", dir.display()));
    Ok(Pair { branch: on(&tree, "the worktree")?, into: on(&repo, "the main checkout")?, repo, tree })
}

pub(crate) fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

/// Merge the branch of the agent's worktree at `dir` into the branch
/// the main checkout is on. Refuses when the main checkout has changes
/// that are not committed; a merge with conflicts is undone. Returns
/// what was done.
pub fn merge(dir: &Path) -> Result<String, String> {
    let Pair { repo, branch, into, .. } = pair(dir)?;
    let merging = |repo: &Path| git(repo, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).is_ok();
    if merging(&repo) {
        return Err(format!("A merge is already under way in {}. Finish or abort it first.", repo.display()));
    }
    let dirty = git(&repo, &["status", "--porcelain", "--untracked-files=no"])?.lines().count();
    if dirty > 0 {
        return Err(format!("{} has {} not committed. Commit or stash them, then merge {branch} again. Nothing was changed.", repo.display(), count(dirty, "change", "changes")));
    }
    let ahead: usize = git(&repo, &["rev-list", "--count", &format!("HEAD..{branch}")])?.parse().unwrap_or(0);
    if ahead == 0 {
        return Ok(format!("{into} already has everything on {branch}."));
    }
    match git(&repo, &["merge", "--no-edit", &branch]) {
        Ok(_) => Ok(format!("Merged {} of {branch} into {into}.", count(ahead, "commit", "commits"))),
        Err(_) if merging(&repo) => {
            let files = git(&repo, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
            let files: Vec<&str> = files.lines().filter(|f| !f.is_empty()).collect();
            let shown = files.iter().take(4).copied().collect::<Vec<_>>().join(", ");
            let more = if files.len() > 4 { format!(" and {} more", files.len() - 4) } else { String::new() };
            match git(&repo, &["merge", "--abort"]) {
                Ok(_) => Err(format!("{branch} does not merge into {into} as it is: {shown}{more} changed on both.\nNothing was changed. Have the agent merge {into} into its branch and settle them there, then merge again.")),
                Err(e) => Err(format!("{branch} does not merge into {into} ({shown}{more}), and the merge could not be undone: {e}\nSee git status in {}.", repo.display())),
            }
        }
        Err(e) => Err(format!("Could not merge {branch} into {into}: {e}")),
    }
}

/// Whether the agent's worktree at `dir` can be removed. With `lose`
/// anything can; without, only one with nothing uncommitted and no
/// commits the main checkout's branch lacks.
pub fn removable(dir: &Path, lose: bool) -> Result<(), String> {
    let Pair { repo, tree, branch, into } = pair(dir)?;
    if lose {
        return Ok(());
    }
    let left = git(&tree, &["status", "--porcelain"])?.lines().count();
    if left > 0 {
        return Err(format!("{branch} has {} not committed, which removing it would lose. Nothing was removed.", count(left, "change", "changes")));
    }
    let ahead: usize = git(&repo, &["rev-list", "--count", &format!("HEAD..{branch}")])?.parse().unwrap_or(0);
    if ahead > 0 {
        return Err(format!("{branch} has {} that {into} does not, which removing it would lose. Nothing was removed.", count(ahead, "commit", "commits")));
    }
    Ok(())
}

/// Remove the agent's worktree at `dir`, and its branch when that is an
/// agent's (`agent/...`). Nothing may be running in the worktree; it is
/// tried for a few seconds, since programs take a moment to leave.
/// Returns what was done.
pub fn remove(dir: &Path, lose: bool) -> Result<String, String> {
    removable(dir, lose)?;
    let Pair { repo, tree, branch, .. } = pair(dir)?;
    let path = tree.to_string_lossy();
    let mut args = vec!["worktree", "remove"];
    if lose {
        args.push("--force");
    }
    args.push(&path);
    let mut tries = 0;
    while let Err(e) = git(&repo, &args) {
        tries += 1;
        if tries > 12 {
            return Err(format!("Could not remove the worktree {path}: {e}\nIs something still running there?"));
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    if !branch.starts_with("agent/") {
        return Ok(format!("Removed the worktree {path}. The branch {branch} is kept: it is not an agent's."));
    }
    match git(&repo, &["branch", if lose { "-D" } else { "-d" }, &branch]) {
        Ok(_) => Ok(format!("Removed the worktree {path} and the branch {branch}.")),
        Err(e) => Err(format!("Removed the worktree {path}, but not the branch {branch}: {e}")),
    }
}

/// Run `beacon agent`; `args` are the words after `agent`. Returns the exit code.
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

    /// A repository with one commit, and a way to commit all of a checkout.
    fn scratch(name: &str) -> Option<(PathBuf, PathBuf, impl Fn(&Path, &str))> {
        let home = std::env::temp_dir().join(format!("beacon-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let repo = home.join("app");
        std::fs::create_dir_all(&repo).unwrap();
        let commit = |dir: &Path, message: &str| {
            git(dir, &["add", "-A"]).unwrap();
            git(dir, &["-c", "user.name=Test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false", "commit", "-q", "-m", message]).unwrap();
        };
        git(&repo, &["init", "-q"]).ok()?; // no git on this machine
        for (key, value) in [("core.autocrlf", "false"), ("user.name", "Test"), ("user.email", "test@example.invalid"), ("commit.gpgsign", "false")] {
            git(&repo, &["config", key, value]).unwrap();
        }
        std::fs::write(repo.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        commit(&repo, "first");
        Some((home, repo, commit))
    }

    #[test]
    fn an_agents_branch_is_merged_and_its_worktree_removed() {
        let Some((home, repo, commit)) = scratch("merge") else { return };
        let (at, _) = prepare(&repo, "fix", None).unwrap();
        let into = git(&repo, &["symbolic-ref", "--short", "HEAD"]).unwrap();

        // The main checkout is not an agent's worktree.
        assert!(merge(&repo).unwrap_err().contains("main checkout"));
        assert!(remove(&repo, true).unwrap_err().contains("main checkout"));
        // Nothing to merge yet.
        assert_eq!(merge(&at.path).unwrap(), format!("{into} already has everything on agent/fix."));

        std::fs::write(at.path.join("a.txt"), "one\n2\nthree\n").unwrap();
        commit(&at.path, "two becomes 2");
        std::fs::write(at.path.join("note.txt"), "not committed\n").unwrap();

        // Not while the main checkout has work that is not committed.
        std::fs::write(repo.join("a.txt"), "one\ntwo\nthree\nmine\n").unwrap();
        assert!(merge(&at.path).unwrap_err().contains("not committed"));
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "one\ntwo\nthree\nmine\n");
        git(&repo, &["checkout", "--", "a.txt"]).unwrap();

        // Unmerged commits and uncommitted files are only lost when that is asked for.
        assert!(removable(&at.path, false).unwrap_err().contains("1 change not committed"));
        std::fs::remove_file(at.path.join("note.txt")).unwrap();
        assert!(remove(&at.path, false).unwrap_err().contains("1 commit that"));
        assert!(at.path.exists());

        assert_eq!(merge(&at.path).unwrap(), format!("Merged 1 commit of agent/fix into {into}."));
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "one\n2\nthree\n");

        // Merged and clean, it goes, with its branch.
        assert!(remove(&at.path, false).unwrap().contains("and the branch agent/fix"));
        assert!(!at.path.exists());
        assert!(git(&repo, &["rev-parse", "--verify", "--quiet", "refs/heads/agent/fix"]).is_err());

        // One whose work is thrown away.
        let (lost, _) = prepare(&repo, "lost", None).unwrap();
        std::fs::write(lost.path.join("b.txt"), "x\n").unwrap();
        commit(&lost.path, "never merged");
        std::fs::write(lost.path.join("c.txt"), "y\n").unwrap();
        assert!(removable(&lost.path, false).is_err() && removable(&lost.path, true).is_ok());
        remove(&lost.path, true).unwrap();
        assert!(!lost.path.exists());
        assert!(git(&repo, &["rev-parse", "--verify", "--quiet", "refs/heads/agent/lost"]).is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_merge_with_conflicts_leaves_the_main_checkout_as_it_was() {
        let Some((home, repo, commit)) = scratch("conflict") else { return };
        let (at, _) = prepare(&repo, "fix", None).unwrap();
        std::fs::write(at.path.join("a.txt"), "one\n2\nthree\n").unwrap();
        commit(&at.path, "two becomes 2");
        std::fs::write(repo.join("a.txt"), "one\nTWO\nthree\n").unwrap();
        commit(&repo, "two becomes TWO");
        let before = git(&repo, &["rev-parse", "HEAD"]).unwrap();

        let said = merge(&at.path).unwrap_err();
        assert!(said.contains("a.txt changed on both") && said.contains("Nothing was changed"), "{said}");
        assert_eq!(git(&repo, &["rev-parse", "HEAD"]).unwrap(), before);
        assert_eq!(git(&repo, &["status", "--porcelain"]).unwrap(), "");
        assert!(git(&repo, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).is_err());
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "one\nTWO\nthree\n");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn canonical_windows_paths_lose_their_prefix() {
        assert_eq!(plain_path(Path::new(r"\\?\C:\work\app")), Path::new(r"C:\work\app"));
        assert_eq!(plain_path(Path::new(r"\\?\UNC\server\share")), Path::new(r"\\?\UNC\server\share"));
        assert_eq!(plain_path(Path::new("/home/me/app")), Path::new("/home/me/app"));
    }
}
