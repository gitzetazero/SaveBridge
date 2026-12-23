# Compatibility

The first version is for testing. This is what has been checked so far.

| Target | Evidence | Status |
|---|---|---|
| Fritchii | One portable Windows install of v6.5 inspected on 2026-12-23. Saves are plain files in `user/nand/user/save/0000000000000000/<profile id>/<title id>/`, with an emulator file `.yuzu_save_size` | Works with SaveBridge 0.1.0 on that install, reported by the tester on 2026-12-23 |
| Ounce2NX runtime saves | Its README and usage, GUI and FAQ pages do not say which title ID a converted game uses or whether its saves match other platforms (read 2026-12-23). The tested console used `0100289584648000` for Pokopia, and Fritchii `0400A3A01EE4C000` | Unverified; validate title IDs, owner/profile and save compatibility on hardware |
| Switch 1 with Atmosphère | One console with SaveBridge 0.1.0, reported by the tester on 2026-12-23 | Works with Pokémon Pokopia. The firmware version was not recorded |
| Other emulators | None | Not checked. Do not assume they use the same folders |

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

An emulator counts as supported only for the exact versions tested with the real program and game.
