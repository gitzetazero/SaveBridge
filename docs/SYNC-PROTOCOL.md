# Sync protocol

Version 2, used by SaveBridge 0.2. Implemented in `savebridge-link` and `savebridge-sync`, and tested
against a simulated console. Version 1 has run on a real one; this one has not yet.

The PC always starts the connection and takes every decision. The console only does what a paired PC
asks, and refuses anything that could lose a save.

## Finding the console

The PC sends a UDP broadcast to port 28745 from each of its IPv4 addresses.

| Message | Content |
|---|---|
| Query | `SBQ1` and 8 random bytes |
| Answer | `SBA1`, the same 8 bytes and the first 8 bytes of the SHA-256 of the console's public key |

An answer only tells where to connect. The encrypted connection, on TCP port 28746, proves who is
there.

## Connection

The first byte is `P` to pair or `S` to synchronize. A [Noise](https://noiseprotocol.org) handshake
follows.

| Use | Noise protocol | What each side needs |
|---|---|---|
| Pair | `Noise_XXpsk0_25519_ChaChaPoly_SHA256` | The code shown on the console |
| Synchronize | `Noise_KK_25519_ChaChaPoly_SHA256` | The other device's public key, from pairing |

The pairing code has 16 characters, 80 random bits. It lasts 120 seconds and works for one attempt,
right or wrong. A console has one paired PC; pairing again replaces it.

Everything after the first byte travels in records: a 2-byte big-endian length and that many
encrypted bytes. The first decrypted byte is the kind: `0` for part of a message, `1` for the end of
a message, `2` for file data. Messages are encoded with [postcard](https://docs.rs/postcard).

## Messages

Both sides exchange `Hello` with their version and name. `Hello` is the same in every
version. Different versions end the connection, and both devices stay paired.

| PC sends | Console answers |
|---|---|
| `Catalog` | `Catalog`: the users, and every save of a user with its commit number and space |
| `Game` with a title | `Game`: its name, and then its picture |
| `List` with the games that are on | `Saves`: those saves, the last replacement of each, and the games turned off on the console |
| `Stands` | `Stands` with the fingerprint of a save, without sending it |
| `Read` | `Listing` with every path, size and SHA-256, then the files, then `ReadDone` |
| `Replace` with the new listing, the fingerprint of the save it expects to replace and a random token | `Ready` |
| The files, then `Commit` | `Replaced` with the fingerprint read back from the console |
| `Tell` with how a game was left, for the console's screen | `Ready` |

Instead of any answer, the console can send `Refused` with a reason, for example that the game is open.
Its save is then unchanged, unless the reason is a storage error while replacing. The PC reads the save
again in that case.

A fingerprint is the SHA-256 of the sorted paths, sizes and hashes of a save. Empty folders are copied
but do not change it. `.yuzu_save_size` and `.nx_save_meta.bin` belong to one device: they are not
counted or sent.

Before replacing, the console checks that:

1. the game is closed and was not turned off on the console;
2. the received files are the announced ones, read back from storage;
3. the current save is still the one the PC expects.

It then replaces the save in a single commit.

## Which save wins

The PC remembers the last save that both sides had. Dates are never used.

| Situation | Result |
|---|---|
| Both are equal | Nothing to do |
| Only one changed | It is copied to the other side |
| Both changed, or nothing is remembered | The user chooses |
| One side has no save, or an empty one | It receives the other. A missing save never replaces one |

The PC downloads the console's save before replacing it. That copy and the replaced PC saves go to the
[history](RUST-CORE.md#earlier-versions). A choice is valid only for the two saves the user was shown.

If the connection is cut, each side has its old save or the new one, whole. The next synchronization
finishes the work. The console keeps the token of the last replacement, so the PC knows that it was
made even if the answer is lost and the user goes on playing there. If the console could not note it,
the PC asks which save to use. The tests cut the connection after every record to check this.

## Limits

| What | Limit |
|---|---|
| Files, and folders, in a save | 2,000 each |
| Encoded message | 256 KiB |
| Path sent to the console | 240 bytes |
| Each network read or write | 10 seconds |

## What it does not protect against

- Someone who can read the console's SD card can copy its key and pass for it.
- Someone on the network can connect first and use up a pairing code. They cannot pair with it, and the
  user only has to ask for another.
- Someone on the network can connect to the console and send very slowly. It attends one device at a time,
  so the PC cannot synchronize until they stop. No save is affected.
- Someone on the network can see that two devices use SaveBridge, and when and how much they send.
