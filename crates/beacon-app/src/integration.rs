//! Shell integration: have the common Windows shells tell the terminal
//! which directory they are in (OSC 7) each time they show a prompt, so
//! Beacon can start things where the user is.
//!
//! Nothing is installed and no profile is touched: the shell's command
//! line gets a few words more. A command line that already tells the
//! shell what to run is left as it is.

/// What PowerShell runs once it has loaded the user's profile: wrap the
/// prompt, whatever the profile made it, to report the directory first.
/// Written without double quotes, so it can sit inside a pair of them,
/// and with `[char]27` since Windows PowerShell knows no escape for it.
const POWERSHELL: &str = "$global:__beacon_prompt=$function:prompt;function global:prompt{$l=$executionContext.SessionState.Path.CurrentLocation;if($l.Provider.Name -eq 'FileSystem'){[Console]::Write([char]27+']7;file://localhost/'+$l.ProviderPath+[char]7)};& $global:__beacon_prompt}";

/// The prompt for cmd.exe: the report, then the prompt it has by default.
const CMD: &str = "$E]7;file://localhost/$P$E\\$P$G";

/// The program a command line starts, and the words after it.
fn split(line: &str) -> (&str, &str) {
    let line = line.trim();
    match line.strip_prefix('"') {
        Some(rest) => rest.split_once('"').unwrap_or((rest, "")),
        None => line.split_once(char::is_whitespace).unwrap_or((line, "")),
    }
}

/// `line` with the words that make its shell report its directory, when
/// it starts a shell known here and nothing in it says what to run.
pub fn integrate(line: &str) -> String {
    let (program, rest) = split(line);
    let name = program.rsplit(['\\', '/']).next().unwrap_or(program).to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    let only = |allowed: &[&str]| rest.split_whitespace().all(|word| allowed.contains(&word.to_ascii_lowercase().as_str()));
    match name {
        "pwsh" | "powershell" if only(&["-nologo", "-nol", "-noprofile", "-nop"]) => format!("{} -NoExit -Command \"{POWERSHELL}\"", line.trim()),
        "cmd" if only(&["/d", "/q"]) => format!("{} /k prompt {CMD}", line.trim()),
        _ => line.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_shells_are_asked_to_report_their_directory() {
        assert!(integrate("pwsh.exe").starts_with("pwsh.exe -NoExit -Command \"$global:__beacon_prompt="));
        assert!(integrate("pwsh.exe -NoLogo").starts_with("pwsh.exe -NoLogo -NoExit -Command \""));
        assert!(integrate(r#""C:\Program Files\PowerShell\7\pwsh.exe" -NoLogo"#).contains("pwsh.exe\" -NoLogo -NoExit -Command"));
        assert!(integrate("PowerShell").ends_with('"'));
        assert_eq!(integrate("cmd.exe"), "cmd.exe /k prompt $E]7;file://localhost/$P$E\\$P$G");
        assert_eq!(integrate(r"C:\Windows\System32\cmd.exe /d"), r"C:\Windows\System32\cmd.exe /d /k prompt $E]7;file://localhost/$P$E\$P$G");
        assert!(!POWERSHELL.contains('"'), "it sits inside double quotes");
    }

    #[test]
    fn a_command_line_that_says_what_to_run_is_left_alone() {
        for line in ["pwsh.exe -Command Get-Date", "pwsh -File build.ps1", "powershell -NoExit -c ls", "cmd.exe /d /q /k prompt $G", "cmd /c dir", "wsl.exe -d Ubuntu", "claude", "nu", ""] {
            assert_eq!(integrate(line), line);
        }
    }
}
