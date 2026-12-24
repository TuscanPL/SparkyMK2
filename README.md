# SparkyMK2

An open-source editor and librarian for the **Roland SP-404MKII**. It runs on Linux first,
and on Windows and macOS too. Plug the sampler in by USB and edit its samples, pads,
patterns, projects and screens from the computer, with no SD card shuffling.

It started as a Linux stand-in for Roland's official SP-404MKII App, which only runs on
Windows and macOS. It now does most of what that app does, and several things it doesn't:
a pattern editor with a piano roll, pattern chains, a bank library, a screen image editor,
and a file browser for the unit's storage and SD card.

![The Samples tab: pad grid, waveform with chop points, and every pad parameter](docs/screenshots/samples.png)

> Not affiliated with or endorsed by Roland Corporation. "SP-404MKII" and "Roland" are
> trademarks of Roland Corporation.

> Vibe coded: an AI assistant wrote most of this, from the protocol notes in
> [docs/re/](docs/re/), and tried against real hardware. See
> [How it was made](#how-it-was-made).

## Contents

- [Status](#status)
- [What it does](#what-it-does)
- [Install](#install)
- [Getting started](#getting-started)
- [The command-line tool](#the-command-line-tool)
- [Building from source](#building-from-source)
- [How it was made](#how-it-was-made)
- [Roadmap](#roadmap)
- [A note on SP Architect](#a-note-on-sp-architect)
- [Credits](#credits) and [License](#license)

## Status

**Usable day to day.** Tested against an SP-404MKII on firmware **5.52**. Linux is the
main platform. Testers have used it on Windows and on an Apple Silicon Mac.

The latest release is **[1.0.0](https://github.com/TuscanPL/SparkyMK2/releases/latest)**,
with everything described below. What changed in each release is in
[CHANGELOG.md](CHANGELOG.md).

How each feature compares with the official app is tracked in
[docs/parity.md](docs/parity.md).

## What it does

### Samples

- **Import** WAV, AIFF, FLAC or MP3 at any sample rate. Drop files from the computer onto
  a pad, or drag a sound off the SD card. Audio is converted to the unit's 48 kHz 16-bit
  format, and mono stays mono. Several files fill the pads that follow.
- **Edit every pad parameter.** Start, end and loop top are dragged on the waveform, which
  zooms with the mouse wheel. You also get chop points and the Attack and Release handles.
  Level, pan, gate, loop, direction, trigger, chromatic mode (Mono, Legato, Poly), BPM and
  sync, time stretch, vinyl, pitch, groove, rate, humanize, mute group, pad link and bus FX
  are all there. Most controls explain themselves when you hover over them.
- **Tempo tools.** Detect a sample's BPM, set it from Start–End, or detect it on import,
  following the official app's rules. **Use for…** gives one pad's BPM to its whole bank
  or the whole project.
- **Detect a pad's key.** The official app has no key detector. The result is shown in
  SparkyMK2 only, as the SP-404MKII has nowhere to keep it.
- **Truncate, normalize, delete and rename** samples. Drag pads to move, overwrite or
  exchange them, across banks too, and swap two whole banks.
- **Preview** pads on the unit with a playhead that follows what the unit plays. Pads
  hit on the unit are selected in the app.
- **Resample** a pad over USB audio. The unit plays it and SparkyMK2 records the result,
  so the WAV sounds the way the pad does, with pitch, stretch, envelope and effects.
- **Export** a pad's sample, or every sample in the project, as WAV files, to the SD card
  or the computer. Restore puts a project export back on the same pads with all their
  settings, gaps included.

### Patterns

![The Patterns tab: pattern slots, note lanes for each pad, and the export buttons](docs/screenshots/patterns.png)

- **See every pattern** in the project: its length, tempo and notes, pad by pad.
- **Edit patterns, or make new ones.** The step grid is for beats, the piano roll for
  moving, stretching and selecting notes freely. Set bars, time signature, snap and the
  velocity of new notes. You get undo and redo, and **F** fills the window.
- **Play patterns on the unit** over USB MIDI while you edit. Stop cuts off samples that
  are still ringing.
- **Piano roll by pitch.** Put one pad's sample on a keyboard and write melodies and chords
  with it, kept to a scale if you like. Mono, Legato and Poly voices follow the pad's
  setting. The SP-404MKII can't play pitches sent over USB, so SparkyMK2 plays pitched
  notes on the computer while you edit. The saved pattern plays on the unit as written.
- **Save** to the unit. SparkyMK2 writes the pattern file, then briefly switches the unit
  to another project and back so it loads. Edits you made on the unit and didn't save are
  kept.
- **Pattern chains**, which the official app doesn't have. Put up to 16 patterns in order,
  with repeats, play the chain, and save it to one of the project's 16 chains. Chains can
  be deleted too.
- **Export** a pattern as a MIDI file (byte-identical to the official app's), as a Bounce
  (one WAV of the whole pattern) or as MULTIPAD (a WAV per pad). The unit renders the WAVs
  itself, in real time.

### Bank library

A bank library is a shelf of whole banks kept on the computer, ready to drop into any
project.

- **Save a bank** from Samples → Import & export → **Bank X to library…**. That copies its
  samples, pad settings, chop points, tempo, volume and 16 patterns to
  `~/Documents/SparkyMK2/Banks`.
- **Load** a saved bank into any bank of the current project from the **Library** tab.
  The target bank is cleared first and replaced completely. A pattern's notes move with
  the bank. Notes that played other banks' pads are left out, since their sounds aren't in
  the saved bank, and the Library shows how many there are before you load.
- **Share** a bank as one **.zip** file with Export as .zip…. Whoever gets it adds it with
  Import .zip… and loads it like their own. Inside is a plain folder of WAV files, so
  people without SparkyMK2 can still use the sounds.

### Screens

![The Screens editor: the six images down the left, the drawing canvas, and image loading options](docs/screenshots/screens-editor.png)

- **Edit a project's startup animation and screen saver.** Convert any image to the
  unit's 128 × 64 black-and-white screen, panning and zooming to crop it, or draw pixel
  by pixel. Preview the animation before writing it.
- **Keep frames and sets of six in a screen library**, a folder of PNGs on the computer.
  Apply them to many projects at once without switching the unit's project.
- **Share a frame** as a line of text to paste in a chat, or a set as its PNG file.

![The Screens library: saved sets and frames, with the selected set's frames and actions](docs/screenshots/screens-library.png)

### Files

![The Files tab: browsing a folder of loops on the SD card](docs/screenshots/files.png)

- **Browse both of the unit's filesystems** over USB: its own storage (projects, samples,
  the factory library) and the SD card (`IMPORT`, `EXPORT`, `BKUP`). Copy files and
  folders either way at about 2 MB/s, rename, delete, and make folders.
- **Drop sounds into the card's `IMPORT` folder**, where the SP-404MKII's own IMPORT
  browser finds them, without taking the card out.
- **Audition anything** on the unit from the computer, stepping through a folder with
  the arrow keys.

### Projects, settings and sound

![The Settings tab: project name and tempo, Clear project, Back up and restore, and bank settings](docs/screenshots/settings.png)

- **Select and rename projects.** Set the project and bank tempos, bank volumes and
  protection.
- **Back up** a whole project to the computer, the same files the official app exports,
  and **restore** a backup into the current project.
- **Clear** a project, or one bank of it: samples, patterns, screen images, settings.
- **Choose the computer's audio output** for previews, and turn on **Monitor** in the
  top bar to hear the SP-404MKII through the computer over USB.
- **Diagnostic log**, turned on in Settings. It writes a file to attach to a bug report.
- **Change the app's colours** with a theme file, or follow the desktop theme on
  Omarchy (see [docs/themes.md](docs/themes.md)).

## Install

Download the latest release from the
[Releases page](https://github.com/TuscanPL/SparkyMK2/releases):

| System | Download | Install |
|---|---|---|
| Debian, Ubuntu, Mint | `sparkymk2_X.Y.Z_amd64.deb` | `sudo apt install ./sparkymk2_*_amd64.deb` |
| Fedora | `sparkymk2-X.Y.Z-1.x86_64.rpm` | `sudo dnf install ./sparkymk2-*.x86_64.rpm` |
| Arch, CachyOS, Manjaro | from the AUR | `yay -S sparkymk2` or `paru -S sparkymk2` |
| Other Linux distributions | `sparkymk2_X.Y.Z_amd64.AppImage` | `chmod +x sparkymk2_*.AppImage`, then run it |
| Raspberry Pi 4/5, other 64-bit ARM Linux | `_arm64.deb`, `.aarch64.rpm` or `_aarch64.AppImage` | as above; needs a 64-bit OS |
| Windows 10 or 11 | `sparkymk2_X.Y.Z_x64-setup.exe` | run it; Windows warns first, as the installer isn't signed |
| macOS, Apple Silicon | `sparkymk2_X.Y.Z_aarch64.dmg` | drag the app to Applications, then see [macOS](#macos) |

### Linux

The .deb, .rpm and AUR packages let the logged-in user open the SP-404MKII straight away.
With the AppImage or a source build, give yourself access to the serial port once. Either
install the udev rule and replug the sampler:

```bash
sudo install -Dm644 packaging/linux/70-sp404mkii.rules /etc/udev/rules.d/70-sp404mkii.rules
```

or join the serial port group, then log out and back in:

```bash
sudo usermod -aG uucp "$USER"      # Arch-based distributions
sudo usermod -aG dialout "$USER"   # Debian, Ubuntu, Fedora
```

The sampler shows up as `/dev/ttyACM*` (kernel driver `cdc_acm`).

### Windows

No driver or setup is needed. The sampler appears as a COM port, and SparkyMK2 finds it.

### macOS

The build is for Apple Silicon only; on an Intel Mac, build from source. No driver is
needed: the sampler appears as `/dev/cu.usbmodem…`.

The app isn't signed (there's no Apple Developer account behind this project), so macOS
says it "is damaged and can't be opened". It isn't damaged; that's what Gatekeeper says
about anything unsigned from the internet. Open it once with **right-click → Open →
Open**, or clear the quarantine flag:

```bash
xattr -dr com.apple.quarantine /Applications/sparkymk2.app
```

## Getting started

1. Connect the SP-404MKII by USB and start SparkyMK2. Only one program can talk to the
   unit at a time, so quit Roland's app first.
2. Pick the sampler on the connect screen. The app opens on the project the unit is on.
   The project menu in the top bar switches projects.
3. Changes go to the unit as you make them. Saving a pattern, a chain or a bank briefly
   switches the unit to another project and back, and playback stops while it does.
4. Back up before big changes: Settings → **Back up** copies the whole project to the
   computer.

When you disconnect or quit, SparkyMK2 takes the unit off its remote screen.

## The command-line tool

`sp404` does the device work from a terminal. It covers status, pads and parameters,
import and export, patterns, the current project's screens, backups, Init and the file
browser. It also has offline tools: read a project backup (`PADCONF.BIN`, pattern files,
SMP samples) without the unit, convert audio to SMP, and detect tempo and key in audio
files.

```bash
sp404 status                              # current project, tempo, free space
sp404 pads                                # pads that hold samples
sp404 pad B1                              # every parameter of pad B1
sp404 set B1 level 100                    # change one (`sp404 params` lists them)

sp404 import J16 loop.flac --detect-bpm   # import audio onto a pad, detect its tempo
sp404 sample-to-wav B1 bass.wav           # save a pad's sample
sp404 analyze-pad B1 --set-bpm            # detect tempo and key, store the BPM

sp404 export-project 6 ./backup           # back up project 6
sp404 export-pattern A1 beat.mid          # pattern → MIDI file
sp404 bounce-pattern A1 beat.wav          # pattern → WAV, rendered by the unit
sp404 ls SD:IMPORT                        # list a folder on the SD card
```

Run `sp404 --help` for every command and `sp404 <command> --help` for details. Add `-v`
or `-vv` to log the protocol traffic.

`init-project` and `restore-project` erase a project, so both refuse to run without
`--yes`. Both select the target project first, because the unit always applies Init to
the current project. Back up with `export-project` before using them.

The bank library, the screen library and share codes are in the app only.

## Building from source

You need Rust 1.85 or newer ([rustup](https://rustup.rs)). On Linux, also libudev and
pkg-config:

```bash
sudo pacman -S --needed systemd-libs pkgconf            # Arch, CachyOS, Manjaro
sudo apt install libudev-dev pkg-config                 # Debian, Ubuntu
sudo dnf install systemd-devel pkgconf-pkg-config       # Fedora
```

The command-line tool:

```bash
git clone https://github.com/TuscanPL/SparkyMK2.git
cd SparkyMK2
cargo build --release        # → target/release/sp404
```

The desktop app in `app/` is [Tauri](https://tauri.app) with a Vue frontend. It also needs
Node.js 20.19 or newer, and on Linux WebKitGTK 4.1:

```bash
sudo pacman -S --needed webkit2gtk-4.1        # Arch, CachyOS, Manjaro
sudo apt install libwebkit2gtk-4.1-dev        # Debian, Ubuntu
sudo dnf install webkit2gtk4.1-devel          # Fedora
```

```bash
cd app
npm install
npm run tauri dev      # run with live reload
npm run tauri build    # release binary and packages
```

If a step still reports a missing library, see Tauri's
[Linux prerequisites](https://tauri.app/start/prerequisites/#linux).

On Arch-based distributions, `packaging/arch/update.sh` builds a package from your
checkout and installs it with pacman, with a launcher entry and icon. Run it again after
pulling to update. Each commit installs as an upgrade.

### Project layout

```
crates/sp404-proto     the protocol, without I/O: framing, file API, parameters, pads
crates/sp404-formats   SMP samples, PADCONF.BIN, patterns and chains, MIDI, audio import
crates/sp404-device    the USB serial connection (0582:02E7)
crates/sp404-dsp       tempo and key detection
crates/sp404-cli       the `sp404` command-line tool
app/                   the desktop app: Vue in app/src, the Tauri backend in app/src-tauri
packaging/             Arch and AUR packages, launcher entry, udev rule, Omarchy theme
docs/re/               the protocol and file-format specification
docs/parity.md         feature checklist against the official app
docs/themes.md         custom colours and the Omarchy theme
tools/                 capture and analysis scripts used for reverse engineering
```

Releases are made with `scripts/release.sh`; see [docs/releasing.md](docs/releasing.md).

## How it was made

The protocol was reverse-engineered by recording the USB traffic between the official app
and the unit, and by studying the app's behaviour. Everything learned is written up as a
specification in [docs/re/](docs/re/), and the Rust code is written from that
specification. Where the official app couldn't show the way, for patterns written by
another program, chains and pitched notes, the unit itself was tested and the results
written down there too.

The project follows a clean-room process: no Roland code, firmware or assets are
included. Please read [docs/clean-room.md](docs/clean-room.md) before contributing.

**It is a vibe coded project.** An AI assistant wrote most of the code from those
specifications, and the results were tried on a real SP-404MKII. `docs/re/` records what
the hardware actually answered.

The specifications are the part worth keeping. If you'd rather not run code written that
way, [docs/re/](docs/re/) describes the transport, the commands, the parameters and the
file formats in enough detail to write your own client by hand. Reading it and
reimplementing it yourself is a perfectly good use of this repository.

## Roadmap

- **Closing the last gaps with the official app:**
  - the chop helpers (Auto Assign, Create Chop Points, Snap to Grid);
  - Emphasis;
  - the Info Mode views;
  - importing a MIDI file or pattern file as a pattern (the file format work is done, the
    app doesn't offer it yet);
  - dragging pads out to the file manager;
  - the official app's own display settings.
- **Protocol gaps:** partial project imports (one bank of samples or patterns), the
  message carrying the BPM detect range, and the firmware check.
- **A plugin build** (VST3/CLAP/LV2), later.

## A note on SP Architect

SP Architect is a closed-source librarian for a whole range of Roland samplers: the
SP-303, SP-404, SP-404SX/A, SP-404MKII and SP-555. Its About screen credits SparkyMK2 for
"documentation only, no code used". Its SP-404MKII USB link, though, is a translation of
SparkyMK2's own source code. Its list of file operations matches ours name for name and
in the same order, and it uses a dozen other names that exist only in our code, never in
our documentation.

SparkyMK2 is GPL-3.0, so a program built on its code has to share its source too. We're
glad our work helps other SP owners, and we'd be just as glad to see SP Architect open
its source, or rewrite that part from the specification in [docs/re/](docs/re/), which
is free for anyone to use.

## Credits

- The Faceplate app icon is original SP-404-inspired artwork by
  [diamond-one](https://github.com/diamond-one), under the project's GPL-3.0-or-later
  license. Its sources are in [app/src-tauri/icons/](app/src-tauri/icons/README.md).
- Resampling a pad as it sounds was spl33t's idea
  ([#11](https://github.com/TuscanPL/SparkyMK2/pull/11)).
- The Windows serial port handling follows notes from Jeremy in
  [#13](https://github.com/TuscanPL/SparkyMK2/issues/13).
- Thanks to everyone who tested on their own unit and reported what they found,
  especially on Windows and macOS.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
