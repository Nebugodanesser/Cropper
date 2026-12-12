<div align="center">

<img src="assets/icons/scalable/apps/io.github.cropper.Cropper.svg" width="112" alt="Cropper icon">

# Cropper

**A small, friendly video editor and converter for GNOME.**

Split a clip into parts, trim and reorder them on a timeline, preview the result, and export it. Powered by FFmpeg with a clean GTK 4 / libadwaita interface.

[![Rust](https://img.shields.io/badge/Rust-1.85%2B-b7410e?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![GTK](https://img.shields.io/badge/GTK-4.6%2B-4a86cf?logo=gtk&logoColor=white)](https://gtk.org)
[![libadwaita](https://img.shields.io/badge/libadwaita-1.1%2B-9141ac)](https://gnome.pages.gitlab.gnome.org/libadwaita/)
[![FFmpeg](https://img.shields.io/badge/FFmpeg-4.4%2B-007808?logo=ffmpeg&logoColor=white)](https://ffmpeg.org)
[![License](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

</div>

<p align="center">
  <img src="screenshots/main-light.png" width="49%" alt="Cropper in the light theme">
  <img src="screenshots/main-dark.png" width="49%" alt="Cropper in the dark theme">
</p>

## Features

- **Timeline editing** — split at the playhead, trim each part by dragging its edges, delete parts with ripple, and drag clips to reorder them.
- **Live sequence preview** — play the edited result, not just the source, before exporting.
- **Undo and redo** — experiment freely, then step back through your edits.
- **Built-in preview** — play, pause, and seek without leaving the app.
- **Useful presets** — MP4 and MKV with H.264 or H.265, WebM, GIF, MP3, or a fast stream-copy cut with no re-encoding.
- **Quality and resolution controls** — High, Standard, and Small quality presets, plus 4K to 480p output sizes.
- **Drag and drop** — drop a video onto the window, use the file chooser, or pass a path on the command line.
- **Progress and cancel** — long conversions show live progress and can be stopped safely.
- **Sensible defaults** — results go to your XDG **Videos** folder as `<name>-cropped.<ext>`, with numbered names when a file already exists.
- **Light and dark themes** — follow the system or force either theme.
- **Six languages** — English, Russian, Simplified Chinese, Spanish, French, and German. Cropper follows the system language and falls back to English.
- **Remembers your choices** — theme, language, format, quality, resolution, and output folder are persisted.

## Requirements

Cropper is supported on Debian 12, Debian 13, Ubuntu 22.04, Ubuntu 24.04,
Ubuntu 26.04, and Fedora 45.

### Runtime

| Dependency | Why it is needed |
| --- | --- |
| **FFmpeg** (with `ffprobe`) | Reading metadata and doing the actual trimming/conversion. |
| **GTK 4.6+** | The user interface. |
| **libadwaita 1.1+** | GNOME widgets, header bars, preferences, and color schemes. |
| **GStreamer 1.20+** with `base`, `good`, `bad`, and `libav` plugins | Decoding video for the embedded preview. |
| **GTK 4 GStreamer media backend** | Connects GTK's `GtkVideo` to GStreamer. On Ubuntu this is `libgtk-4-media-gstreamer`. |

The preview uses GStreamer, so the codecs you want to preview must be installed. Conversion always uses FFmpeg and is independent of the preview backend.

### Build

- Rust **1.85** or newer (the project uses the 2024 edition)
- Cargo
- `pkg-config` and a C compiler
- GTK 4 development headers
- libadwaita development headers

### Debian / Ubuntu

```bash
sudo apt update
sudo apt install -y \
  build-essential pkg-config \
  libgtk-4-dev libadwaita-1-dev \
  ffmpeg \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
  gstreamer1.0-plugins-bad gstreamer1.0-libav \
  libgtk-4-media-gstreamer
```

> Ubuntu 22.04 ships GTK 4.6 and libadwaita 1.1, which is the minimum supported
> by this project. The same instructions apply to Debian 12/13 and Ubuntu
> 22.04/24.04/26.04.

### Fedora

Fedora enables RPM Fusion so that the full FFmpeg build (with `libx264` and
`libx265`) can be installed:

```bash
sudo dnf install \
  https://download1.rpmfusion.org/free/fedora/rpmfusion-free-release-$(rpm -E %fedora).noarch.rpm
sudo dnf install gcc pkg-config gtk4-devel libadwaita-devel ffmpeg \
  gstreamer1-plugins-base gstreamer1-plugins-good \
  gstreamer1-plugins-bad-free gstreamer1-plugin-libav
```

Fedora's default `ffmpeg-free` package can also be used: Cropper detects the
missing `libx264` and falls back to OpenH264 for MP4/MKV, and hides the H.265
presets when `libx265` is unavailable.

### Arch Linux

```bash
sudo pacman -S base-devel pkgconf gtk4 libadwaita ffmpeg \
  gst-plugins-base gst-plugins-good gst-plugins-bad gst-libav
```

## Build and run

```bash
git clone https://github.com/Nebugodanesser/Cropper.git
cd cropper
cargo build --release
./target/release/cropper
```

Or use the Makefile:

```bash
make          # release build
make run      # build and launch
make test     # run unit tests
```

## Install

```bash
make
sudo make install
```

This installs:

- `cropper` into `/usr/local/bin`
- the desktop entry into `/usr/local/share/applications`
- AppStream metadata into `/usr/local/share/metainfo`
- the scalable icon into `/usr/local/share/icons/hicolor/scalable/apps`
- the bundled translations into `/usr/local/share/cropper/locales`

Use `PREFIX=/usr` to install into `/usr`, or `DESTDIR=...` for staging:

```bash
sudo make install PREFIX=/usr
make install DESTDIR="$PWD/pkgroot" PREFIX=/usr
```

Uninstall with:

```bash
sudo make uninstall
```

## Usage

1. Open a video with **Choose video…**, drag and drop it onto the window, or run `cropper video.mp4`.
2. Edit on the timeline:
   - Click the ruler to move the playhead.
   - Press **Split** (or <kbd>S</kbd>) to cut the clip at the playhead.
   - Drag a clip's left or right edge to trim it. Zoom in for frame-accurate edits.
   - Drag a clip sideways to reorder it, or press <kbd>Delete</kbd> to remove the selected part. Later parts move left to close the gap.
   - Use the undo/redo buttons or <kbd>Ctrl</kbd>+<kbd>Z</kbd> / <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Z</kbd>.
   - Zoom in for frame-level work, or press **Fit** to show the whole project.
3. Choose the output format, quality, and resolution.
4. By default, results are saved to your **Videos** folder (the XDG Videos directory). Use the folder button next to **Save to** to pick a different folder.
5. Press **Export video** in the header. When the job finishes, use **Show file** in the notification to open the result in your file manager.

### Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| <kbd>Space</kbd> | Play or pause the edited sequence |
| <kbd>S</kbd> | Split at the playhead |
| <kbd>Delete</kbd> | Delete the selected segment |
| <kbd>Ctrl</kbd>+<kbd>Z</kbd> | Undo |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Z</kbd> or <kbd>Ctrl</kbd>+<kbd>Y</kbd> | Redo |
| <kbd>Ctrl</kbd>+<kbd>O</kbd> | Choose a video |
| <kbd>Ctrl</kbd>+<kbd>Enter</kbd> | Export video |
| <kbd>Ctrl</kbd>+<kbd>,</kbd> | Open settings |
| <kbd>Ctrl</kbd>+<kbd>Q</kbd> | Quit |

### Sample video

A small synthetic clip is included so the app can be tried without preparing a
file first:

```bash
./target/release/cropper samples/demo.mp4
```

`samples/demo.mp4` is 12 seconds long, 1280 × 720, H.264 video with a silent AAC
track. It is generated locally with FFmpeg, contains no third-party footage, and
is the clip used in the screenshots above. See
[`samples/README.md`](samples/README.md) for details, or run `make sample` to
regenerate it.

## Output presets

| Format | Video | Audio | Notes |
| --- | --- | --- | --- |
| **MP4** | H.264 | AAC | Plays almost everywhere; optimized with `+faststart`. |
| **MP4 (H.265)** | H.265 | AAC | Better compression, smaller files, slower to encode; tagged `hvc1` for Apple devices. |
| **WebM** | VP9 | Opus | Smaller files, but slower to encode. |
| **MKV** | H.264 | AAC | Matroska container. |
| **MKV (H.265)** | H.265 | AAC | Matroska container with HEVC video. |
| **Copy** | Original | Original | No re-encoding; only available when the project is a single segment. Cuts land on the nearest keyframe. |
| **GIF** | GIF | — | Silent, palette-optimized animation for short clips. |
| **MP3** | — | MP3 | Audio only. |

H.265 encoding uses `libx265`; it needs an FFmpeg build with `--enable-libx265`
(standard in Ubuntu and Debian). When the encoder is unavailable, Cropper hides
the H.265 presets and falls back to the matching H.264 container. Quality presets
control the H.264/VP9/H.265 CRF, audio bitrate, and GIF size/frame rate:

| Quality | H.264 CRF | H.265 CRF | VP9 CRF | Audio | GIF |
| --- | --- | --- | --- | --- | --- |
| High | 18 | 22 | 30 | 192 kbps | 720 px / 15 fps |
| Standard | 23 | 27 | 34 | 128 kbps | 480 px / 12 fps |
| Small | 28 | 32 | 38 | 96 kbps | 360 px / 10 fps |

Resolution can be left at **Original**, or limited to 2160p, 1440p, 1080p, 720p, or 480p. Cropper only scales down; the aspect ratio is preserved.

## Themes, language, and settings

Cropper follows the system theme and language by default. Both can be changed in **Main menu → Settings**:

<p align="center">
  <img src="screenshots/settings-dark-ru.png" width="360" alt="Settings in Russian with the dark theme">
</p>

Settings are stored in:

```
${XDG_CONFIG_HOME:-~/.config}/cropper/settings.toml
```

Example:

```toml
appearance = "system"   # system | light | dark
language = "system"     # system | en | ru | zh_CN | es | fr | de
format = "mp4"          # mp4 | webm | mkv | copy | gif | mp3
quality = "standard"    # high | standard | small
resolution = "original" # original | uhd2160 | qhd1440 | fhd1080 | hd720 | sd480
# output_folder = "/home/user/Videos/Exports"
```

Language detection checks `LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, and `LANG`. Cropper recognizes English (`en`), Russian (`ru`), Simplified Chinese (`zh`), Spanish (`es`), French (`fr`), and German (`de`); anything else falls back to English.

### Custom translations

The built-in strings live in `locales/en.toml`, `locales/ru.toml`, `locales/zh_CN.toml`, `locales/es.toml`, `locales/fr.toml`, and `locales/de.toml`. At runtime, Cropper also looks for overrides in:

```
/usr/share/cropper/locales/<lang>.toml
/usr/local/share/cropper/locales/<lang>.toml
${XDG_DATA_HOME:-~/.local/share}/cropper/locales/<lang>.toml
```

To fix a string or add a local variation, copy the relevant file there and edit it. Missing keys fall back to the bundled English text.

## How it works

Cropper calls `ffprobe` to read the duration, codecs, dimensions, and frame rate. Conversions are run in a background thread with `-progress pipe:1`, which provides the progress bar and speed display. Cancelling kills FFmpeg and removes the incomplete output file.

For re-encoded formats, the export uses one FFmpeg filter graph with a `trim`/`atrim` pair per segment and a `concat` stage, so all parts are joined in a single pass. The **Copy** preset uses stream copy instead: it is much faster and lossless, but it only works for a single segment and can only cut at keyframes.

If FFmpeg is somewhere unusual, point Cropper at it with environment variables:

```bash
CROPPER_FFMPEG=/path/to/ffmpeg CROPPER_FFPROBE=/path/to/ffprobe cropper
```

## Packaging

A Debian package can be built with [`cargo-deb`](https://github.com/kornelski/cargo-deb):

```bash
cargo install cargo-deb
make deb
```

An RPM package can be built on Fedora with `rpmbuild`; the spec lives in
`packaging/rpm/cropper.spec`:

```bash
make rpm
```

The binary RPM is written to `target/rpmbuild/RPMS/` and the source RPM to
`target/rpmbuild/SRPMS/`.

The desktop file, AppStream metadata, icon, and translations are installed by
`make install` and are also listed in `[package.metadata.deb]` in
`Cargo.toml`.

Prebuilt packages are attached to
[GitHub releases](https://github.com/Nebugodanesser/Cropper/releases):

```bash
sudo apt install ./cropper_2.0.0-1_amd64.deb
sudo dnf install ./cropper-2.0.0-1.fc45.x86_64.rpm
```

## Publishing

The AppStream metadata and clone URL point at
<https://github.com/Nebugodanesser/Cropper>. The application ID is
`io.github.cropper.Cropper`; if you fork the project, update it consistently in
the source, resources, desktop file, metainfo, icon path, Makefile and Debian
metadata.

Before publishing a release, run:

```bash
cargo test
desktop-file-validate data/io.github.cropper.Cropper.desktop
appstreamcli validate data/io.github.cropper.Cropper.metainfo.xml
```

## Contributing

Issues and pull requests are welcome. Before sending a change:

```bash
cargo fmt
cargo test
cargo build --release
```

Please keep the interface minimal, test both themes, and make sure all bundled translation keys stay in sync.

## License

Cropper is released under the [MIT License](LICENSE).
