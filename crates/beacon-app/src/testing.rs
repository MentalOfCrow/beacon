//! What the tests that start real shells need to know of the platform.

/// A pipe of a test's own for a session daemon.
pub fn pipe(name: &str) -> String {
    if cfg!(windows) {
        format!(r"\\.\pipe\beacon-{name}-{}", std::process::id())
    } else {
        std::env::temp_dir().join(format!("beacon-{name}-{}.sock", std::process::id())).display().to_string()
    }
}

/// A shell that shows a prompt and nothing else.
pub const SHELL: &str = if cfg!(windows) { "cmd.exe /d /q /k prompt $G" } else { "env PS1=$ sh" };

/// A line to type that prints a variable the daemon sets, and what the
/// shell then prints: not what was typed.
pub const SAY: &str = if cfg!(windows) { "echo mcp-%OS%-marker" } else { "echo mcp-$COLORTERM-marker" };
pub const SAID: &str = if cfg!(windows) { "mcp-Windows_NT-marker" } else { "mcp-truecolor-marker" };
