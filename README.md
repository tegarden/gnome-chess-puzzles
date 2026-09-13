# Chess Puzzles

Chess Puzzles is an offline GNOME application for solving tactical chess
puzzles. It presents puzzles near the player's current rating, validates moves
against the supplied solution, and keeps a local history of results and rating
changes.

The application currently provides:

- a scalable chess board with coordinates and click-to-move input;
- automatic playback of the opponent's moves;
- retry and answer-reveal flows for incorrect moves;
- a move list and visual feedback for the current attempt;
- Stockfish evaluation and a continuation after mistakes or non-checkmate endings;
- local history, adaptive puzzle selection, and player ratings; and
- a self-contained, compressed puzzle catalogue for offline use.

Puzzle solutions come from the bundled Lichess puzzle data. Stockfish supplies
optional post-move analysis; it does not judge puzzle answers or change ratings.
The Flatpak includes the engine and its evaluation networks and operates without
network or broad filesystem access.

## Building and running

The application is built with Meson, which invokes Cargo for the Rust build.
It requires GTK 4 and libadwaita development files in addition to the Rust
toolchain. Native continuation analysis needs a Stockfish executable. Install
it with your distribution’s package manager, or place a native Stockfish binary
(with its evaluation networks embedded) beside the built application:

```sh
cp /path/to/stockfish build/stockfish
chmod +x build/stockfish
```

The app first looks beside its own executable, then for `/app/bin/stockfish`,
`/usr/games/stockfish`, and `stockfish` on `PATH`. This works regardless of the
shell’s working directory. Set `GCP_STOCKFISH` to an executable path to override
discovery. Meson builds the application only; it does not download Stockfish.
Keep the engine’s license and corresponding source when redistributing it.
If the engine is missing or fails, puzzles remain playable and the section
reports “Analysis unavailable”.

```sh
meson setup build --buildtype=debug
meson compile -C build
./build/gnome-chess-puzzles
```

After the first setup, only the compile and run commands are needed. To create
a release build in a separate directory:

```sh
meson setup build-release --buildtype=release
meson compile -C build-release
./build-release/gnome-chess-puzzles
```

Run the Rust test suite directly with:

```sh
cargo test
```

## Building a Flatpak bundle

Install Flatpak Builder and the GNOME 50 SDK and Rust extension:

```sh
flatpak install --user flathub \
  org.flatpak.Builder \
  org.gnome.Sdk//50 \
  org.freedesktop.Sdk.Extension.rust-stable//25.08
```

Then run:

```sh
./build-aux/build-flatpak.sh
```

The script builds the application, exports a local repository, and creates:

```text
dist/io.github.tegarden.gnome-chess-puzzles.flatpak
```

Install it for the current user with:

```sh
flatpak install --user \
  dist/io.github.tegarden.gnome-chess-puzzles.flatpak
```

Use `--system` instead of `--user` for a system-wide installation. The build
defaults to the `flathub` remote. Set `GCP_FLATPAK_REMOTE` when the SDK is
installed from another remote:

```sh
GCP_FLATPAK_REMOTE=flathub-full ./build-aux/build-flatpak.sh
```

The manifest uses generated Cargo source metadata so dependencies are fetched
as explicit build sources rather than by Cargo inside the Flatpak sandbox. This
keeps the package reproducible and is compatible with a future Flathub
submission.

## How the application is structured

The runtime has a deliberately small set of responsibilities:

```text
compressed puzzle catalogue
            |
            v
    puzzle repository -----> puzzle session -----> board and move list
            ^                       |
            |                       v
       player rating <---------- local history
```

`src/main.rs` assembles the GTK/libadwaita interface and coordinates these
components. Rules, puzzle state, persistence, and rendering remain separate so
each can be tested without duplicating another component's decisions.

### Board and move presentation

The board in `src/board/` is a custom GTK widget. It draws the frame, square
coordinates, highlights, and bundled piece artwork at the available size. It
translates pointer clicks into board squares, while the chess model remains
responsible for deciding whether a move is legal. Keeping rules out of the
widget prevents the visual representation from becoming a second chess model.

`src/move_list.rs` turns the session's notation into the move rows shown beside
the board and can display an incorrect attempted move. It does not determine
the puzzle outcome.

### Chess rules and puzzle sessions

The puzzle code in `src/puzzle/` uses `shakmaty` for FEN parsing, legal move
generation, position updates, and SAN notation. This provides a mature rules
implementation while keeping application-specific puzzle behavior in
`PuzzleSession`.

A session applies the first move in the supplied puzzle line as the setup move,
then alternates between the user's expected moves and automatic opponent moves.
User moves are checked against the stored solution line rather than evaluated
by an engine. After an incorrect move, the expected piece’s starting square
blinks in the success-border green: one second on, one second in its normal
board color. This also marks the now-empty origin when the right piece was
moved to the wrong destination. Retry and Show Answer clear the hint. After an incorrect move, the position can be restored for a
retry, but the mistake remains part of the final result. Revealing the answer
plays the remaining solution and records an unsuccessful result.

The session is the authoritative state machine for progress, notation, retry
state, and completion. The UI reflects that state instead of independently
inferring whether a puzzle has been solved. Once a puzzle is complete (after
playback when revealing an answer), clicking anywhere on the board starts a
new puzzle, just like the New Puzzle button. Incorrect attempts still require
Retry or Show Answer.

### Continuation analysis and engine choice

Below Moves, Continuation appears after an incorrect move or when a puzzle
finishes without checkmate, including after Show Answer playback. It evaluates
the displayed position (the position **after** a mistake), and hides on Retry or
when a new puzzle is loaded. Successful checkmates do not need a continuation.

The score is in pawn units from White’s perspective: positive favors White and
negative favors Black. A rounded evaluation bar shows White’s share on the
left and Black’s on the right, using a smooth bounded scale rather than a win
probability. The signed score sits on the leading side’s segment without a unit
suffix: black text at the left for White, white text at the right for Black
(and black text at the left for an equal score); space is reserved for readability even at large advantages. Forced
mates show +M or −M with the distance, with a descriptive tooltip. The aligned move columns show one best line of up to
five numbered rows, starting with the actual side to move. A White-first line
contains five moves per side; a Black-first line contains five Black moves
and four White moves. Move numbers continue from the Moves list. A Black-first line shows “...” in
the White column before the Black move. Lines end
early at game over; drawn terminal positions show a draw and no continuation.
These are bounded engine estimates, not a proof of optimal play.

We chose **Stockfish as a bundled subprocess with a small direct UCI adapter**:

| Approach | Assessment |
| --- | --- |
| Stockfish plus the Rust `stockfish` crate | Still needs a separate executable. The wrapper is useful for general engine interaction, but this feature also needs explicit cancellation, deadlines, and score/PV handling. |
| Rust-only Pleco / `pleco_engine` | Pleco separates its board library from its engine. Integrating it would add another chess representation alongside `shakmaty` and tie analysis to that engine implementation. |
| Stockfish plus direct UCI (chosen) | Keeps the established rules model, uses the upstream engine, and needs no new Rust dependencies. The adapter owns the small protocol subset and its tests. |
| Remote analysis or a new custom engine | Remote analysis would break offline operation; developing a reliable tactical engine would substantially expand this application’s scope. |

References: [Stockfish](https://github.com/official-stockfish/Stockfish),
[`stockfish` crate API](https://docs.rs/stockfish/0.2.11/stockfish/struct.Stockfish.html),
and [Pleco](https://github.com/pleco-rs/Pleco).

`src/analysis.rs` runs the UCI handshake and searches on a worker thread using
one engine thread and 32 MiB of hash memory. Each search gets one second, with a
ten-second deadline for the whole request. Short principal variations are
extended by searching their final position until five numbered rows or game
over (ten half-moves when White starts, nine when Black starts).
`shakmaty` validates each move and produces SAN. Retry, replacement, and widget
destruction cancel the request; stale results cannot repopulate the section.
The child is killed and reaped on completion, cancellation, timeout, or error.
`src/continuation.rs` presents results on the GTK main thread.

The Flatpak pins Stockfish **17.1**, its source archive, and both NNUE networks
with SHA-256 checksums. It builds a portable `general-64` executable with the
networks embedded, so no runtime download is necessary. This adds roughly
75 MiB of uncompressed network data. Upgrading the engine requires updating the
source and network pins together. Native builds use the installed engine version.

Stockfish is GPL-3.0-or-later, matching this application’s license. The Flatpak
ships its license, authors, and exact upstream source archive under
`/app/share/licenses/stockfish/`. The manifest records the exact network inputs
and build command; the networks are embedded in the distributed executable.
Distributors should retain these source and license materials. See the
[upstream distribution requirements](https://github.com/official-stockfish/Stockfish#the-license).

To run the real-engine integration tests in addition to the normal unit suite:

```sh
GCP_STOCKFISH=/path/to/stockfish cargo test analysis::tests -- --ignored
```

With a GTK display available, verify presentation and cancellation with:

```sh
GCP_STOCKFISH=/path/to/stockfish cargo test continuation::tests -- --ignored --test-threads=1
```

### Puzzle catalogue and selection

The bundled catalogue is `data/puzzles.sqlite.zst`. On first use, or when the
bundled file changes, the application decompresses it into the user's cache
directory and opens the resulting SQLite database read-only. Compression keeps
the repository and Flatpak smaller without making the immutable application
data writable.

Puzzle selection looks for an uncompleted puzzle close to the player's current
rating, preferring lower rating deviation when candidates are otherwise equal.
The current puzzle is also excluded when requesting a new one. This provides
useful difficulty matching without needing an online service or a mutable
catalogue.

The catalogue is generated from the public Lichess puzzle export by
`data/import_puzzles.py`. Data-generation instructions and attribution are in
[data/README.md](data/README.md); the schema and importer are the authoritative
references for the stored representation.

### History and ratings

`src/history.rs` owns a separate SQLite database in the user's data directory.
Separating history from the read-only puzzle catalogue allows packaged puzzle
data to be replaced without losing user progress and keeps Flatpak permissions
narrow.

Each completed attempt stores its result and the resulting player rating.
Clean successes count in the positive direction; success after a retry and
revealed answers count in the negative direction. The rating calculation uses
the most recent 20 results, pads a new player's missing results with the initial
rating of 400, applies a deviation-based minimum movement and a streak
multiplier, and caps a single change at 100 points in either direction. The
persisted rating then drives selection of the next puzzle.

Completed puzzle IDs are read from the same history so they are not selected
again. Clearing history resets both the visible records and the completion and
rating state derived from them.

## Data and privacy

The application works entirely offline and does not use accounts, telemetry,
or remote APIs. The only mutable application data is the user's local history;
the decompressed catalogue is disposable cache data and can be recreated from
the Flatpak or installation data.

## Repository guide

- `src/main.rs` builds the application window and coordinates gameplay.
- `src/board/` contains the custom board widget and board-facing types.
- `src/puzzle/` contains chess rules integration, catalogue access, and the
  puzzle session state machine.
- `src/history.rs` contains history persistence, rating calculation, and the
  history window.
- `src/move_list.rs` renders move notation for the active puzzle.
- `src/analysis.rs` owns Stockfish process communication and analysis.
- `src/continuation.rs` displays cancellable continuation results.
- `data/` contains desktop metadata, artwork, the compressed catalogue, and its
  generation tools.
- `build-aux/` contains Meson/Cargo integration and Flatpak build helpers.
- `io.github.tegarden.gnome-chess-puzzles.yml` is the Flatpak manifest.
- `cargo-sources.json` pins Rust dependency sources for Flatpak builds.

Low-level Rust types and SQLite layouts are intentionally not duplicated here.
Their source modules and schema are more precise and change alongside the
implementation.
