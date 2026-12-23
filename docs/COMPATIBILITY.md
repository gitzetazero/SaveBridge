# Compatibility

SaveBridge does not support any emulator or console yet. This is what has been checked so far.

| Target | Evidence | Status |
|---|---|---|
| Fritchii | One portable Windows install of v6.5 inspected on 2026-12-23. Saves are plain files in `user/nand/user/save/0000000000000000/<profile id>/<title id>/`, with an emulator file `.yuzu_save_size` | Layout seen on one install; no adapter |
| Ounce2NX runtime saves | Its README and usage, GUI and FAQ pages do not say which title ID a converted game uses or whether its saves match other platforms (read 2026-12-23). The tested console used `0100289584648000` for Pokopia, and Fritchii `0400A3A01EE4C000` | Unverified; validate title IDs, owner/profile and save compatibility on hardware |
| Switch 1 with Atmosphère | Saves were found, and a test save was replaced, by the [test program](SWITCH-PROBE.md) | Test program only |
| Other emulators | None | Not checked. Do not assume they use the same folders |

## Tested save transfers

| Game | From | To | Result |
|---|---|---|---|
| Pokémon Pokopia | Switch 1 running the game through Ounce2NX, exported with JKSV | Fritchii v6.5 on Windows | Loaded with the console's progress on 2026-12-23, reported by the tester. Saving afterwards was not tested. Game versions were not recorded |
| Pokémon Pokopia | Fritchii v6.5 on Windows, packed as a plain ZIP | The same Switch 1, restored with JKSV | Loaded on 2026-12-23, reported by the tester. The SaveBridge Switch app and network transfer were not involved |

An emulator counts as supported only for the exact versions tested with the real program and game.
