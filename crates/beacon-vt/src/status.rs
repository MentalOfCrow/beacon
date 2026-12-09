//! What a pane is doing, worked out from the bytes its program writes
//! and the input it is given: busy, idle, or waiting for the user.
//!
//! Three signals are used, best first:
//!   * shell integration marks (OSC 133): a command started or ended;
//!   * a bell, or a desktop notification request (OSC 9, OSC 777): the
//!     program wants attention, as agents do when they need an answer;
//!   * failing those, whether output arrived recently.

use std::time::{Duration, Instant};

/// Output this recent means busy, when there are no shell marks.
const QUIET: Duration = Duration::from_millis(1200);
/// Output this soon after typing is taken for the echo of the typing.
const ECHO: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Status {
    /// At rest: a prompt, or a program that has gone quiet.
    #[default]
    Idle = 0,
    /// A command is running or output is arriving.
    Busy = 1,
    /// The program asked for attention and has had no input since.
    Waiting = 2,
}

impl Status {
    pub fn from_u8(v: u8) -> Status {
        match v {
            1 => Status::Busy,
            2 => Status::Waiting,
            _ => Status::Idle,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Status::Idle => "idle",
            Status::Busy => "busy",
            Status::Waiting => "waiting",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Scan {
    #[default]
    Ground,
    Escape,
    /// In an OSC string; `true` after an ESC that may begin its terminator.
    Osc(bool),
    /// In a DCS, APC, PM or SOS string, whose content is not looked at.
    Text(bool),
}

#[derive(Debug, Default)]
pub struct Tracker {
    scan: Scan,
    /// The start of the OSC string being read: enough to tell which it is.
    osc: Vec<u8>,
    /// Shell marks have been seen, so they are trusted over timing.
    marks: bool,
    running: bool,
    attention: bool,
    last_output: Option<Instant>,
    last_typed: Option<Instant>,
}

impl Tracker {
    pub fn new() -> Self {
        Self::default()
    }

    fn osc_end(&mut self) {
        let text = std::mem::take(&mut self.osc);
        let mut parts = text.split(|b| *b == b';');
        match (parts.next(), parts.next()) {
            (Some(b"133"), Some(mark)) => match mark.first() {
                Some(b'A' | b'D') => (self.marks, self.running) = (true, false),
                Some(b'C') => (self.marks, self.running) = (true, true),
                _ => {}
            },
            // OSC 9;4 reports progress; every other OSC 9 is a notification.
            (Some(b"9"), Some(kind)) if kind != b"4" => self.attention = true,
            (Some(b"777"), Some(b"notify")) => self.attention = true,
            _ => {}
        }
    }

    /// The program wrote `bytes`.
    pub fn output(&mut self, bytes: &[u8], now: Instant) {
        for &b in bytes {
            self.scan = match (self.scan, b) {
                (Scan::Ground, 0x07) => {
                    self.attention = true;
                    Scan::Ground
                }
                (Scan::Ground, 0x1b) => Scan::Escape,
                (Scan::Ground, _) => Scan::Ground,
                (Scan::Escape, b']') => {
                    self.osc.clear();
                    Scan::Osc(false)
                }
                (Scan::Escape, b'P' | b'_' | b'^' | b'X') => Scan::Text(false),
                (Scan::Escape, 0x1b) => Scan::Escape,
                (Scan::Escape, _) => Scan::Ground,
                (Scan::Osc(_), 0x07) | (Scan::Osc(true), b'\\') => {
                    self.osc_end();
                    Scan::Ground
                }
                (Scan::Osc(_), 0x1b) => Scan::Osc(true),
                (Scan::Osc(_), _) => {
                    if self.osc.len() < 32 {
                        self.osc.push(b);
                    }
                    Scan::Osc(false)
                }
                (Scan::Text(_), 0x07) | (Scan::Text(true), b'\\') => Scan::Ground,
                (Scan::Text(_), 0x1b) => Scan::Text(true),
                (Scan::Text(_), _) => Scan::Text(false),
            };
        }
        let echo = self.last_typed.is_some_and(|t| now.saturating_duration_since(t) < ECHO);
        if !bytes.is_empty() && !echo {
            self.last_output = Some(now);
        }
    }

    /// The user (or a script) sent `bytes` to the program.
    pub fn input(&mut self, bytes: &[u8], now: Instant) {
        if bytes.is_empty() {
            return;
        }
        self.attention = false;
        // Typing echoes; a line that was entered starts something.
        self.last_typed = (!bytes.iter().any(|b| matches!(b, b'\r' | b'\n'))).then_some(now);
    }

    pub fn status(&self, now: Instant) -> Status {
        if self.attention {
            Status::Waiting
        } else if self.marks {
            if self.running { Status::Busy } else { Status::Idle }
        } else if self.last_output.is_some_and(|t| now.saturating_duration_since(t) < QUIET) {
            Status::Busy
        } else {
            Status::Idle
        }
    }

    /// When the status may change with no further output or input.
    pub fn deadline(&self, now: Instant) -> Option<Instant> {
        (self.status(now) == Status::Busy && !self.marks).then(|| self.last_output.map(|t| t + QUIET)).flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn output_means_busy_until_it_goes_quiet() {
        let (mut t, t0) = (Tracker::new(), Instant::now());
        assert_eq!(t.status(t0), Status::Idle);
        t.output(b"compiling...\r\n", t0);
        assert_eq!(t.status(t0 + ms(500)), Status::Busy);
        assert_eq!(t.deadline(t0), Some(t0 + QUIET));
        assert_eq!(t.status(t0 + ms(1300)), Status::Idle);
        assert_eq!(t.deadline(t0 + ms(1300)), None);
    }

    #[test]
    fn the_echo_of_typing_is_not_activity_but_an_entered_line_is() {
        let (mut t, t0) = (Tracker::new(), Instant::now());
        t.input(b"l", t0);
        t.output(b"l", t0 + ms(20));
        assert_eq!(t.status(t0 + ms(30)), Status::Idle);
        t.input(b"s\r", t0 + ms(100));
        t.output(b"\r\nfile.txt\r\n", t0 + ms(120));
        assert_eq!(t.status(t0 + ms(200)), Status::Busy);
    }

    #[test]
    fn a_bell_or_notification_waits_for_input() {
        let (mut t, t0) = (Tracker::new(), Instant::now());
        t.output(b"Proceed? \x07", t0);
        assert_eq!(t.status(t0), Status::Waiting);
        assert_eq!(t.status(t0 + ms(60_000)), Status::Waiting, "however long it takes");
        t.input(b"y\r", t0 + ms(60_000));
        assert_eq!(t.status(t0 + ms(62_000)), Status::Idle);

        for notification in [&b"\x1b]9;Build finished\x07"[..], b"\x1b]777;notify;Agent;Needs you\x1b\\"] {
            let mut t = Tracker::new();
            t.output(notification, t0);
            assert_eq!(t.status(t0), Status::Waiting);
        }
    }

    #[test]
    fn bells_that_end_strings_and_progress_reports_are_not_attention() {
        let (mut t, t0) = (Tracker::new(), Instant::now());
        t.output(b"\x1b]0;a title\x07\x1b]2;another\x1b\\\x1b]9;4;1;50\x07\x1bPsixel\x07data\x1b\\", t0);
        assert_eq!(t.status(t0 + ms(2000)), Status::Idle);
    }

    #[test]
    fn shell_marks_decide_when_present_even_split_across_writes() {
        let (mut t, t0) = (Tracker::new(), Instant::now());
        t.output(b"\x1b]133;A\x07$ ", t0);
        assert_eq!(t.status(t0), Status::Idle, "at a prompt, though output just arrived");
        t.output(b"\x1b]13", t0);
        t.output(b"3;C\x1b", t0);
        t.output(b"\\", t0);
        assert_eq!(t.status(t0 + ms(60_000)), Status::Busy, "a silent command is still running");
        assert_eq!(t.deadline(t0), None);
        t.output(b"\x1b]133;D;0\x07", t0 + ms(60_000));
        assert_eq!(t.status(t0 + ms(60_000)), Status::Idle);
    }

    #[test]
    fn statuses_survive_the_wire() {
        for s in [Status::Idle, Status::Busy, Status::Waiting] {
            assert_eq!(Status::from_u8(s as u8), s);
        }
        assert!(Status::Waiting > Status::Busy && Status::Busy > Status::Idle, "the more urgent sorts higher");
    }
}
