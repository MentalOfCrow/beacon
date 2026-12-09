//! What the daemon and its clients say to each other.
//!
//! A frame on the wire is `[type: u8][length: u32 LE][payload]`. Numbers
//! in payloads are little-endian; a variable-length field in the middle
//! of a payload is preceded by its `u32` length, and one at the end
//! simply takes the rest.

use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Bumped whenever the messages change incompatibly.
pub const VERSION: u32 = 1;

/// Largest payload either side accepts.
const MAX_FRAME: usize = 64 << 20;

pub type PaneId = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneInfo {
    pub id: PaneId,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientMsg {
    Hello { version: u32 },
    /// Start a shell. `req` comes back in the answer.
    Spawn { req: u32, cols: u16, rows: u16, command: String },
    /// Ask for a pane's current state and, from then on, its output.
    Attach { pane: PaneId },
    Input { pane: PaneId, bytes: Vec<u8> },
    Resize { pane: PaneId, cols: u16, rows: u16, cell_w: u16, cell_h: u16 },
    Kill { pane: PaneId },
    /// Store the client's arrangement of panes, to give to the next client.
    SetLayout(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerMsg {
    Hello { version: u32, layout: Vec<u8>, panes: Vec<PaneInfo> },
    Spawned { req: u32, pane: PaneId },
    Error { req: u32, message: String },
    /// Terminal output that rebuilds the pane's state in a fresh terminal
    /// of the given size.
    Replay { pane: PaneId, cols: u16, rows: u16, bytes: Vec<u8> },
    Output { pane: PaneId, bytes: Vec<u8> },
    Exited { pane: PaneId },
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if self.0.len() < n {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "message too short"));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn sized(&mut self) -> io::Result<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    fn rest(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.0).to_vec()
    }
    fn text(&mut self) -> io::Result<String> {
        String::from_utf8(self.rest()).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "text is not UTF-8"))
    }
}

fn unknown(ty: u8) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("unknown message type {ty}"))
}

impl ClientMsg {
    pub fn encode(&self) -> (u8, Vec<u8>) {
        let mut p = Vec::new();
        let ty = match self {
            ClientMsg::Hello { version } => {
                p.extend(version.to_le_bytes());
                0
            }
            ClientMsg::Spawn { req, cols, rows, command } => {
                p.extend(req.to_le_bytes());
                p.extend(cols.to_le_bytes());
                p.extend(rows.to_le_bytes());
                p.extend(command.as_bytes());
                1
            }
            ClientMsg::Attach { pane } => {
                p.extend(pane.to_le_bytes());
                2
            }
            ClientMsg::Input { pane, bytes } => {
                p.extend(pane.to_le_bytes());
                p.extend(bytes);
                3
            }
            ClientMsg::Resize { pane, cols, rows, cell_w, cell_h } => {
                p.extend(pane.to_le_bytes());
                for v in [cols, rows, cell_w, cell_h] {
                    p.extend(v.to_le_bytes());
                }
                4
            }
            ClientMsg::Kill { pane } => {
                p.extend(pane.to_le_bytes());
                5
            }
            ClientMsg::SetLayout(bytes) => {
                p.extend(bytes);
                6
            }
        };
        (ty, p)
    }

    pub fn decode(ty: u8, payload: &[u8]) -> io::Result<Self> {
        let mut r = Reader(payload);
        Ok(match ty {
            0 => ClientMsg::Hello { version: r.u32()? },
            1 => ClientMsg::Spawn { req: r.u32()?, cols: r.u16()?, rows: r.u16()?, command: r.text()? },
            2 => ClientMsg::Attach { pane: r.u64()? },
            3 => ClientMsg::Input { pane: r.u64()?, bytes: r.rest() },
            4 => ClientMsg::Resize { pane: r.u64()?, cols: r.u16()?, rows: r.u16()?, cell_w: r.u16()?, cell_h: r.u16()? },
            5 => ClientMsg::Kill { pane: r.u64()? },
            6 => ClientMsg::SetLayout(r.rest()),
            other => return Err(unknown(other)),
        })
    }
}

impl ServerMsg {
    pub fn encode(&self) -> (u8, Vec<u8>) {
        let mut p = Vec::new();
        let ty = match self {
            ServerMsg::Hello { version, layout, panes } => {
                p.extend(version.to_le_bytes());
                p.extend((layout.len() as u32).to_le_bytes());
                p.extend(layout);
                for pane in panes {
                    p.extend(pane.id.to_le_bytes());
                    p.extend(pane.cols.to_le_bytes());
                    p.extend(pane.rows.to_le_bytes());
                }
                10
            }
            ServerMsg::Spawned { req, pane } => {
                p.extend(req.to_le_bytes());
                p.extend(pane.to_le_bytes());
                11
            }
            ServerMsg::Error { req, message } => {
                p.extend(req.to_le_bytes());
                p.extend(message.as_bytes());
                12
            }
            ServerMsg::Replay { pane, cols, rows, bytes } => {
                p.extend(pane.to_le_bytes());
                p.extend(cols.to_le_bytes());
                p.extend(rows.to_le_bytes());
                p.extend(bytes);
                13
            }
            ServerMsg::Output { pane, bytes } => {
                p.extend(pane.to_le_bytes());
                p.extend(bytes);
                14
            }
            ServerMsg::Exited { pane } => {
                p.extend(pane.to_le_bytes());
                15
            }
        };
        (ty, p)
    }

    pub fn decode(ty: u8, payload: &[u8]) -> io::Result<Self> {
        let mut r = Reader(payload);
        Ok(match ty {
            10 => {
                let (version, layout) = (r.u32()?, r.sized()?.to_vec());
                let mut panes = Vec::new();
                while !r.0.is_empty() {
                    panes.push(PaneInfo { id: r.u64()?, cols: r.u16()?, rows: r.u16()? });
                }
                ServerMsg::Hello { version, layout, panes }
            }
            11 => ServerMsg::Spawned { req: r.u32()?, pane: r.u64()? },
            12 => ServerMsg::Error { req: r.u32()?, message: r.text()? },
            13 => ServerMsg::Replay { pane: r.u64()?, cols: r.u16()?, rows: r.u16()?, bytes: r.rest() },
            14 => ServerMsg::Output { pane: r.u64()?, bytes: r.rest() },
            15 => ServerMsg::Exited { pane: r.u64()? },
            other => return Err(unknown(other)),
        })
    }
}

pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, (ty, payload): (u8, Vec<u8>)) -> io::Result<()> {
    let mut head = [0u8; 5];
    head[0] = ty;
    head[1..].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    w.write_all(&head).await?;
    w.write_all(&payload).await?;
    w.flush().await
}

pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    r.read_exact(&mut head).await?;
    let len = u32::from_le_bytes(head[1..].try_into().unwrap()) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload).await?;
    Ok((head[0], payload))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_survives_the_wire() {
        let client = [
            ClientMsg::Hello { version: VERSION },
            ClientMsg::Spawn { req: 7, cols: 120, rows: 40, command: "pwsh.exe -NoLogo".into() },
            ClientMsg::Attach { pane: 3 },
            ClientMsg::Input { pane: 3, bytes: b"dir\r".to_vec() },
            ClientMsg::Resize { pane: 3, cols: 80, rows: 24, cell_w: 9, cell_h: 18 },
            ClientMsg::Kill { pane: u64::MAX },
            ClientMsg::SetLayout(b"{\"tabs\":[]}".to_vec()),
        ];
        for m in client {
            let (ty, p) = m.encode();
            assert_eq!(ClientMsg::decode(ty, &p).unwrap(), m);
        }
        let server = [
            ServerMsg::Hello { version: VERSION, layout: vec![1, 2, 3], panes: vec![PaneInfo { id: 1, cols: 80, rows: 24 }, PaneInfo { id: 9, cols: 200, rows: 60 }] },
            ServerMsg::Hello { version: VERSION, layout: vec![], panes: vec![] },
            ServerMsg::Spawned { req: 7, pane: 4 },
            ServerMsg::Error { req: 7, message: "no such program".into() },
            ServerMsg::Replay { pane: 4, cols: 80, rows: 24, bytes: b"\x1b[2Jhello".to_vec() },
            ServerMsg::Output { pane: 4, bytes: vec![0, 255, 27] },
            ServerMsg::Exited { pane: 4 },
        ];
        for m in server {
            let (ty, p) = m.encode();
            assert_eq!(ServerMsg::decode(ty, &p).unwrap(), m);
        }
    }

    #[test]
    fn damaged_messages_are_errors() {
        assert!(ClientMsg::decode(2, &[1, 2, 3]).is_err(), "too short");
        assert!(ClientMsg::decode(99, &[]).is_err(), "unknown type");
        assert!(ServerMsg::decode(10, &[1, 0, 0, 0, 200, 0, 0, 0]).is_err(), "length runs past the end");
        assert!(ServerMsg::decode(12, &[0, 0, 0, 0, 0xff]).is_err(), "bad text");
    }
}
