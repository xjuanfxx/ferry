# Vendored crates

`softbuffer` is [softbuffer](https://github.com/rust-windowing/softbuffer) 0.4.8 (MIT or Apache-2.0), which Slint uses to put its pixels in the window, with one change in `src/backends/wayland/mod.rs` (look for "Ferry:"): it no longer waits, without end, for the compositor to give a buffer back. On KDE that froze Ferry whenever another window covered it. It can go once a version Slint uses has this fixed.
