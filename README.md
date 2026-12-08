# Vice Deck DX-6 — Custom Car Radio, Live Internet FM & MP3 Mod for GTA VI

A standalone, self-contained native mod DLL (`gta6_radio.dll`) for **GTA VI** (`larp` / `VIctory` on Windows & Wine/Proton). Zero external players, zero background scripts, zero dependencies — just drop into `mods\` and drive.

## Features

- **Double-DIN Car Stereo Faceplate UI**: Non-activating, double-buffered dashboard car stereo overlay with a real-time **16-band spectrum analyzer**, **rotary volume knob**, **scrolling marquee track display**, **progress scrubber**, and tactile transport buttons (`|<<`, `PLAY / PAUSE`, `>>|`, `SRC`, `SHUF`, `GATE`, `VOL-`, `VOL+`, `+ADD`).
- **3 Seamless Source Modes (`Tab` / `LB` / `RB`)**:
  1. **`USB MP3`** — Plays bundled + custom `.mp3`, `.wav`, `.ogg`, `.flac`, `.m4a`, and `.aac` tracks from `mods/gta6_radio/mp3/` with track selector, shuffle, auto-advance, and live elapsed/duration scrubber.
  2. **`WEB FM`** — Streams live internet radio stations from `mods/gta6_radio/stations.conf` (ships with **Power 106 LA Live**, **Vice City Synthwave**, **Groove Salad Chill**, **Beat Blender**, and **Lush Vice Lounge**) with live ICY `Now Playing` song titles.
  3. **`VICE FM`** — Switches cleanly back to GTA VI's **standard built-in Vice City radio**, unmuting game radio and letting you tune directly between every standard Vice City channel (or `RADIO OFF`) right from the car stereo faceplate.
- **Smart Car / Earbuds Gate & Built-In Radio Auto-Mute**:
  - Automatically pauses/mutes custom audio when stepping out of a vehicle without earbuds and resumes when entering a car or turning earbuds on (`GATE:CAR`).
  - Toggle `GATE:ON` anytime in the menu if you want to keep listening on foot.
  - Automatically mutes GTA VI's built-in car/earbuds radio while custom MP3 or Web FM is playing, leaving street/ambient radios and all game SFX untouched.
- **Two Easy Ways to Add Your Own Tracks**:
  1. **Drop files into `mods/gta6_radio/mp3/`** — The mod watches the folder live while you play and auto-loads new tracks within seconds (no restart needed!).
  2. **In-game `[+ADD]` button** — Opens a native multi-file picker right from the car radio menu, copies your chosen tracks straight into `mods/gta6_radio/mp3/`, and starts playing them immediately.
- **Multi-Mod Coexistence**: Uses a chain-safe `StartFrame` hook and coexistence-safe controller hold so it runs cleanly alongside `gta6_realestate.dll`, trainers, and other `larp` mods.

---

## Installation

1. Extract the release zip into your **`larp`** (or **`VIctory`**) root folder so you have:
   ```text
   <larp-root>/
   └── mods/
       ├── gta6_radio.dll
       └── gta6_radio/
           ├── stations.conf
           └── mp3/
               ├── Clipse, Pusha T, Malice & Stove God Cooks - FICO.mp3
               ├── Fenix Flexin & Purps On The Beat - RUBBERZ.mp3
               ├── G-Unit - Stunt 101.mp3
               ├── Giorgio Moroder - Scarface Intro Theme.mp3
               ├── Ludacris - Justin Credible Freestyle EP 233.mp3
               ├── Mobb Deep & Nas - It's Mine.mp3
               ├── Paul Engemann - Push It to the Limit (Scarface).mp3
               └── Toby Fox - MEGALOVANIA.mp3
   ```
2. Launch GTA VI as normal (set `LARP_TRAINER=1` if you want D-Pad/A/B controller navigation held from the game while the car radio menu is open).

---

## Controls

### Car Radio Faceplate Menu
| Action | Controller (`LARP_TRAINER=1`) | Keyboard |
|---|---|---|
| **Open / Close Car Radio** | **`LB + D-Pad Down`** | **`[`** or **`F10`** |
| **Switch Band (`USB MP3` ↔ `WEB FM` ↔ `VICE FM`)** | **`LB` / `RB`** | **`Tab`** |
| **Move Between Controls & Track/Station List** | **`D-Pad Up` / `Down`** | **`Up` / `Down`** |
| **Cycle Control Buttons / Page List** | **`D-Pad Left` / `Right`** | **`Left` / `Right`** |
| **Activate Button / Play Selected Track or Station** | **`A`** *(Cross)* | **`Enter`** / **`Space`** |
| **Close Menu** | **`B`** *(Circle)* | **`Backspace`** / **`Esc`** / **`[`** |

### Quick Driving Hotkeys (Work With Menu Closed — Shows Mini Toast)
| Key | Action |
|---|---|
| **`F6`** | Previous Track / Previous Station |
| **`F7`** | Play / Pause |
| **`F8`** | Next Track / Next Station |
| **`\`** | Switch Source Band (`USB MP3` → `WEB FM` → `VICE FM`) |
| **`Page Down` / `Page Up`** | Volume Down / Volume Up |

---

## Adding Custom Live Radio Stations

Edit `mods/gta6_radio/stations.conf` using one station per line:

```text
Frequency | Station Name | Genre | Stream URL
105.9 FM|Power 106 LA (Live)|Hip-Hop / West Coast|https://playerservices.streamtheworld.com/api/livestream-redirect/KPWR.mp3
```

Save the file and select **Reload stations.conf** in the `WEB FM` tab — no game restart needed.

---

## Building from Source

```bash
cargo xwin build --release --target x86_64-pc-windows-msvc
```

Output: `target/x86_64-pc-windows-msvc/release/gta6_radio.dll`
