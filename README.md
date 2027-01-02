<h1 align="center"><img src="docs/banner.svg" alt="cullreel. Compare similar shots, keep the best one and trim your videos." width="100%"></h1>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-0b76b8" alt="License: MIT"></a>
  <a href="https://github.com/rexllz/cullreel/releases/latest"><img src="https://img.shields.io/github/v/release/rexllz/cullreel?label=release&amp;color=e09b3d" alt="Latest release"></a>
  <a href="#platform-support"><img src="https://img.shields.io/badge/platform-Linux%20%C2%B7%20macOS-3d6f86" alt="Platform: Linux and macOS"></a>
  <a href="https://github.com/rexllz/cullreel/actions/workflows/checks.yml"><img src="https://img.shields.io/github/actions/workflow/status/rexllz/cullreel/checks.yml?branch=main&amp;label=checks" alt="Automated checks"></a>
</p>

<p align="center">
  <a href="https://rexllz.github.io/cullreel/">Website</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#try-it-without-your-own-photos">Sample files</a> ·
  <a href="#platform-support">Supported formats</a> ·
  <a href="docs/guide.md">Guide</a> ·
  <a href="#privacy-and-safety">Privacy</a>
</p>

## What is Cullreel?

A photo and video culling tool for Linux and macOS. Compare similar photos,
pick the best take and trim videos in your browser. Files stay on your computer unless you enable phone access.
Cullreel was called photocull until the end of 2026.

## Quick start

**Linux x86-64**, with glibc 2.34 or newer (most distributions since 2022).
Download, unpack and run:

```sh
curl -LO https://github.com/rexllz/cullreel/releases/download/v0.4.2/cullreel-0.4.2-linux-x86_64.tar.gz
tar -xzf cullreel-0.4.2-linux-x86_64.tar.gz
./cullreel-0.4.2-linux-x86_64/cullreel
```

Videos also need `ffmpeg` and `ffprobe`. To remove Cullreel, delete the folder.
The [release page](https://github.com/rexllz/cullreel/releases/tag/v0.4.2) has the checksum.

**Arch Linux.** To let pacman manage Cullreel, build a package and start it with `cullreel`:

```sh
sudo pacman -S --needed git base-devel
git clone --depth 1 https://github.com/rexllz/cullreel.git
cd cullreel/packaging/arch
makepkg -si
```

[The recipe](packaging/arch/PKGBUILD) compiles the released version as your user, runs its tests and then asks for your password to install it.
Remove it with `sudo pacman -R cullreel`.

**macOS, or from source.** Use Git and [Rust](https://rustup.rs) with Cargo. On macOS
you also need the Xcode command line tools.

```sh
git clone https://github.com/rexllz/cullreel.git
cd cullreel
./cullreel.sh
```

The launcher builds the app on first use. Either way a local review page opens
in your browser. See [requirements](#requirements) for optional formats.
Choose a folder or paste a path. Scanning leaves the originals untouched.
Select **Quit** or press **Ctrl+C** in the terminal to stop.

> [!IMPORTANT]
> Check the selections before choosing **Keep best** or applying a trim.
> Rejected files and replaced videos move to the Trash. For files over
> 4 MiB, [duplicate detection samples the contents](docs/guide.md#both-platforms).
> Keep a backup and review the results before emptying the Trash.

![Similar shots grouped for comparison with focus and exposure scores](docs/review.png)

- **Fast on a full card.** On Linux, 1,773 photos and 76 videos were on the page in 7 seconds instead of 85.
  The [Rust program](docs/guide.md#how-it-works) reads only the small previews inside the JPEGs and one
  frame of each video, on all processor cores.
- [Compare duplicate photos and bursts](docs/guide.md#reviewing-photos) side by side.
- [Preview video cuts](docs/guide.md#reviewing--trimming-videos) before exporting.
- [Phone access](docs/guide.md#review-from-your-phone--send-to-phone) is off by default.
  Only enable it on a trusted network. Files travel over unencrypted HTTP.

## Platform support

| | macOS | Linux |
|---|---|---|
| Review page, grouping, phone access | Yes | Yes |
| Media engine | Swift helper using ImageIO, AVFoundation and Vision | In-process Rust decoder, plus `ffmpeg` / `ffprobe` |
| Photos | Formats macOS ImageIO can read, including JPEG, HEIC and camera RAW | JPEG, PNG, TIFF, WebP; HEIC/HEIF with `heif-convert`; TIFF-based RAW via the embedded JPEG preview |
| Videos | Formats AVFoundation can read, typically `.MOV` / `.MP4` / `.M4V` | `.MOV` / `.MP4` / `.M4V` / `.AVI` through the MP4 parser and `ffmpeg` |
| Photo score | Focus (faces or salient subject when Vision finds one), tilt, exposure; Apple face-capture quality is blended in | Focus of the whole frame, tilt, exposure |
| Video junk detection | Vision scene labels plus heuristics: `floor`, `wall`, `pocket`, `dark`, `blank`, `empty`, `blur`, `shake` | Heuristics only: `dark`, `blank`, `empty`, `blur`, `shake` |
| Trim export | AVFoundation passthrough, then highest-quality re-encode | `ffmpeg` stream copy, then H.264/AAC re-encode |
| Trash | macOS Trash | FreeDesktop Trash, including a camera card or external drive |
| Folder chooser | macOS folder dialog | Desktop portal; you can always paste a path |
| Cache | `~/Library/Caches/cullreel/` | `$XDG_CACHE_HOME/cullreel/` or `~/.cache/cullreel/` |

The review workflow is the same on both systems. Scores and auto-detected cuts
are starting suggestions, not verdicts — always compare by eye before emptying
the Trash.

## Requirements

Building from source downloads Rust crates, so that machine needs network access
once. After that, Cullreel itself stays on the local computer.

### macOS

- macOS
- Xcode command line tools (provides the Swift compiler):

  ```sh
  xcode-select --install
  ```

- Rust / Cargo (`brew install rust` or `rustup`)
- A web browser

### Linux

- Rust / Cargo, only to build from source
- `ffmpeg` and `ffprobe` for video thumbnails, analysis and trim
- `heif-convert` from libheif if you want HEIC/HEIF photos
- A desktop portal (`xdg-desktop-portal`) for the folder chooser; pasting a
  folder path works without it
- `xdg-open` to launch the browser and the file manager
- A web browser

Photos can still be reviewed if `ffmpeg` is missing. Video thumbnails,
analysis and trim need `ffmpeg` and `ffprobe`.

## Try it without your own photos

A small Python 3 script makes a folder of sample pictures. It works with the
download and with a source checkout:

```sh
curl -LO https://raw.githubusercontent.com/rexllz/cullreel/main/demo/make_demo.py
python3 make_demo.py demo-photos
```

Then open `demo-photos` from the Cullreel page, or start with it:
`./cullreel-0.4.2-linux-x86_64/cullreel demo-photos` for the download,
`./cullreel.sh demo-photos` in a checkout. Running the script again replaces
what it made, so keep personal files out of that folder.

The demo set contains bursts where one frame is good, one is tilted and one is
out of focus, plus exact copies, a few one-off scenes and a 3-second clip.
On macOS the script uses `sips` and, when Swift is available, writes the demo
clip. On Linux it uses `ffmpeg`.

## Privacy and safety

- **Files stay on your computer.** The page works without internet access and
  listens on `127.0.0.1`.
- **Phone access is off by default and not encrypted.** Turn it on only on a
  network you trust, and off when you finish.
- **Nothing is deleted right away.** Rejected files and replaced videos go to
  the Trash. **Undo** is available for ten seconds.

See [the security notes](SECURITY.md) and [where data is stored](docs/guide.md#where-data-is-stored).

## Command line options

```text
cullreel [folder] [--port N] [--no-open]

--port N     port for the page (default 8777)
--no-open    don't open the browser; use the printed link
```

To stop, press **Ctrl+C** in the terminal or **Quit** on the page.

In a source checkout, `./cullreel.sh` takes the same options and builds first when needed.
It also has `./cullreel.sh stop`, which stops every running Cullreel. You can symlink it into
a directory on your `PATH` (for example `~/.local/bin`).

## Guide

<a id="start-from-any-directory"></a><a id="reviewing-photos"></a><a id="reviewing--trimming-videos"></a><a id="review-from-your-phone--send-to-phone"></a><a id="scores-and-the-best-shot"></a><a id="how-it-works"></a><a id="where-data-is-stored"></a><a id="limitations"></a>

- [Start from any directory](docs/guide.md#start-from-any-directory)
- [Review photos](docs/guide.md#reviewing-photos) and [trim videos](docs/guide.md#reviewing--trimming-videos)
- [Shortcuts, filters and sorting](docs/guide.md#filtering-sorting--shortcuts)
- [Use your phone](docs/guide.md#review-from-your-phone--send-to-phone)
- [How shots are scored](docs/guide.md#scores-and-the-best-shot)
- [Limitations](docs/guide.md#limitations)
- [How it works](docs/guide.md#how-it-works)

[Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [MIT license](LICENSE)

Copyright (c) 2026 rexllz. Keep the license notice when you redistribute the code.
If you build on it, please credit it with a link:

```md
Based on [Cullreel](https://github.com/rexllz/cullreel) by rexllz
```
