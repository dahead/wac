<div align="center">

# wac

**The classic Winamp 2 experience, rebuilt in Rust for Linux (Wayland), Windows and macOS.**

Real `.wsz` skins · AVS and MilkDrop built in · gapless playback

[Download](https://github.com/dahead/wac/releases/latest) · [Skins](https://skins.webamp.org/) · [License](#license)

<img src="docs/screenshot.png" alt="wac main window, equalizer and playlist in the bundled cyber skin" width="315">

</div>

## Highlights

- **Every classic skin works.** wac loads the original Winamp 2.x `.wsz` files, including oddly
  packed ones. Tens of thousands are on the [Winamp Skin Museum](https://skins.webamp.org/).
- **AVS and MilkDrop included.** Both visualizers are rebuilt from scratch and open in their own
  window. MilkDrop 2 shader presets run on the GPU.
- **Native on Wayland.** Works on tiling compositors like Hyprland, with media keys through MPRIS
  (`playerctl`, waybar and desktop applets work too).
- **Clean output path.** Pick the sound card directly, play at its native bit depth and, if you
  like, at each track's own sample rate without resampling. Dither and a clip guard are on by
  default.
- **Gapless playback, crossfade and ReplayGain**, plus built-in DSP effects such as reverb,
  compressor and vocal remover.
- **Plays** MP3, FLAC, Ogg Vorbis, Opus, AAC/ALAC (MP4), WAV and AIFF.
- **Tray icon** on Linux and Windows, single-instance mode, and the complete session (playlist,
  position in the track, windows, settings) restored on the next launch.

## Install

### Windows

1. Download `wac-<version>-x86_64-windows.zip` from the
   [latest release](https://github.com/dahead/wac/releases/latest).
2. Unzip it anywhere and start `wac.exe`.

No installer, nothing written outside the folder except your settings in `%APPDATA%\wac`.

### Linux

Download `wac-<version>-x86_64-linux.zip` from the
[latest release](https://github.com/dahead/wac/releases/latest), unzip it and run `./wac`.

### Build from source

You need stable Rust (1.95 or newer), CMake and a C compiler; on Linux also `pkg-config` and the
ALSA headers:

| Distribution    | Packages                                                           |
|-----------------|--------------------------------------------------------------------|
| Arch            | `sudo pacman -S pkgconf alsa-lib cmake gcc`                        |
| Debian / Ubuntu | `sudo apt install pkg-config libasound2-dev cmake build-essential` |
| Fedora          | `sudo dnf install pkgconf-pkg-config alsa-lib-devel cmake gcc`     |

```sh
git clone https://github.com/dahead/wac
cd wac
make build
make install       # into ~/.local; system-wide: sudo PREFIX=/usr/local make install
```

`make install` adds the binary, a desktop launcher, two default skins and the visualizer plugins.
`make uninstall` removes them again and keeps your settings. On macOS use `gmake` (GNU make 3.82
or newer, `brew install make`).

## Usage

```sh
wac                              # start with the last session
wac ~/Downloads/skin.wsz         # start with a specific skin
wac --play album/ --play x.flac  # queue folders and files and start playing
```

Opening files while wac is already running hands them to the running player.

### Keyboard shortcuts

| Key                         | Action                                               |
|-----------------------------|------------------------------------------------------|
| `Z` `X` `C` `V` `B`         | Previous, play, pause, stop, next                    |
| `Space`                     | Play / pause                                         |
| `↑` `↓`                     | Volume                                               |
| `←` `→`                     | Seek 5 seconds (`,` `.` seek 1 second)               |
| `R`                         | Repeat                                               |
| `J`                         | Jump to a track by typing part of its name           |
| `K`                         | Open the visualizer window                           |
| `S`                         | Next skin                                            |
| `Ctrl`+`D`                  | Double size                                          |

In the visualizer window:

| Key                         | Action                                               |
|-----------------------------|------------------------------------------------------|
| `←` `→`                     | Previous / next preset                               |
| `R` / `Space`               | Random preset                                        |
| `Tab`                       | Preset picker                                        |
| Double-click                | Fullscreen                                           |
| `Esc`                       | Leave fullscreen, then close                         |

## Skins

Put `.wsz` files into your skins folder and press `S` to cycle through them, no restart needed.
The skins folder is `skins/` next to the program in the release archives and
`~/.local/share/wac/skins` after `make install`.

## Visualizers

Press `K` to open the visualizer window. The settings panel (click the logo in the bottom-right
corner of the main window) switches between AVS and MilkDrop.

A starter set of presets is included. The roughly 550 classic MilkDrop presets are downloaded
separately because of their authors' copyright:

| Where                 | Command                                                          |
|-----------------------|------------------------------------------------------------------|
| Linux / macOS archive | `./fetch-presets.sh`                                             |
| Windows archive       | `powershell -ExecutionPolicy Bypass -File fetch-presets.ps1`     |
| Source checkout       | `make fetch-presets`                                             |

Add `--cream` (Windows: `-Cream`, make: `CREAM=1`) for about 9,700 more community presets.

## Tiling window managers

wac's windows float. Only the resizable playlist gets tiled on compositors like Hyprland; to float
it as well, add a window rule:

```ini
windowrulev2 = float, title:^(wac.*)$
```

## Where things are stored

| Platform | Folder                                 |
|----------|----------------------------------------|
| Linux    | `~/.config/wac/`                       |
| Windows  | `%APPDATA%\wac\`                       |
| macOS    | `~/Library/Application Support/wac/`   |

```
wac/
├── config.toml           settings and the last session
├── eq_presets/           per-track equalizer presets
├── plugins/              extra DSP plugins (.so / .dll)
└── vis/
    ├── avs/presets/      .avs presets
    └── milkdrop/
        ├── presets/      .milk presets
        └── textures/     preset textures
```

## License

MIT. The binaries contain libopus (BSD-3-Clause).

wac is an independent project and not affiliated with Winamp or its rights holders.
