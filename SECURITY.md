# Security

## Reporting a vulnerability

Please report security problems privately, not in a public issue: use
"Report a vulnerability" on the repository's Security tab, which opens a
private advisory. Say which version of Beacon (Settings shows it in the
corner), which system, and how to make the problem happen.

Reports are acknowledged within 7 days, and a fix or a way around the
problem follows as soon as one can be made. Credit is given unless you
ask otherwise.

Only the latest version is supported: Beacon is before 1.0, and there
are no fixes for older versions.

## What counts

Beacon runs with your own rights, so it does not protect you from
yourself or from a program already running as you. It should protect
you from what it only displays. Output printed in a pane, such as the
contents of a file shown with `cat`, must never:

- type into your shell or run a command,
- read your clipboard,
- open a link or a file without a click from you, or
- make Beacon hang or crash.

Problems of that kind, and anything that lets another user on the same
machine reach your sessions, are the ones to report.
