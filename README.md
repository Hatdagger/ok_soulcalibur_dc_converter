# OpenKumite Soulcalibur (Dreamcast) converter

Extracts the fighters of your own **Soulcalibur** disc (Dreamcast, USA, T-1401N) for
[OpenKumite](https://github.com/openkumite/openkumite). This repository contains the converter only: no disc
content. Keep your disc image and the extracted files private.

## Status

| Part | State |
|---|---|
| Disc images | `.cdi` (DiscJuggler self-boot), `.gdi`, and every format ok_converter_common reads |
| `.DAT` archives (`olnk`) and packages | done |
| Compression ("nlz") | done |
| Fighter models: skeleton, bind pose, skin weights, strips, UVs | done: 19 fighters, 45 costumes |
| Textures (256×256 twiddled pages: YUV 4:2:2, ARGB 4444, ARGB 1555, RGB 565 picked per strip state) | done, with transparency |
| Weapons (`HUMAN.DAT` slots 5, 6, 8) | done: 51 weapon models |
| Stages (`STAGE.DAT`: placed pieces, sky, ring; page formats read from the pages) | done: 23 stages; 4-bit paletted textures and animated water (part 0) not yet |
| Motions (`HUMAN.DAT` slot 4, part 0): delta-packed channels, root position, 18 bone rotations; keyframed motions (walks and others) that place the hands and feet | done: all 6,304 motions as glTF animations (`motions/fNN_motions.glb`), keyframed ones with their limbs solved to reach the hands and feet (the game's own solver not reproduced: elbows and knees bend the way they do in the rest pose); 6 extra channels not read yet |
| Shared motions (`CINIT.DAT` entry 0, part 0: 620 motions in the same packing, numbered 4096 and up in the action tables) | done: each fighter's `motions/fNN_motions.glb` also holds the shared motions its tables use (special throws, many reactions, and most of Ivy's moves, her standing A / B / K among them) |
| Moves (`HUMAN.DAT` slot 4, parts 2 and 3: actions and their names, command lists, hit records) | started: `moves/fNN.json` gives each fighter's stance, walks, guard, a hit reaction, a down pose and the neutral A / B / K (and two-button) strikes with damage, live frames, height and hitting bone, and each later hit of a multi-hit strike. Conditions are read; the alternate-flag tests (`0xAF` / `0xB0`, from the character table in `1ST_READ.BIN`) are followed, other conditioned moves are left out |

Edge Master (group 15) and Inferno (group 18) have no motions or move tables of their own: the game gives them another
fighter's moves each round, drawn at random without repeating recent picks. `fighters::borrows`, `fighters::lenders`
and `fighters::borrowers` (from the character table in `1ST_READ.BIN`, whose record `g + 1` is group `g`) say who
borrows and from whom; OpenKumite does the drawing.

Fighter names come from looking at the models; the order matches the voice-test list in `1ST_READ.BIN` (Mitsurugi, Mina, Taki, Maxi, Voldo, …). The game's own roster table is not decoded yet.

## Use

```sh
cargo run --release -- "Soul Calibur (U).cdi" out
```

INPUT can also be a folder of the disc's files or `HUMAN.DAT` itself (with `CINIT.DAT` beside it for the shared motions). The output has `fighters/fNN_cK.glb`
(fighter group NN, costume K) and `catalog.json`. Open the `.glb` files in any glTF viewer.

Reading `.cdi` and `.gdi` images needs ok_converter_common with Dreamcast support. Until that is merged
upstream, point Cargo at a checkout of it:

```sh
cargo run --release --config 'patch."https://github.com/openkumite/ok_converter_common".ok_converter_common.path="../ok_converter_common"' -- DISC out
```

To check every costume against your disc: `OK_SCDC_HUMAN=/path/HUMAN.DAT cargo test --release -- --ignored`.

## Formats

- **Archives:** `u32 count`, `olnk`, `u32 payload base`, `u32 payload size`, then (offset, size) pairs; empty
  slots keep their index. Packages inside: `u32 n` and `n + 1` offsets.
- **HUMAN.DAT:** ten slots per fighter. Slots 0–3 are costumes: 9-part packages whose part 0 is the
  compressed model followed by its texture pages.
- **Models** ([`src/model.rs`](src/model.rs)): 32-byte bone records (rotation applied Y, X, Z in 1/65536 turns;
  position in 1/16000 m; parent), per-bone blocks of weighted vertices `(x·w, y·w, z·w, w)` whose low weight bits
  index the shared vertex (summed over its bones), then triangle strips grouped by texture state.
- **Textures** ([`src/texture.rs`](src/texture.rs)): YUV 4:2:2 in PowerVR twiddled order; within each 2×2 block,
  words 0 and 2 (and 1 and 3) share chroma.

## Credits

- Compression decoder ported from spaztron64's [sc1_model_reader](https://github.com/spaztron64/sc1_model_reader)
  (MIT).
- Model layout first documented by spaztron64 and mariokart64n ([mxs_soul_calibur1](https://github.com/coreynguyen/mxs_soul_calibur1),
  ResHax); used here as documentation only.
- Disc layout: [iamsh4/dc-soulcalibur](https://github.com/iamsh4/dc-soulcalibur).
