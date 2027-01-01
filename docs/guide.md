# Using Cullreel

[Back to the README](../README.md)

The screenshots show the [demo set](../README.md#try-it-without-your-own-photos).

## Start from any directory

From the checkout, link the launcher into a directory on your `PATH`.
If the command already exists, use a different link name or keep running
`./cullreel.sh` from the checkout.

```sh
mkdir -p "$HOME/.local/bin"
ln -s "$PWD/cullreel.sh" "$HOME/.local/bin/cullreel"
```

Keep the checkout in place. The launcher rebuilds when the Rust sources
change. To remove the shortcut, unlink only the link you created. See
[local data](#where-data-is-stored) for cache locations.

![Start page](welcome.png)

To skip the chooser, pass the folder: `cullreel /path/to/photos`.

If the photos are on a camera or memory card, choose the folder where the
system mounted that volume. Some cameras stay in charging mode until you
switch them to file transfer.

## What to expect on the first run

- **Progressive loading:** the initial pass reads metadata and thumbnails in
  parallel and opens the review page right away. Deeper photo scoring and
  video segment analysis continue in the background (shown as a live status
  pill in the header), and clicking any video analyzes it on demand
  immediately.
- Later scans reuse the SQLite cache and only read new or changed files.
- On macOS the first run compiles the native Swift media helper once (about
  20–30 seconds).
- The system may ask whether the terminal can access the folder or removable
  volume you picked. Allow it, or the scan finds nothing.

## Dual workflows: Photos & Videos

When a folder contains both photos and videos, Cullreel shows a top-level
**Photos | Videos** switcher in the header so each media type uses its own
grouping rules, scoring weights, sort options, and controls. Default ordering
is **Newest first** across both pipelines.

### Reviewing photos

Each group shows the shots side by side, best first.

Each group has two buttons that finish it in one tap:

- **Keep best, trash N** moves every shot except the best one to the Trash
  straight away. **Keep best of N groups** in the toolbar does the same for
  every group shown, after one confirmation.
- **Keep all** keeps every shot and marks the group done: it leaves the group
  list and its shots move to Unique, tagged "Not a duplicate". This is kept in
  memory only: it lasts through Refresh and setting changes, and is forgotten
  when you open another folder or restart Cullreel. **Restore N skipped** in
  **Options** brings those groups back.

After anything is moved to the Trash (or replaced by a video trim), an **Undo**
button appears for ten seconds and puts that batch back where it was. Files
stay in the Trash until you empty it either way.

For anything in between, click a shot to switch it between **KEEP** and
**TRASH**, then press **Move to Trash**.

- **View** opens a shot full size; `←` `→` flip between shots.
- **Move to Trash** moves the marked photos, or the marked videos when you are
  in **Videos**. Nothing is deleted permanently until you empty the Trash.

Photo tabs:

| Tab | Shows |
|---|---|
| **All** | Every photo group |
| **Identical** | Matching sizes and [content signatures](#both-platforms). Extra copies start out marked for the Trash. |
| **Similar** | Look-alike shots: bursts, retakes, a subject that moved. Nothing is pre-marked. |
| **Unique** | Every photo with no look-alike, so you can see what was left out and trash any of those too. |
| **Every photo** | All photos, newest first. **Review one by one** opens them full size: `←` `→` (or swipe) to move, `X` (or tap KEEP/TRASH) to mark, **Move N to Trash** without leaving the viewer, and send/download originals. |

![Unique tab](unique.png)

![Every photo tab, with find, day, order and size controls](every.png)

![Reviewing one by one in the full-size viewer](viewer.png)

### Reviewing & trimming videos

![Playing a video](videos.png)

Switching to the **Videos** pipeline applies video-specific grouping, ranking,
and segment cutting. It opens on **Every video** when there are no retakes to
compare:

| Tab | Shows |
|---|---|
| **All** | Every video duplicate or retake group |
| **Identical** | Videos with matching sizes and [content signatures](#both-platforms). Extras start out marked for the Trash. |
| **Similar** | Multiple takes of the same scene filmed within the video retake window (default 2 minutes, adjustable up to 30 minutes) |
| **Needs trim** | Clips with auto-detected meaningless segments. macOS can flag `floor`, `wall`, `pocket`, `dark`, `blank`, `empty`, `blur` and `shake`. Linux flags `dark`, `blank`, `empty`, `blur` and `shake`. |
| **Unique** | Videos with no duplicate or retake |
| **Every video** | All videos, newest first, with **Review & trim one by one** |

Every video tile displays its duration, video score, detected junk badges
(for example `✂ Cut 4.5s · dark, shake` or `Junk clip`), and a **red/green
mini timeline bar** showing where bad segments sit at a glance.

Toolbar actions in the Videos pipeline:

- **Auto-trim N shown:** cuts detected meaningless segments across all shown
  clips in one go (originals move to Trash with Undo).
- **Mark N junk clips:** marks accidental micro-clips for Trash.

#### Interactive video timeline cutter

Click **✂ Trim** or **Play** on any video to open the player with the
interactive filmstrip timeline underneath:

- **Skip cuts preview:** enabled by default — while playing, the player
  automatically jumps over red **CUT** segments so you preview the final result
  before saving.
- **Click any segment** (or press `C`) to toggle it between **KEEP** and
  **CUT** across the head, tail, or middle of the clip.
- **Drag the white boundary handles** between segments to fine-tune cut points
  while live-scrubbing the video frame.
- **Live manual controls while watching:**
  - `⊣ Cut before` (`[`) — cut everything before the playhead.
  - `Cut after ⊢` (`]`) — cut everything after the playhead.
  - `✂ Cut range` (`I` to mark start → `O` to cut to playhead, `Esc` to cancel)
    — cut any mid-clip range on the fly.
  - `Split` (`T`) — split the segment at the current playhead.
  - `−1s` / `+1s` (`Shift+←` / `Shift+→`), `1×` / `1.5×` / `2×` playback speed,
    click/drag ruler scrubbing, and `↶ Undo edit` (`Z`).
  - Presets: **Auto**, **Ends only** (trim head/tail only), **Keep all**.
- **Apply Cut** / **Apply & Next →**: exports the kept segments, replaces the
  clip in place, moves the original to the Trash, and offers **Undo**.
  - **macOS:** AVFoundation passthrough for a fast lossless remux, falling
    back to highest-quality re-encode if needed.
  - **Linux:** `ffmpeg` stream copy first, falling back to H.264/AAC
    re-encode if the copy cannot be concatenated.

### Filtering, sorting & shortcuts

Finding files among thousands (the row under the toolbar):

- **Find**: type any part of a file or folder name, e.g. `0154` for
  `DSC_0154.JPG`.
- **Day**: show one day only (newest day first); each day lists its count.
- **Order**: newest first (default), oldest first, file name, largest first,
  lowest score first, plus photo-specific (**most tilted**, **worst exposure**)
  and video-specific (**most junk to cut**, **longest**) orders.
- **S / M / L**: fluid grid picture size.
- **Strict / Loose**: visual similarity threshold (configured independently for
  Photos and Videos).

Press **Options** for the rest:

- **Taken within**: burst / retake time window (independent for Photos and
  Videos).
- **Refresh**: pick up files added to the folder since the scan.
- **Unmark all**: keep everything in the current workflow.

Keyboard shortcuts:

- Grid: `J`/`K` next/previous group, `1`–`9` toggle a shot, `B` keep best
  (trash the rest), `A` keep all (group done), `Space` open viewer.
- Viewer: `←`/`→` previous/next item, `X` toggle KEEP/TRASH, `S` send to
  connected phone, `Esc` close.
- Video trimmer: `Space` play/pause, `[` cut before, `]` cut after, `I`/`O`
  mark cut range, `T` split, `C` toggle segment at playhead, `Z` undo timeline
  edit, `Shift+←`/`→` seek ±1s.

## Review from your phone & Send to phone

<img src="phone.png" alt="Review page on a phone" width="300">

> [!WARNING]
> **Phone access is not encrypted.** While it is switched on, the page, its
> key and **the photos and videos themselves** (thumbnails, previews and
> downloads) travel over your local network as plain HTTP. On a network shared
> with people you don't know (public, office, hotel, some apartment-building
> Wi-Fi), someone capturing traffic could see those files, or read the key and
> then **view, download or trash the files in the open folder**. Only switch it
> on when you trust everyone on that network (or use your phone's own hotspot),
> and switch it off when you're done. It is off by default, and the page shows
> a warning bar on both this computer and the phone while it is on.

You can review on a phone while the files stay on this computer:

1. On the review page, click **Phone** and confirm. The operating system may
   ask to allow incoming connections; choose Allow. If a firewall is enabled,
   allow inbound TCP on the review port (8777 unless you passed `--port`).
2. Scan the QR code with the phone's camera. If the computer is on both
   Ethernet and Wi-Fi, the code uses the Wi-Fi address, and each local address
   answers on its own interface. The toolbar updates from
   **Phone: waiting…** to **Phone: connected** as soon as the phone opens the
   page. If the camera opens the link but the page never loads, type the URL
   shown under the QR code, and check that the phone is on Wi-Fi rather than
   cellular data.
3. Tap a shot to mark it, tap **View** to see it full size (swipe to flip
   between shots, pinch to zoom), and use **Move to Trash** as on this
   computer. Files are moved to the Trash on this computer; nothing on the
   phone is touched.
4. Click **Phone: connected** → **Turn off phone access** when you're done.

If the phone cannot open the page:

- Confirm the phone is on the same local network as this computer, using Wi-Fi
  rather than cellular data.
- If a firewall is enabled, allow inbound TCP on the review port.
- Type the URL shown under the QR code. After a restart or after turning phone
  access off and on, scan the new code; the old one no longer works.
- Guest, hotel and some shared building networks isolate devices from each
  other. Phone access cannot work on those networks; a phone hotspot can.

### Send originals directly from this computer to your phone

Once Phone access is on, you can push original photos and videos from this
computer across **every tab** (Photos & Videos) and from the full-size viewer:

- **One-click send:** click **↗ Phone** on any tile — or click **Send to
  phone** (press `S`) in the full-size viewer — to immediately trigger the
  download on your connected phone.
- **Batch send:** click **+** on several tiles across any tabs, then click
  **Send N to phone** in the top bar.
- **No duplicate sends:** sent items are automatically unselected and marked
  green **✓ Sent** so they won't be sent twice during the session.
- **Originals only (no `.zip`):** files pushed from this computer always
  download individually as their untouched originals. On Android/desktop they
  download sequentially; on iPhone Safari, the first original triggers
  immediately and a **From computer** banner lists each file with **Download
  next**, individual **Download**, and **Original** (long-press → *Save to
  Photos*).

### Download directly from the phone

- **One file:** tap **View**, then **Download** to save the original file, or
  **Original** to open it full size (on an iPhone, long-press it to save to
  Photos).
- **Several files:** tap **↓ Select** on each shot you want, then **Download
  N** at the top to download them as a stored `.zip` archive (up to 500 files).

For a RAW + JPEG pair the JPEG is the file sent. Both devices must be on the
same network, and this computer must stay awake. Some networks (guest, hotel,
some shared building Wi-Fi) isolate devices from each other; phone access
cannot work there.

## Scores and the "Best" shot

### Photos

Every photo in a group gets a score out of 100:

| Check | Weight | How it is measured |
|---|---|---|
| **Focus** | 40% | Edge sharpness (Tenengrad). On macOS this is measured inside the faces if Vision finds any, otherwise the region that draws the eye. On Linux it is measured across the whole frame. Shown relative to the sharpest shot in the group. On macOS, Apple's face capture quality (blur, eyes, expression) is blended in when faces are present. |
| **Level** | 35% | The tilt of the longest straight near-level edge (horizon, shoreline, railing), found with a Hough transform. "Tilt n/a" means there is no such line; the check is then left out of the score. |
| **Exposure** | 25% | Share of the frame blown to white or crushed to black, plus overall brightness. |

A clearly over- or under-exposed shot is never best while another is available;
then the highest score wins; ties fall back to having a RAW file, more pixels,
a larger file, and a name without "copy".

A RAW file and its same-named JPEG (`DSC_0001.NEF` + `DSC_0001.JPG`, or
`IMG_0002.DNG` + `IMG_0002.JPG`) count as one shot and stay paired.

### Videos

Every analyzed video gets a score out of 100:

| Check | Weight | How it is measured |
|---|---|---|
| **Usable** | 35% | Share of clip duration not flagged as meaningless. macOS can use Vision labels (`floor`, `wall`, `pocket`) as well as `dark`, `blank`, `empty`, `blur` and `shake`. Linux uses `dark`, `blank`, `empty`, `blur` and `shake`. |
| **Stability** | 25% | Camera steadiness measured from frame-to-frame motion deltas across kept frames. |
| **Focus** | 20% | Median edge sharpness (Tenengrad) across kept frames (relative to the sharpest take in a group). |
| **Exposure** | 20% | Average exposure quality across kept frames. |

Accidental junk clips are never ranked best take when a usable take exists;
ties favor higher resolution, longer usable duration, and original filenames.

## Where data is stored

**On macOS**, in `~/Library/Caches/cullreel/`:

- SQLite scan index (`index.db`), thumbnails (`thumbs/`, ~50 KB each), and
  video filmstrips (`strips/`);
- compiled native Swift helper binaries (`bin/`);
- full-size photo previews (`previews/`, ~1 MB each), created on demand and
  capped at 500 MB (least recently viewed dropped first).

**On Linux**, in `$XDG_CACHE_HOME/cullreel/` or `~/.cache/cullreel/`:

- the same SQLite index, thumbnails, filmstrips and previews;
- no Swift helper binaries.

Delete the cache folder any time; it is rebuilt as needed.

**On the phone**, nothing is kept unless you save it:

- Thumbnails, filmstrips and previews may sit in the browser's temporary cache
  for up to an hour. Closing the tab or clearing website data removes them.
- Videos and full-size originals are streamed and not cached by the browser.
- **Download** / **Send to phone** saves originals to the browser's downloads
  (`Files › Downloads` on iPhone). Long-press on **Original** → **Save to
  Photos** saves a copy to your photo library.

## Limitations

### Both platforms

- For files larger than 4 MiB, Cullreel compares the size and three 1 MiB
  samples from the start, middle and end. Two files that differ elsewhere
  can appear in **Identical**. Verify valuable originals before discarding a copy.
- A retake with a very different exposure may not be grouped with its siblings,
  because grouping looks at colour.
- Lossless passthrough cuts align to keyframe boundaries; when a codec or
  container doesn't support passthrough, Cullreel falls back to re-encoding.
- Score weights and segment-detection thresholds are sensible defaults living
  at the top of `rust/src/grouping.rs`, `cullreel/mediabridge.swift`, and the
  Linux media modules.
- `.LRF` and `.LRV` proxy files are used when present; they are not listed as
  separate videos.

### macOS

- The Swift helper needs the Xcode command line tools on first run.
- Face-quality blending and Vision scene labels (`floor`, `wall`, `pocket`)
  are available here.

### Linux

- HEIC/HEIF photos need `heif-convert`. Without it, those files are skipped
  unless `ffmpeg` can decode them.
- TIFF-based RAW files (`.NEF`, `.CR2`, `.ARW`, `.DNG` and similar) are reviewed
  from the largest embedded JPEG preview, not from a full sensor decode.
- Many cameras store smaller previews inside each JPEG. Thumbnails are made from
  those, so a first scan reads a small part of each file. Photos without such
  previews are read whole, and their first scan takes longer on a memory card.
- Photo scoring uses focus, tilt and exposure of the whole frame. Face-quality
  blending is macOS-only.
- Video analysis does not use Vision scene labels, so `floor`, `wall` and
  `pocket` are not detected. Dark, blank, empty, blur and shake still are.
- Video work needs `ffmpeg` and `ffprobe`.

## How it works

```mermaid
flowchart LR
    subgraph Browser
        P[Review page on this computer<br>or a phone via QR code]
    end
    subgraph "Rust core (127.0.0.1; LAN only when phone access is on)"
        S[Async Axum HTTP server<br>session key + Notify long-poll]
        G[Parallel grouping & ranking<br>Photos pipe + Videos pipe]
    end
    subgraph "Media engine"
        M[macOS: Swift ImageIO · AVFoundation · Vision<br>Linux: Rust image decode · ffmpeg · FreeDesktop Trash]
    end
    C[(SQLite WAL + Cache<br>macOS ~/Library/Caches/cullreel<br>Linux ~/.cache/cullreel)]
    T[(Trash)]
    P <-->|JSON + media + Range| S
    S <--> G
    G <--> M
    G <--> C
    S -->|trashed files & replaced originals| T
```

1. **Fast parallel scan (Phase 1).** Rust walks the folder (`walkdir`), checks
   the WAL SQLite cache, and dispatches new files to the media engine.
   - **macOS:** a persistent multi-core `mediabridge` worker pool reads
     thumbnails and metadata with ImageIO and AVFoundation.
   - **Linux:** the same JSON operations run in-process. Photos are decoded
     with the `image` crate. Thumbnails use a preview stored in the JPEG
     (Multi-Picture Format) when it is large enough and shows the whole
     picture. HEIC uses `heif-convert` when needed. TIFF-based
     RAW files use the largest embedded JPEG preview. MP4/MOV metadata and
     cover art are read from the file itself. Without cover art, one key frame
     is read and decoded with `ffmpeg`.
     If a sibling `.LRF` or `.LRV` proxy exists, later frame extraction uses
     that smaller file.
   Content hashes run in parallel via `rayon`, and the UI opens immediately.
2. **Background analysis (Phase 2).** While you browse, background workers
   score the photos, starting with those in groups. Then they analyze the
   videos (320px decode, filmstrip sprite, and multi-keyframe fingerprints).
   - **macOS:** Vision adds face quality and scene labels.
   - **Linux:** scoring uses focus, tilt and exposure, and video cuts use
     dark/blank/empty/blur/shake heuristics.
   Clicking an unanalyzed video analyzes it on demand immediately.
3. **Separate grouping and ranking.** Photos group by content signature,
   visual similarity (16-band LSH) or burst window. Videos group by content
   signature, similar keyframes and duration, or retake window. A RAW file
   and its same-named JPEG count as one shot and stay paired.
4. **Safe Trash & trim.** Deletions and trim replacements move files to the
   Trash with Undo support.
   - **macOS:** `NSFileManager` moves items to the macOS Trash.
   - **Linux:** files go to the FreeDesktop Trash. On a camera card or
     external drive they go to that volume's own Trash.

The source tree is organized by task.

```text
cullreel.sh                launcher (auto-builds and runs the Rust release binary)
rust/Cargo.toml             Rust core crate manifest
rust/src/main.rs            CLI entry and local server bootstrap
rust/src/server.rs          async Axum server, Range streaming, phone LAN & inbox, trim + Undo
rust/src/scanner.rs         parallel directory walk, fast ingest, qhash, background analysis
rust/src/grouping.rs        photo & video grouping, LSH banding, scoring, and ranking
rust/src/db.rs              SQLite WAL cache and cache pruning
rust/src/bridge.rs          media worker pool, Trash, QR, folder picker
rust/src/media.rs           Linux photo decode, thumbnails, fingerprints, scoring
rust/src/previews.rs        Linux previews stored inside camera JPEGs
rust/src/mp4.rs             Linux MP4/MOV metadata, embedded cover art and key frames
rust/src/video.rs           Linux ffmpeg/ffprobe video ingest, analysis, and trim
rust/src/platform.rs        browser open, folder portal, QR, LAN addresses, and Linux Trash
rust/src/log.rs             TTY-aware formatted startup checks and runtime event logs
rust/src/model.rs           shared data structures and JSON DTOs
cullreel/mediabridge.swift unified native macOS helper (ImageIO, AVFoundation, Vision, Trash, QR)
cullreel/web/index.html    single-file frontend (Photos & Videos pipes, timeline cutter, phone UI)
demo/make_demo.py           optional synthetic demo media generator
```
