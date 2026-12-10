# Third-party notices

Beacon is under the MIT licence in `LICENSE`. It contains, or is built
from, the work of others listed here, each under its own licence.

## In this repository

- **libghostty-vt** (Ghostty, <https://github.com/ghostty-org/ghostty>),
  MIT. The release archives in `vendor/libghostty-vt` are its source and
  the sources it is built with; each carries its own licence file
  inside.
- **Fluent UI System Icons**
  (<https://github.com/microsoft/fluentui-system-icons>), MIT, copyright
  Microsoft Corporation. `assets/icons/beacon-icons.ttf` is a subset of
  its regular font; the licence is in `assets/icons/LICENSE`.
- **Windows Terminal** (<https://github.com/microsoft/terminal>), MIT,
  copyright Microsoft Corporation. The colour values in
  `crates/beacon-app/src/wt-schemes.json` are those of the colour
  schemes it comes with, so that importing its settings can bring them
  over.

## Rust crates

The program links the crates named in `Cargo.lock`. `deny.toml` lists the
licences allowed among them, all permissive, and
`cargo deny check licenses` checks that nothing else has come in. Each
crate's licence text is in its source, which `cargo vendor` or
<https://crates.io> gives.
