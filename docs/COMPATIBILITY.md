# Compatibility

SaveBridge is being tested. This is what has been checked so far.

| Target | Evidence | Status |
|---|---|---|
| Fritchii | One portable Windows install of v6.5 inspected on 2026-12-23. Saves are plain files in `user/nand/user/save/0000000000000000/<profile id>/<title id>/`, with an emulator file `.yuzu_save_size` | Works with SaveBridge 0.1.0 on that install, reported by the tester on 2026-12-23. With 0.2.0, only from the PC to the console has been tried |
| Ounce2NX runtime saves | Its README and usage, GUI and FAQ pages do not say which title ID a converted game uses or whether its saves match other platforms (read 2026-12-23). The tested console used `0100289584648000` for Pokopia, and Fritchii `0400A3A01EE4C000` | Unverified; validate title IDs, owner/profile and save compatibility on hardware |
| Switch 1 with Atmosphère | One console with SaveBridge 0.1.0, reported by the tester on 2026-12-23 | Works with Pokémon Pokopia. With SaveBridge 0.2.0, copying from the PC and to Eden also worked on 2026-12-24. The firmware version was not recorded |
| Eden | Its source code, main branch, read on 2026-12-23: folders, settings and profiles. Simulated folders in the tests. One Windows install of v0.2.1 with SaveBridge 0.2.0, on 2026-12-24 | From the console to Eden works with one game. **From Eden to the console has not been tried** |
| Other games | Switch 1 games normally have the same title ID on the console and in the emulator | Not checked. The app says so. A save with another ID can be chosen by hand |
| Other emulators | None | Not checked. Do not assume they use the same folders |

## What does not work yet

- Ryubing and other emulators based on Ryujinx, which store saves in another way.
- Saves that belong to the whole console, such as the island of Animal Crossing.
- Creating the save of a game that was never opened on that side.
- The same game in two emulators, or for two users, at the same time.
- An Eden save that is linked to the one of Ryujinx.
- Saves that do not fit in a single write. The console limits how much it can write without a risk of
  leaving half a save, and each game sets its own limit. The app shows which ones.

## Tested on a console

One Switch 1 with Atmosphère, on 2026-12-23, with a test program that is no longer in the repository.
Each power cut was tried once.

| Test | Result |
|---|---|
| Reading the save of the open game | The console refuses with error `0xe02`. Other saves can be read |
| Replacing a save of 8 MB with one commit | Works, in 276 ms |
| Not committing | The earlier save stays |
| Power cut while writing | The earlier save stays |
| Power cut while committing | A whole save stays |
| Sending 8 MB encrypted, there and back | About 3 seconds |

The tester was then given SaveBridge 0.1.0, with steps for linking, copying in both directions, the
background agent and sleeping, and reported that everything worked. No measurements were taken.

## Tested save transfers

| Game | From | To | Result |
|---|---|---|---|
| Pokémon Pokopia | Switch 1 running the game through Ounce2NX, exported with JKSV | Fritchii v6.5 on Windows | Loaded with the console's progress on 2026-12-23, reported by the tester. Saving afterwards was not tested. Game versions were not recorded |
| Pokémon Pokopia | Fritchii v6.5 on Windows, packed as a plain ZIP | The same Switch 1, restored with JKSV | Loaded on 2026-12-23, reported by the tester. The SaveBridge Switch app and network transfer were not involved |
| Pokémon Pokopia | Fritchii on Windows, with SaveBridge 0.2.0 | The same Switch 1 | Loaded with the PC's progress on 2026-12-24, reported by the tester. The other direction was not tried with 0.2.0 |
| Pokémon Legends: Z-A | The same Switch 1, with SaveBridge 0.2.0 | Eden v0.2.1 on Windows | Loaded with the console's progress on 2026-12-24, reported by the tester. The other direction has not been tried |

An emulator counts as supported only for the exact versions tested with the real program and game.
