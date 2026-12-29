# Street Fighter EX3 for OpenKumite (ALPHA)

Build a standalone [OpenKumite](https://github.com/openkumite/openkumite) pak from your own **PlayStation 2 USA disc
(SLUS-20130)**. The builder runs locally. The pak **is the original game**: it runs the disc's own program, so the
menus, modes, fights, moves, opponents and camera are the original's, not a remake. It needs no BIOS.

This repository contains no game data. Please keep your disc image and the resulting pak private.

## Build and play

You need **OpenKumite 0.13.6 or newer**. With a copy of `sfex3.builder`, open
**Game data → Pak builders → Add one from a file** in OpenKumite. Choose the builder, then choose your USA disc: a CUE
with its BIN beside it, an ISO, a CHD, or a ZIP or 7z archive of the image.

To build a pak directly, use stable Rust and a shell with `sh`. Cargo builds the game logic automatically.

```sh
rustup target add wasm32-wasip1
mkdir -p out
cargo run --locked --release -- sfex3 out/sfex3.pak --sfex3 "/path/to/Street Fighter EX3 (USA).zip"
openkumite out/sfex3.pak
```

A pak takes about 580 MB. If the build fails or is cancelled, the previous finished pak stays in place. The first start
of a new pak takes a few seconds longer, while OpenKumite compiles it.

## Controls

These are the original's default buttons. **Option Mode → Game Option → Key Config** in the game changes them.

| PlayStation 2 | In a fight | Solo keyboard | Pad |
| --- | --- | --- | --- |
| Direction buttons | Move, jump, crouch, guard (away) | Arrows | Direction buttons |
| Square / Triangle / R1 | Light / medium / heavy punch | U / I / O | Square / Triangle / R1 |
| Cross / Circle / R2 | Light / medium / heavy kick; Cross confirms in menus | J / K / L | Cross / Circle / R2 |
| Start | Pause; back in menus | Enter | Start |
| Select | Training and trials: positions as at the start | | L1 + L2 |

- On the touch pad R1 and R2 are in the corners on the right.
- On a pad that never sends Cross, because its player gave that button something else to do, Circle confirms as well.
- Esc is the console's reset button. On the title and before it, Esc leaves the game.
- In the modes for two players at this computer, they share the keyboard: P1 uses WASD with F, G, V, B and P2 uses the
  arrows with semicolon, quote, period, slash.
- **Multi Play Mode** takes three or four players, as with the console's multitap. Press any button on pads 3 and 4
  first: they count as connected from then on.
- A fight pauses when the window loses the focus.
- There is a memory card in slot 1, which stays with the pak's saves in OpenKumite. As on the console, save in
  **Option Mode → Memory Card**, or turn Auto Save on there.

## Four players: 2 vs 2 and free for all

Both are under **Arena Mode → Multi Play Mode**. Computer opponents take the places without a player.

- **2 vs 2:** choose **Dramatic Battle**, then for example `1P·2P vs 3P·4P`.
- **Free for All** is not in the original. It uses the same line-ups, but everybody fights everybody. Each fighter turns
  to the nearest opponent, the last one standing wins alone, and when the time is up the one with the most life wins.

## Network play

**Network Mode**, the last row of the game's first menu, connects two to four computers. All of them run the same
console together, so every mode of the game works in a room: player 1 is the one who opened it.

1. Somebody runs a [matchbox](https://github.com/johanhelsing/matchbox) room server which all computers can reach, for
   example `matchbox_server 0.0.0.0:3536` in a home network.
2. The host chooses **Open a new room**, the number of players and the server's address, then **Open**, and tells the
   others the room code.
3. The others choose **Join a room**, enter the same code and server, then **Join**.

Up and Down change a digit, Left and Right go to the next one. With a keyboard, a server's name can be typed as well.
Cross confirms, Triangle goes back.

- Everybody needs a pak of the same disc and the same version of this builder.
- All play with the host's memory card (with an empty one if it is too full to send), so its unlocked fighters are there
  for everyone. Nothing is saved to anybody's card in a room.
- Select or Esc, pressed twice, leaves the room.
- If one computer is slow, all wait for it.

## How it works

`game/` holds a small console of its own, in Rust compiled to WebAssembly:

- `ee.rs` runs the program's code, `vu.rs` the programs of its vector units.
- `translate.rs` turns both into WebAssembly functions **while the pak is built**, on your computer and from your disc.
  Interpreting them would be too slow. What is not translated is still interpreted.
- `console.rs` does what the program asks the console for: files, the screen's beat, pads, the memory card. These
  functions are replaced at their addresses; everything else is the disc's code.
- `gs.rs`, `gif.rs` and `vif.rs` take the program's drawing lists, and `picture.rs` collects their triangles for the
  engine, which draws them at the window's full resolution.
- What is sent to be drawn waits until a picture is asked for. A device that is too slow for 60 pictures a second shows
  fewer, at the game's full speed if it can: steps that nobody will see are not drawn, and the first ones of a longer
  row do not even build their figures and stage.
- `spu.rs` plays the voices and the music the program's sound driver asks for.
- `card.rs` is the memory card, `engine.rs` the side to OpenKumite.
- `royal.rs` adds the free for all and the row of the network to the program, `network.rs` is the way into a room.

A pak's logic belongs to its disc, so OpenKumite makes the pak again from the disc for each new version of the builder.

What differs from a console:

- The picture is drawn at the window's resolution, all lines at once, not interlaced in 640 x 224 points.
- Loading takes hardly any time.
- A few of the graphics chip's blending forms are drawn plainly. No stage was found to use one.
- Sound samples are interpolated by another curve than the sound chip's.

It is not yet compared with a console or an emulator picture by picture. Checked are the translation against the
interpreter (pictures, sound and the whole memory are the same, byte for byte), all 13 stages, all 29 fighters, fights
in Original Mode and in Arena Mode's tag, dramatic, team and four-player battles, a trial, and saving and loading. Not
played through yet: Original Mode to its endings, and all of Character Edit Mode.

## Fuzzing

`sh fuzz/run.sh [SECONDS] [TARGET...]` gives everything that reads outside data any bytes, and fails if something panics
or two ways that must agree do not. CI runs each target for a minute.

| Target | What it tries |
| --- | --- |
| `card` | A saved memory card, a room's setup, then any calls of the card library |
| `picture` | Drawing lists and textures; the shortcuts for what is there already, or not looked at, must change nothing |
| `program` | The program file |
| `sound` | Sound commands, banks and music |
| `transfer` | Transfers to the vector unit, whole, in two parts, and reduced for a step that nobody sees |
| `vector` | Vector programs, translated and interpreted: both must leave the same behind |

They are built for 32 bits, as the pak is, which needs `g++-multilib` and
`rustup target add i686-unknown-linux-gnu wasm32-wasip1` on Linux.

## Development

- `src/` implements the shared `PakBuilder`, CLI and installable module. The files of the disc are read by
  [ok_sfex3_converter](https://github.com/openkumite/ok_sfex3_converter).
- Run `sh build_logic.sh` to rebuild only the logic.
- With a sibling checkout of [ok_pak_common](https://github.com/openkumite/ok_pak_common), run
  `CARGO_ARGS=--locked sh ../ok_pak_common/build_module.sh . out` to create `out/sfex3.builder`. The
  [CI workflow](.github/workflows/ci.yml) makes it too.
- `cargo run --release -p sfex3_pak --example run -- PROGRAM DISC_FOLDER BEATS OUT [BEAT:BUTTONS ...]` runs the game
  without the engine, on the files that `okconv-sfex3` reads from a disc and the disc's `SLUS_201.30`, and writes
  pictures and the sound.

Run `sh check.sh` for formatting, Clippy and tests. Optional inputs enable a whole build from the disc, a check of the
module, and pictures from OpenKumite itself.

```sh
SFEX3_DISC="/path/to/Street Fighter EX3 (USA).cue" \
OK_SFEX3_PAK="$PWD/out/sfex3.pak" \
OK_SFEX3_BUILDER="$PWD/out/sfex3.builder" \
OPENKUMITE="/path/to/openkumite" sh check.sh
```

[MIT](LICENSE). Unofficial project, unaffiliated with the game's developers or publishers. Street Fighter belongs to its
respective owners.
