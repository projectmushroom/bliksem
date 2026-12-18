<p align="center">
  <img src="docs/logo.png" alt="BLIKSEM" width="360">
</p>

<p align="center"><b>DI.fm techno radio on an amber CRT. A full-screen visualizer for whatever you play.</b><br>
One app for Mac and Linux, in Rust.</p>

<p align="center"><a href="https://github.com/projectmushroom/bliksem/releases/latest">Download BLIKSEM</a> · <a href="#install">Install</a> · <a href="#visualizer-only">Visualize desktop audio</a> · <a href="#updates">Updates</a></p>

![Oscilloscope and spectrum on Deep Tech](docs/scope-spectrum.jpg)

The radio screen is a grid of characters in the IBM VGA ROM font, painted into a framebuffer and pushed through a CRT
shader: curved glass, phosphor glow, scanlines, vignette. One colour only, like a real amber tube, so everything is the
same phosphor at a different brightness. Album art gets pixelated and turned amber too. All the copy lives in
`src/copy.rs`, so tune the swearing there.

[Visualize desktop audio](#visualizer-only) from a browser, music player or live set on Linux or macOS 14.2 and later. No account needed.
Visuals start in amber. Press **M** for [colour](#colour-and-movement), **0** to restore amber, **G** for [Flux](#flux), **P** for Potato mode or **U** to [check for updates](#updates).
The source build adds [four stage scenes and Shuffle](#stage-scenes-and-shuffle). Press **X** to let the music run the set.

Radio playback needs a DI.fm premium listen key. DI allows one stream per key and the newest connection wins, so another device on
your key will kick this one. BLIKSEM reconnects once, then tells you, rather than starting a fight it can't win.

| | |
|---|---|
| ![Vectorscope, listening habits and VU meters](docs/vectorscope-habits-vu.jpg) | ![Last tracks and waveform](docs/tracks-waveform.jpg) |

![Full-width spectrum](docs/spectrum.jpg)

## Install

**New in [0.7.0](https://github.com/projectmushroom/bliksem/releases/tag/v0.7.0)** — Subphase reacts to the radio or your desktop audio. Run Flux for a continuous fluid simulation, put the visuals behind the skyline in Night Drive, or switch on Potato mode for a lighter load. Everything starts in amber.

| Platform | Get BLIKSEM 0.7.0 |
|---|---|
| Mac, Apple Silicon and Intel | [Universal DMG](https://github.com/projectmushroom/bliksem/releases/download/v0.7.0/BLIKSEM-0.7.0.dmg) |
| Linux, x86_64 and aarch64 | [Player and Omarchy plugin archive](https://github.com/projectmushroom/bliksem/releases/download/v0.7.0/BLIKSEM-0.7.0-omarchy.tar.gz) |
| Omarchy bar | [Install the plugin](#omarchy-bar-plugin) |

**Upgrading from 0.6.0?** Quit the old player first. On Mac, replace the app in Applications. On Omarchy,
run `omarchy plugin update projectmushroom.bliksem`. For a standalone Linux copy, replace the executable.
Your saved key and library stay in place. From 0.7.0, both platforms can [update directly from GitHub](#updates).

### Mac

Download the DMG and drag BLIKSEM.app into Applications before opening it. The app is ad-hoc signed.
If macOS blocks it, verify the download came from this project before allowing it in System Settings → Privacy & Security.
First radio launch imports the old Swift app's key, favourites, likes and habits.

To visualize music already playing on macOS 14.2 or later, run

```sh
open -n /Applications/BLIKSEM.app --args --system
```

For terminal commands, use `/Applications/BLIKSEM.app/Contents/MacOS/Bliksem` in place of `bliksem`.

From source, run `packaging/mac/try-visuals.command` with rustup and Xcode Command Line Tools installed.
Choose **1** for the silent Night Drive demo or **2** for system audio. The script builds
`target/BLIKSEM.app` for Intel and Apple Silicon. Copy the app into Applications to keep it.

### Omarchy bar plugin

```sh
omarchy plugin add https://github.com/projectmushroom/omarchy-bliksem.git --enable
```

That puts a bolt on your bar. Click it, paste your listen key with `Ctrl+V`, press `Enter`, done.
The plugin includes x86_64 and aarch64 players and needs no root or Rust.
If `bliksem` isn't on your `PATH`, use `~/.config/omarchy/plugins/projectmushroom.bliksem/bin/bliksem`.

The [in-app updater](#updates) updates the player. Run `omarchy plugin update projectmushroom.bliksem` to
update the entire plugin, including the bar widget and launcher. Remove it with `omarchy plugin remove projectmushroom.bliksem`.
To install the plugin from this checkout, run `packaging/omarchy/install.sh`.

### Standalone Linux

The Linux archive includes the player for both architectures. To run it without the bar plugin, use these commands
from the folder containing the download. This installs a separate copy under your home directory.

```sh
mkdir -p "$HOME/.local/bin" &&
  player=$(mktemp "$HOME/.local/bin/bliksem-subphase.XXXXXXXX") &&
  tar -xOzf BLIKSEM-0.7.0-omarchy.tar.gz "./bin/$(uname -m)/bliksem" > "$player" &&
  chmod 755 "$player" &&
  mv "$player" "$HOME/.local/bin/bliksem-subphase" &&
  "$HOME/.local/bin/bliksem-subphase" --system --flux
```

System audio needs `pactl` and `parec` with PulseAudio or PipeWire’s PulseAudio service.
Use `bliksem-subphase` anywhere the examples say `bliksem`.

To build the same player from source, install Rust, pkg-config and ALSA development files, then run these commands from the repo root.

```sh
cargo build --release --locked
install -Dm755 target/release/bliksem "$HOME/.local/bin/bliksem-subphase"
~/.local/bin/bliksem-subphase --system --flux
```

For optional app shortcuts, put `~/.local/bin` on your `PATH` and copy `dev/bliksem-*.desktop` into
`~/.local/share/applications/`. **BLIKSEM Flux** and **BLIKSEM Visualizer** run independently.
**BLIKSEM Radio + Visuals** shares the radio lock. Quit an older player with **Ctrl+Q** first.

## Use

| | |
|---|---|
| `Space` | play or stop |
| `V` | visualize BLIKSEM playback or return to the player |
| `S` | visualize system audio or switch between System and Radio |
| `N` | switch between the terminal and Night Drive |
| `↑` `↓` | hop channels |
| `F`, `F11` | fullscreen, `Esc` to leave |
| `Cmd`/`Ctrl` `+` `-` `0` | zoom |
| `Cmd`/`Ctrl` `L` | like this shit |
| `Cmd`/`Ctrl` `F` | find a channel |
| `Cmd`/`Ctrl` `1`-`9` | favourites, then most played |
| `Cmd`/`Ctrl` `Q` | quit |

`Ctrl` on Linux, because `Super` belongs to Hyprland. Everything is clickable too. Closing the window leaves the music
playing, obviously.

**The bottom bay:** VU, waveform, spectrum, oscilloscope, vectorscope, BPM, phase, last tracks, liked, heard and habits. `[<]` `[>]`
swaps a module, `[x]` kills it, and anything you killed waits on the rail above the bay as `[+ NAME]`.

**On the Omarchy bar:** click opens or hides the player, middle click plays or stops, scroll hops channels, right click
likes the track. It opens as a small drawer under the bolt that goes away when you look elsewhere. Click `[ OPENS AS DRAWER ]`
on the player's status bar to make it a window, a window on a workspace of its own, or fullscreen instead.

**From anywhere:** `bliksem toggle`, `next`, `prev`, `like`, `show`, `window`, `status`, `update`, `quit`. It also
speaks MPRIS, so media keys and Omarchy's media widget just work.

## Subphase

| Eclipse in Phosphor (default) | Flux in Bleed (press M) |
|---|---|
| ![Amber beams and glowing arcs around a dark disc](docs/eclipse.png) | ![Two currents of violet and cyan dye flowing through amber](docs/flux.png) |

Choose what drives the visuals in the **Now Playing** header. Keyboard shortcuts work when you’re outside a text field.

- **V Radio** taps the player's own audio, including rewind. Space and the up/down arrows still control playback. There’s no second stream.
- **S System** listens to the selected playback output. Press **O** to cycle through outputs and back to **Auto**, which follows the default. Pinning an output only changes what BLIKSEM monitors. If it disconnects, BLIKSEM waits for it to return.
- Press **S** during visuals to switch feeds. Playback continues, so the system mix includes BLIKSEM if it is playing there. Stop it first if you only want the browser. The new input gets a fresh beat estimate and keeps your scene, colour mode and delay.
- **V**, **Esc** or a click on the scene returns to the radio and releases the monitor. **F** toggles fullscreen. Move the pointer to reveal buttons or press **?** for shortcuts.

### Visualizer only

Start some music, then launch the visualizer. Add `--flux` for the fluid simulation or `--potato` for a lighter load. You can combine them.

| Installation | Launch system visuals |
|---|---|
| Linux player on your PATH | `bliksem --system` |
| Linux side-by-side build | `~/.local/bin/bliksem-subphase --system` |
| Mac | `open -n /Applications/BLIKSEM.app --args --system` |

This launch skips saved radio data, radio playback and the radio control socket. It can run alongside an existing player.
Press **O** to cycle outputs, **?** for shortcuts and **Esc** or **Q** to quit.

On **macOS 14.2 or later**, BLIKSEM creates a private [Core Audio tap](https://developer.apple.com/documentation/coreaudio/capturing-system-audio-with-core-audio-taps) on the selected device. Allow system audio recording when macOS asks. If the app stays silent, check System Settings → Privacy & Security → Screen & System Audio Recording, then reopen it. Protected playback can be silent. The Mac menu bar also has **Radio visuals** and **System audio visuals**.

On **Linux**, both system paths use the [same audio tools](#standalone-linux). Everything mixed into the selected output counts, including notifications. BLIKSEM requests only playback monitors. It never selects a microphone, records audio to disk or changes your routing.

### Stage scenes and Shuffle

The source build adds four scenes to the original five. Try the silent demo below. It opens on Monolith, then plays Canopy, Faultline and Braid on the first three bass returns. Leave out `--seed 9` for a new performance.

```sh
cargo run --release -- --demo --shuffle --scene 6 --seed 9
```

| 6 · Monolith in Phosphor | 7 · Canopy in Phosphor |
|---|---|
| ![Rotating amber slabs above a rippled reflection](docs/monolith.png) | ![Suspended light bars casting intersecting beams through amber haze](docs/canopy.png) |
| Kicks separate a stack of rotating slabs. Light runs down the edges and across the floor. | Suspended light bars tilt in waves. Each kick travels through the banks of beams to their landing spots. |
| **8 · Faultline in Bleed** | **9 · Braid in Unleashed** |
| ![A violet and cyan rift opening between amber ridges](docs/faultline.png) | ![A luminous cable weaving over and under itself in five loops](docs/braid.png) |
| The last 2.5 seconds of sound rise into ridges. Bass lifts the peaks and highs roughen the slopes. | A cable threads through itself in three or five loops. Pulses chase along its winding surface. |

Auto can revisit a scene and keeps the same proportions and speed for the session. Press **X** or click **[X SHUFFLE]** to start a set from the current scene. Shuffle plays all nine scenes once before starting another set. It varies the patterns, geometry and palettes while keeping your colour mode, intensity, delay and Potato setting.

- On a steady beat, Shuffle changes scenes on an estimated downbeat after 32 or 64 kicks. A bass return can bring the change forward after eight kicks. The new scene opens over one beat.
- **R** skips ahead immediately. **1–9** pick a scene and count it as played. Press **A** to hold the scene and pattern, then press it again to resume. **X** switches Shuffle off.
- **G** suspends the set for continuous Flux. Press **G** again to return. The same controls work in Night Drive’s live sky.

Use `bliksem --system --shuffle` for desktop audio or `bliksem --demo --night-drive --shuffle` for the sky. A launch with `--shuffle` picks a random opener unless you specify `--scene 1` through `--scene 9`. Add `--color-mode bleed` to let colour through on the builds and drops. The default stays amber.

### Flux

Press **G** in the visualizer or Night Drive’s live sky. Flux keeps a fluid simulation running for as long as you leave it on. Two dyes travel in the current. Kicks spin up vortices, bass moves the broader wakes and the highs feed fine jets. The current also steers the jets, so an earlier kick can change the path of a later one. Breakdowns leave the field intact. There are no automatic scene cuts or bar resets.

**R** starts a fresh fluid field. **G** returns to the previous scene and **1–9** select a scene directly. **M** and **P** still control colour and Potato mode. Night Drive starts in pure amber.

Try `bliksem --demo --flux` for a silent demo. Add `--night-drive` to put Flux in the sky.
Reproduce the Flux screenshot above with this command.

```sh
bliksem --flux --color-mode bleed --seed 303 --t 7.55 --size 720x450 --scale 1 --snap flux.png
```

Flux simulates the time from the start, so longer captures take longer to render.

### The four-on-the-floor sequence

Every live session starts with a new combination of proportions, speed, beam positions and accents. A 16-step pattern follows four detected kicks. High frequencies light selected sixteenth notes. In Auto, one position and one accent change after four kicks. After sixteen kicks the pattern is rewritten. The beams draw in during a breakdown and the bass return restarts the count. **A** holds the current scene and pattern while the music still drives them. These are estimated bars, so the first kick you catch may be in the middle of the DJ’s phrase.

**P** switches Potato mode on or off in full-window visuals or Night Drive’s live sky. You can also start with `bliksem --system --potato` or `bliksem --demo --night-drive --potato`. It limits the scene to 480 × 300, simplifies the layers and glow, and targets 25 fps in the visualizer or 20 fps on the road. Audio analysis still runs in 10 ms windows. A wgpu graphics backend is required.

### Colour and movement

**Phosphor is the default.** All nine scenes and Flux use the same amber and barrel curve as the terminal.
Kicks, drops, automatic cuts and palette changes keep the screen amber until you opt into colour.

Press **M** once for **Bleed**. As the music builds, colour breaks through and the glass gradually flattens.
A returning kick can briefly fill the screen with colour. Press **M** again for **Unleashed**, a flat,
full-colour image. A third press returns to Phosphor. **0** gets you straight back to amber from either mode.

The full-window visualizer and Night Drive remember their modes separately for this session.
To start in colour, pass `--color-mode bleed` or `--color-mode unleashed` when launching the app.
For example, `bliksem --system --flux --color-mode bleed` starts Flux with reactive colour.
With `--night-drive`, the option applies to the sky. The terminal always stays amber.

| Key | While visuals are showing |
|---|---|
| 1–5 | Pick Eclipse, Slipstream, Acid Bloom, Silk or Reactor |
| 6–9 | Pick Monolith, Canopy, Faultline or Braid |
| ← or → | Step through all nine scenes |
| X | Toggle a shuffled set of performances |
| G | Toggle Flux |
| U | Check for updates in a live session. Press again at the install prompt to restart |
| R | Mix a new scene, skip ahead in Shuffle or restart Flux |
| A | Switch between automatic cuts and holding this scene |
| I | Cycle Drift, Drive and Peak |
| P | Toggle Potato mode |
| M | Cycle Phosphor → Bleed → Unleashed → Phosphor |
| 0 | Return to amber immediately |
| C | Cycle palettes without changing the colour mode |
| [ or ] | Adjust visual delay in 20 ms steps, up to 400 ms |

The default build includes the optional `subphase` Cargo feature. Build with `cargo build --no-default-features` to leave it out.
The bundled crate in `plugins/subphase` renders through the existing wgpu device. The GPU resources and output monitor live only while their views are open. BLIKSEM keeps the look in memory when you return to the radio.

Run `cargo run --release -- --demo --subphase` for the silent demo. The first bass drop arrives about seven seconds in. To check a scene without a window, use
`cargo run --release -- --subphase --scene 3 --snap /tmp/bloom.png --scale 1 --t 7.2`. Snapshots use a fixed seed for repeatability. Try `--seed 303`, `--seed 808` or `--seed 909` (default) at the same time to compare variations. Snapshots use the same `--color-mode` setting as live visuals. Both `phosphor` and `amber` select the default.
With `--shuffle`, snapshots replay the audio cues from the start to select the scene at `--t`.

## Night Drive

![Night Drive with a live amber Subphase sky over the city](docs/night-drive-live.png)

Press `N` or click `[ N NIGHT DRIVE ]` above Now Playing. Each channel has its own skyline.
The road follows the estimated BPM and the lights pulse with the music. Click `[ FREEZE ]` to hold
the scenery while the music and spectrum keep going.

**Night Drive starts in Phosphor.** The entire CRT stays amber through every beat and drop. Press **M** or click **[M PHOSPHOR]** to cycle the sky through Bleed, Unleashed and back to Phosphor. Press **0** to restore amber. Only the sky can take on colour. The terminal bends the sky and city together in every mode.

**B** switches between the live sky and the [original moon](docs/night-drive.png). **C** changes the palette, **1–9** select scenes and **X** toggles Shuffle. **V** expands the show and returns to the road. **N** from a full-window show takes you to Night Drive in the player. System-only launches stay dedicated to desktop audio.

Use `←` and `→` to read what's playing on other channels. Browsing uses DI's on-air data and leaves
your stream and rewind buffer alone. Press `Enter` or click the sign to take the exit. Changing
channels clears rewind as usual. The up and down keys still switch channels immediately.

Press `N` to return to the terminal. Try it without a listen key with `cargo run --release -- --demo --night-drive`.
The demo uses fictional tracks and simulated meters. It's silent. Add `--classic-sky` to start with the original moon.

## Listening controls

| Control | What happens |
|---|---|
| `bliksem volume 65` | Sets player volume from 0 to 100. The VOL buttons move by five. Linux also accepts MPRIS volume changes. |
| `bliksem sleep 45` | Stops playback after 45 minutes. Pick 1–1440 minutes or use 0 to cancel. Click the countdown to cancel. |
| `bliksem alerts tracks` | Shows a liked song playing elsewhere. Click the banner, Mac menu entry or Linux notification action to tune in. |
| `bliksem alerts artists` | Also matches artists from liked songs. The status button cycles through tracks, artists and off. |
| `bliksem rewind 90` | Plays from 90 seconds behind live, up to the available ten minutes. Each click on `[-30s]` moves back another 30 seconds. |
| `bliksem live` | Jumps to the live stream. The stream stays connected throughout replay. |

The rewind buffer lives in RAM and uses about 101 MiB when full at 44.1 kHz. Stopping, changing channels or reopening
the audio output clears it. Click `[BACK]` beside a recent track to replay it from when the player first saw it.
DI metadata refreshes every 15 seconds, so the start can be approximate.

BPM estimates the tempo from recent volume changes. Give it at least five seconds of beats.
PHASE measures stereo correlation from −1 (opposite) through 0 (uncorrelated) to +1 (matching).
A dash means there is too little signal for a reading.

**ListenBrainz** is off by default. Launch the player with `LISTENBRAINZ_TOKEN` set in its environment to opt in.
After four minutes of playback on one track, BLIKSEM submits the artist, title, listen timestamp and player/service names.
Get a token from [ListenBrainz settings](https://listenbrainz.org/settings/). The player logs success or failure.
It skips old history and makes one submission attempt per qualifying listen.

## Take your likes with you

With 0.6 or later on both machines, run these from the first machine. Replace `other-machine` with its SSH hostname.

```sh
bliksem export | ssh other-machine 'bliksem import'
ssh other-machine 'bliksem export' | bliksem import
```

This works while playing or stopped. The JSON includes likes, the latest 5,000 listens and listening time per channel.
Your DI key, ListenBrainz token and settings stay local. Keep exports private because they contain listening history.
Import merges likes by track ID and keeps a separate counter for each device. Repeating a transfer adds no duplicate
time. Removing a like on one device leaves it on the other, so importing from there can bring it back.
Use the export commands to move data between independent installations. Copying a whole state file also copies its device ID.

## Develop

```
cargo test                         # fake DI server, silent output: no key, no sound, no window
cargo run -- --demo                # the window with fake data, never connects
cargo run -- --snap drive.png --night-drive --t 1.65 --scale 1  # render Night Drive
cargo run -- --snap out.png        # render the real screen and shader to a PNG with no window
cargo run -- --snap logo.png --boot 2 --size 560x440   # the boot bolt, as at the top of this page
cargo run -- --text                # the screen as plain text
cargo run -- --bench 10            # frame cost with no screen
dev/e2e-omarchy.sh                 # the full chain on Omarchy with no key and no sound, see the script
dev/test-launcher.sh               # the script the bar runs: right player, notification when it dies
dev/audio-glitches.sh              # counts clicks in a recording of any build
cargo build && dev/test-library.sh # round trip between isolated libraries, add --live for a window
dev/hidden-cpu.sh                  # Omarchy release build, closed drawer, 30 seconds of silent MP3 playback
```

Use plain `cargo test`, not `--release`: release wraps integer overflow and hides the crashes.

## Updates

BLIKSEM checks [GitHub Releases](https://github.com/projectmushroom/bliksem/releases/latest) at launch and every
six hours, including in `--system` mode. It only downloads the player and restarts when you choose to install.
Demos and offline renders skip the checks. A source build can have the same version number as a published release.
The updater only offers a higher stable version.

- **Radio** — Click the version in the bottom bar to check again. When you see `[ INSTALL x.y.z ]`, click it to install and restart. On Mac you can also use the bolt menu.
- **Visuals** — Press **U** to check or show the pending update. While the prompt is visible, press **U** again or click `[U INSTALL AND RESTART]` to confirm.
- **Terminal** — `bliksem --version` prints the installed version. `bliksem --check-update` checks without starting the app. With the radio running, `bliksem status` includes the update state and `bliksem update` installs a known update or starts a check.

| Check without opening a window | Command |
|---|---|
| Linux side-by-side build | `~/.local/bin/bliksem-subphase --check-update` |
| Omarchy plugin | `~/.config/omarchy/plugins/projectmushroom.bliksem/bin/bliksem --check-update` |
| Mac | `/Applications/BLIKSEM.app/Contents/MacOS/Bliksem --check-update` |

Install into a writable folder. Both platforms verify the release asset against GitHub's SHA-256 digest before
unpacking it. If the new executable cannot start, BLIKSEM swaps the old one back. When a file or app is replaced,
the previous version stays beside it in a hidden `.BLIKSEM-backup.*` folder.

- **Linux** uses `/usr/bin/tar` to extract only the native x86_64 or aarch64 player, then checks its architecture and version. In a Git-managed Omarchy plugin, the new player lives alongside the bundled one as `bliksem.updated`. The launcher switches back to the bundled player when the plugin catches up.
- **macOS** needs an installed BLIKSEM.app. The updater verifies the DMG, app signature, bundle ID, version and architecture before swapping the bundle. Builds remain ad-hoc signed.

## Releases

Pull requests and main builds run tests on Mac and both Linux architectures. To build a local universal DMG,
run `packaging/mac/dmg.sh 0.7.0` with the version in Cargo.toml. The script tests the updater against that image.

Pushing a matching `vX.Y.Z` tag runs the same checks, builds the universal DMG and both native Omarchy players,
then publishes the DMG and plugin archive on GitHub. `packaging/mac/release.sh X.Y.Z` creates and pushes that tag.
Set the Actions secret `OMARCHY_PLUGIN_TOKEN` with contents write access to `projectmushroom/omarchy-bliksem`
to publish the plugin repository too. Without it, use the release archive or `dev/publish-plugin.sh` for that step.

The updater expects a stable release tagged `vX.Y.Z` with `BLIKSEM-X.Y.Z.dmg` and `BLIKSEM-X.Y.Z-omarchy.tar.gz`.
For local tests, `BLIKSEM_UPDATE_URL` overrides the discovery endpoint and disables installation.

## When something goes wrong

`bliksem report` prints the log, audio details and player state as Markdown for an agent to read, without the key. Run
`bliksem mark "pop"` the moment something sounds off, so the log shows exactly when. The log is at
`~/.local/state/bliksem.log` on Omarchy and `~/Library/Logs/BLIKSEM.log` on the Mac.
`packaging/omarchy/projectmushroom.bliksem/AGENTS.md` tells an agent on the machine what to do.

`BLIKSEM_DATA=/some/folder` keeps all saved data there, which also stops the Mac import. `--stream URL` plays that URL
instead of asking DI, `--capture out.png` saves what the window was handed every 2 seconds, and `--trace` logs clicks
and shortcuts. Don't run tests against the real stream without thinking: any connection with your key can stop your own
music, and that is a shit way to find a bug.

Saved data is `~/.config/bliksem/state.json` on Linux and `~/Library/Application Support/BLIKSEM/state.json` on the Mac.
It holds your key, so it is only readable by you.

The old Swift app is in git history and the v0.3.0 release.
