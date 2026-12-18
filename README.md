<p align="center">
  <img src="macos/AppIcon.svg" width="128" alt="Lumen Home icon">
</p>

<h1 align="center">Lumen Home</h1>

<p align="center">
  A fast native desktop app for controlling a Xiaomi / MIoT smart bulb over your local network.
  It's built with <a href="https://www.gpui.rs">GPUI</a>.
</p>

---

Lumen Home talks to the bulb directly over the **miIO protocol** (UDP port 54321) with the device's
token. It makes no cloud calls and needs no account. You can switch the bulb on and off, set
brightness, colour temperature and colour, and pick quick scenes. It's tested with the Xiaomi
Smart LED Bulb (White and Colour, `xiaomi.light.bulb`).

## Features

- **Device list**: a card showing the bulb's live status, with a quick power toggle and room filters.
- **Bulb screen**
  - A large brightness slider. The background takes on the bulb's current colour.
  - **White** mode: colour temperature from 1700 to 6500 K, plus scenes (Read, Relax, Focus, Night).
  - **Colour** mode: hue and saturation sliders, plus preset colours.
- **Live state**: the app checks the bulb every 8 seconds, so changes made from your phone show up.
- **Me tab**: connection status, IP address, device ID and the config file location.

Light rhythms and schedules aren't implemented yet.

## Requirements

- macOS (the only platform tested so far)
- Rust **nightly**: GPUI 0.3 uses standard library features that aren't stable yet.
  `rust-toolchain.toml` selects nightly automatically. Run `rustup update nightly` if your nightly is old.
- The bulb already set up on the same network as your Mac (pair it once with the Xiaomi Home app)
- The bulb's 32-character hex **token**

You don't need Xcode's Metal toolchain. GPUI is built with `runtime_shaders`, so it compiles its
shaders when the app starts.

## Setup

### 1. Get the bulb's token

Tokens are unique to each device. One way to get yours is
[Xiaomi-cloud-tokens-extractor](https://github.com/PiotrMachowski/Xiaomi-cloud-tokens-extractor).
Sign in with your Xiaomi account and it lists each device's IP address and token.

### 2. Configure

Create `~/.config/lumen-home/bulb.json`:

```json
{
  "name": "Bedroom Bulb",
  "ip": "192.168.1.50",
  "token": "0123456789abcdef0123456789abcdef"
}
```

```bash
chmod 600 ~/.config/lumen-home/bulb.json
```

- `ip` is optional. Leave it out and the app sends a broadcast on your network and uses the first
  miIO device that answers.
- The environment variables `LUMEN_BULB_IP` and `LUMEN_BULB_TOKEN` override the file.

The token never goes in this repository. `bulb.json` is also listed in `.gitignore`.

### 3. Check the connection

```bash
cargo run --release -- --probe
```

This prints the bulb's current state (power, brightness, colour temperature, colour) without
changing anything.

## Running

Build a proper macOS app with its icon:

```bash
./scripts/bundle.sh && open target/LumenHome.app
```

Or run the binary directly while developing:

```bash
cargo run --release
```

### macOS Local Network permission

The first time `LumenHome.app` runs, macOS asks whether it may find devices on your local network.
Allow it. If the bulb shows **Offline** with a "Broken pipe" error, enable Lumen Home under
**System Settings → Privacy & Security → Local Network**.

Running the binary from a terminal uses the terminal's permission instead.

## Developer options

| Option | What it does |
|---|---|
| `--probe` | Prints the bulb's state and exits (read-only) |
| `--probe-write` | Also writes the current brightness back unchanged, to check the bulb accepts commands |
| `LUMEN_SCREEN=detail\|colour\|me` | Opens the app directly on that screen |

## How it works

```
src/
├── main.rs     window setup and the --probe commands
├── ui.rs       GPUI views: device list, bulb screen, Me tab
├── bulb.rs     config, the background bulb worker, MIoT properties
├── miio.rs     miIO client: handshake, AES-128-CBC, MD5 checksums, discovery
└── assets.rs   icons embedded as SVG
macos/          Info.plist and the app icon (AppIcon.svg → AppIcon.icns)
scripts/        bundle.sh and render-icon.swift
vendor/         patched gpui-macros (see below)
```

**Performance**
- The UI never waits on the network. All bulb traffic goes through one background thread, and the
  UI updates its own state straight away.
- **Merged updates.** Before each round trip the worker clears its queue and keeps only the newest
  value of each property. A fast slider drag therefore sends one `set_properties` per round trip
  instead of one per mouse movement.
- While you're dragging, and for a moment afterwards, polled state is ignored so the slider doesn't
  jump back.
- Release builds use thin LTO and a single codegen unit.

**MIoT properties used** (service 2, the light):

| Property | Meaning | Range |
|---|---|---|
| 1 | power | `true` / `false` |
| 2 | brightness | 1–100 % |
| 3 | colour temperature | 1700–6500 K |
| 4 | colour | `0xRRGGBB` |

### Vendored `gpui-macros`

`vendor/gpui-macros` is `gpui-macros` 0.3.0 with one line changed: `str::trim_prefix` becomes
`strip_prefix`, so it also builds on nightlies where that method isn't available. It's wired in
through `[patch.crates-io]` in `Cargo.toml`. You can remove it once your toolchain doesn't need it.

### Regenerating the icon

Edit `macos/AppIcon.svg`. `scripts/bundle.sh` re-renders `AppIcon.icns` when the SVG is newer.
To render it by hand:

```bash
swift scripts/render-icon.swift macos/AppIcon.svg /tmp/AppIcon.iconset
iconutil -c icns /tmp/AppIcon.iconset -o macos/AppIcon.icns
```

## Licence

MIT, see [LICENSE](LICENSE). `vendor/gpui-macros` keeps its own Apache-2.0 licence.

## Disclaimer

This is an independent project. It is not affiliated with, endorsed by or sponsored by Xiaomi.
"Xiaomi" and "Mi" are trademarks of their owners. They're used here only to say which devices
the app works with.
