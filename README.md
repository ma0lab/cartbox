# cartbox

You dig out an old cartridge, plug it in, and your save is gone.

Old cartridges keep their saves alive with a tiny battery.
When it dies, your adventures and the party you raised go with it.

cartbox is an emulator for rescuing those saves before that happens, so you can keep on playing.
Made by one game lover, for game lovers.

## Features

- A shelf that lines up your cartridges and discs
- Pick a game to see your last screen and play time, then jump back in with one click
- Your own labels, names and cartridge colors
- Favorites and search
- Works with saves dumped from your own cartridges
- A dated backup every time your save changes, on another disk if you like
- Clock cartridges, Game Boy tilt cartridges, and multi-disc PlayStation games
- Everything you play is remembered as you go, ready to become a series of 30-minute videos
- Xbox controllers, with button remapping
- Built-in BIOS, so you don't need the original
- English and Japanese

## Supported systems

- Game Boy (including Game Boy Color)
- Game Boy Advance
- PlayStation

## No save states, on purpose

You can only save where the game lets you save.
I want you to enjoy these games the way they were made, nerves and all.
Being able to rewind any mistake feels a bit like cheating to me.

## House rules

**Don't download ROMs! Dump your own cartridges!**

1. Use your dumps only for your own play.
2. Don't give them away. Don't upload them.
3. If you part with a cartridge, delete its data too.
4. If dumping it means breaking copy protection, don't.
5. Follow the laws where you live.
6. Don't ask me where to find ROMs.

No games are included.
The BIOSes are my own, written from publicly available specifications. No original code was copied.

## Install (macOS)

Install [Rust](https://rustup.rs), then double-click `build-app.command`.
It builds `cartbox.app` and puts it in your Applications folder.

On first launch, pick your language and where to keep your games.

## Controls

| Game | Keyboard | Xbox controller |
| --- | --- | --- |
| D-pad | Arrow keys | D-pad / left stick |
| A / ○ | X | B |
| B / × | Z | A |
| □ | D | X |
| △ | E | Y |
| L / L1 | A | LB |
| R / R1 | S | RB |
| L2 | Q | LT |
| R2 | W | RT |
| START | Enter | Menu |
| SELECT | Shift | View |

Press Esc for the menu, F for full screen, and 9 / 0 / M for volume and mute.

## Saves

Saves are plain `.sav` files, kept in `~/Library/Application Support/cartbox/saves/`.
To carry on from a save you dumped, put it next to its game before you first play it. cartbox copies it in and never changes the original.
Give it the game's name: `<game>.sav`, or `<game>.memcard1.sav` for PlayStation.

Every time your save changes, a dated copy goes into a `cartbox-backups` folder where your games are. You can pick another place in Settings.
If that disk isn't connected, backups wait on your computer and are copied over once it is.

Videos you make go into a `cartbox-videos` folder in the same place, unless you pick another one.

## Development

```bash
tools/fetch-testdata.sh   # first time only, about 1 GB
cargo test --workspace
cargo run --release -p cartbox
```

I like building this on my own, so I don't accept pull requests.

## License

GPL-3.0-or-later

Game titles are adapted from the [Media Arts Database dataset](https://github.com/mediaarts-db/dataset) (v1.2.23) and [Wikidata](https://www.wikidata.org/) (CC0).
