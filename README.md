# AetherClip

**Sub-300 KB single-executable instant replay buffer, clip trimmer, and 1-click Discord (`< 10 MB`) compressor written in zero-dependency Rust.**

[![Build](https://github.com/Fameboyq/AetherClip/actions/workflows/release.yml/badge.svg)](https://github.com/Fameboyq/AetherClip/actions/workflows/release.yml)
[![Rust](https://img.shields.io/badge/Rust-Zero%20Crates-FAFAFA?style=flat-square&labelColor=111114)](#)
[![Discord Ready](https://img.shields.io/badge/Discord-%3C%2010%20MB%202--Pass-22C55E?style=flat-square&labelColor=111114)](#)
[![License: MIT](https://img.shields.io/badge/License-MIT-18181B?style=flat-square)](LICENSE)

*Zero bloat, zero accounts, zero watermarks — just a tiny native Rust binary wrapping FFmpeg.*

---

## Features

- **Rolling Instant Replay Buffer** — Keeps the last 30–60 seconds of your screen in a lightweight ring buffer and stitches a clean MP4 on demand from the local monochrome dashboard (`http://127.0.0.1:7447`).
- **Drag-and-Drop Discord `< 10 MB` Compressor** — Drop **any** `.mp4`/`.mkv`/`.mov` directly onto `AetherClip.exe` (or run `AetherClip.exe discord clip.mp4`) for exact 2-pass bitrate compression guaranteed under 9.5 MB.
- **Fast CLI Trimmer** — `AetherClip.exe trim clip.mp4 00:05 15 out.mp4`
- **Zero External Rust Crates** — Compiles in ~2 seconds to a sub-300 KB portable `.exe`.

---

## Quick Start

1. Ensure `ffmpeg` is on your `PATH` (`winget install Gyan.FFmpeg`).
2. Download **`AetherClip.exe`** from [GitHub Releases](https://github.com/Fameboyq/AetherClip/releases).
3. Double-click to start the rolling replay buffer, or drag any video onto `AetherClip.exe` to shrink it for Discord!

```bash
# Start 60-second rolling buffer at 30 FPS
AetherClip.exe --buffer 60 --fps 30

# Shrink any video under 9.5 MB for Discord
AetherClip.exe discord gameplay.mp4
```

## License

MIT License © 2026 [Fameboyq](https://github.com/Fameboyq)
