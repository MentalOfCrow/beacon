//! Raw FFI bindings to libghostty-vt. See <https://lib.ghostty.org/vt/>.
//!
//! `bindings.rs` is generated; regenerate with
//! `cargo build -p beacon-vt-sys --features regen` (needs `LIBCLANG_PATH`).
#![no_std]
#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals)]
#![allow(clippy::all)]

include!("bindings.rs");
