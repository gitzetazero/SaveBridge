# How to install SaveBridge

## Before you start

SaveBridge is being tested. Make a copy of your save on the console (for example, with JKSV) and
another of the emulator's save folder, and keep them apart.

Open the game at least once on both devices and save. Then both have a save.

## On the Switch

1. Turn the console off and put the SD card in the PC.
2. Extract `SaveBridge-Switch.zip` to the root of the card. It only adds new files:
   - `switch/SaveBridge.nro`, the app.
   - `atmosphere/contents/4200000000005B10`, the background agent.
3. Put the card in the console and turn it on.

The agent starts with the console. To try only the app first, do not copy the `atmosphere` folder:
SaveBridge then works only while the app is open.

## On the PC

1. Keep `SaveBridge.exe` in a folder of its own and open it.
2. Windows may say that it does not know the program, because it is not signed. *More info* shows
   *Run anyway*. You can compare the file with `SHA256SUMS.txt` first.
3. If the firewall asks, allow access on **private networks**.

## Link them

1. On the console, open SaveBridge and go to **PC**. It shows a code that lasts two minutes.
2. Type the code in SaveBridge on the PC.
3. If the PC does not find your emulator, choose the folder that contains `fritchii.exe` or `eden.exe`.

## Turn on your games

1. On the PC, open **Add games**. Choose the user of the Switch, the emulator and its profile.
2. Mark the games and press the button. If the two saves of a game are different, SaveBridge asks which
   one to use and keeps the other.

Each game says what is missing if it cannot be turned on yet. Usually, it has to be opened once in the
emulator. *Not checked* means that nobody has tried that game with that emulator: keep a copy of its save.

If the PC does not find the console, check that they are in the same network, and type on the PC the
address that the console shows.

## Every day

There is nothing to do. When both are on, the one that is behind receives the latest save. After
turning the console on, wait some seconds before you open the game: a save is not touched while its
game is open.

## Update from 0.1

Update both. With the console off, extract the new `SaveBridge-Switch.zip` to the card and replace the
files. On the PC, quit SaveBridge from its icon beside the clock and replace `SaveBridge.exe`. You do not
have to link them again. Until both are updated nothing is copied.

## Remove it

Delete `atmosphere/contents/4200000000005B10`, `switch/SaveBridge.nro` and `config/SaveBridge` from the
card. On the PC, turn off *Start with Windows* in the settings, quit SaveBridge from its icon beside
the clock and delete `SaveBridge.exe`.

**If the console does not start or fails to wake up,** put the card in the PC and delete only
`atmosphere/contents/4200000000005B10`.
