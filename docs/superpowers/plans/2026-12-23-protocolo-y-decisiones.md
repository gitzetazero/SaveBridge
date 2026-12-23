# Protocolo cifrado y decisiones Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Que un PC y una Switch simulada se emparejen, se conecten cifrados y dejen siempre la partida correcta en los dos lados, sin perder ninguna aunque se corte en cualquier momento.

**Architecture:** `savebridge-link` (Rust sin sistema operativo) contiene el cifrado, los mensajes y el agente que obedece; es el código que después irá en la consola. `savebridge-sync` (PC) se conecta, decide y usa el núcleo actual para sustituir partidas y guardar versiones. Una Switch falsa en memoria ejecuta el agente de verdad.

**Tech Stack:** Rust 1.100.1, `snow` 0.10.3, `postcard` 1.2.0, `serde`, `sha2` 0.11.3, `savebridge-core`.

**Spec:** `docs/superpowers/specs/2026-12-23-sincronizacion-automatica-design.md`

Cubre el paso 2 del orden de trabajo. Quedan fuera el adaptador de Fritchii, la ventana, la protección de la clave con la cuenta de Windows y retirar el protocolo antiguo (paso 3), y el acceso real a las partidas de la consola (paso 4).

## Global Constraints

- El PC inicia siempre la conexión y toma todas las decisiones. El agente no decide.
- No se usan fechas para decidir.
- «Una partida que falta nunca sustituye a una que existe.» Una partida sin archivos cuenta como que falta.
- `.yuzu_save_size` y `.nx_save_meta.bin` no cuentan en la huella ni se envían.
- Emparejar: código de 16 caracteres, un solo intento, 120 000 ms. `Noise_XXpsk0_25519_ChaChaPoly_SHA256`.
- Después: claves recordadas por los dos lados. `Noise_KK_25519_ChaChaPoly_SHA256`.
- Puertos: UDP 28745 y TCP 28746. Tiempo máximo de cada lectura o escritura de red: 10 s.
- Se guardan 5 versiones por juego y aparato. Las descartadas en un conflicto no se borran solas.
- `savebridge-link` compila con `--no-default-features` para `aarch64-unknown-none`. No usa `getrandom` ni `windows-sys`: el azar se recibe como función.
- Las pruebas no tocan ninguna partida real ni la carpeta de Fritchii.
- Código, comentarios y mensajes de commit en inglés. Identidad pública `gitzetazero`, correo noreply y `TZ=UTC`.

## Review Focus

1. La conexión se corta en cualquier mensaje mientras se sustituye: en la consola queda la partida antigua o la nueva, completa, y la siguiente sincronización termina el trabajo (Tarea 7).
2. El usuario juega entre la lectura y la sustitución: no se escribe nada y se vuelve a intentar en la siguiente sincronización (Tareas 3 y 6).
3. El PC pierde o tiene dañados sus datos y las partidas son distintas: pregunta y no toca ninguna (Tarea 5).
4. La consola envía nombres de archivo peligrosos en Windows, como `../x` o `CON`: falla ese juego, no se escribe nada fuera y los demás continúan (Tareas 4 y 6).
5. Un aparato desconocido envía basura o longitudes enormes: se cierra sin reservar memoria y el emparejado puede conectarse después (Tareas 2 y 3).

## Archivos

| Archivo | Para qué |
|---|---|
| `crates/savebridge-link/src/session.rs` | Identidad, códigos y sesiones Noise |
| `crates/savebridge-link/src/channel.rs` | Registros cifrados, mensajes y datos |
| `crates/savebridge-link/src/message.rs` | Peticiones, respuestas y huella de una partida |
| `crates/savebridge-link/src/agent.rs` | Agente de la consola y trait `Console` |
| `crates/savebridge-link/src/discovery.rs` | Contenido de los mensajes de búsqueda |
| `crates/savebridge-link/src/fake.rs` | Switch simulada, solo con la característica `fake` |
| `crates/savebridge-sync/src/client.rs` | Operaciones del PC sobre la consola |
| `crates/savebridge-sync/src/decide.rs` | Tabla de decisiones |
| `crates/savebridge-sync/src/state.rs` | Lo que el PC recuerda de cada juego |
| `crates/savebridge-sync/src/engine.rs` | Sincronización completa de un juego y de todos |
| `crates/savebridge-sync/src/find.rs` | Búsqueda por todos los adaptadores y azar del sistema |
| `crates/savebridge-core/src/` | Huella de una carpeta y tipo de versión que se conserva |

---

### Task 1: Identidad, código y sesiones

**Files:**
- Create: `crates/savebridge-link/Cargo.toml`, `src/lib.rs`, `src/session.rs`
- Modify: `Cargo.toml` (`members`), `.github/workflows/tests.yml`
- Test: `crates/savebridge-link/tests/session.rs`

**Interfaces:**
- Produces:
  - `pub type Rng = fn(&mut [u8]);` y `pub type Key = [u8; 32];`
  - `Identity::generate(Rng) -> Result<Identity, LinkError>`, `Identity::from_private(Key) -> Result<Identity, LinkError>`, `private(&self) -> &Key`, `public(&self) -> &Key`. Sin `Debug`.
  - `pub enum Mode { Pair, Sync }`, con `Mode::byte(self) -> u8` (`b'P'`, `b'S'`) y `Mode::from_byte(u8) -> Option<Mode>`
  - `Session::pair(initiator: bool, &Identity, code: &str, Rng)` y `Session::sync(initiator: bool, &Identity, peer: &Key, Rng)`, ambos `-> Result<Session, LinkError>`
  - `Session::write(&mut self, plain: &[u8], out: &mut [u8]) -> Result<usize, LinkError>`, `read` igual, `is_ready(&self) -> bool`, `peer(&self) -> Option<Key>`
  - `new_code(Rng) -> String`: 16 caracteres del alfabeto `0123456789ABCDEFGHJKMNPQRSTVWXYZ`
  - `pub enum LinkError { Io, Crypto, Code, Closed, TooLong, Protocol, Refused(Refusal) }` y `pub enum Refusal { NotEnabled, UnknownSave, GameOpen, Changed, TooBig, BadData, Storage(u32) }`, los dos con `Display` y `core::error::Error` en `LinkError`

- [ ] **Step 1:** Crear la rama `savebridge/sync-protocol` desde `savebridge/switch-probe` y fusionar en ella `savebridge/ci` con `--no-ff`, para tener las comprobaciones automáticas.
- [ ] **Step 2: Pruebas que fallan** en `tests/session.rs`:
  - `pairing_exchanges_keys`: tras emparejar, `pc.peer() == Some(*switch_id.public())` y al revés.
  - `wrong_code_fails`: el código difiere en un carácter; `read` del primer mensaje devuelve `Err(LinkError::Crypto)`.
  - `code_accepts_dashes_and_lowercase`; `code_rejects_bad_length_and_symbols` (15, 17, `I`, `L`, `O`, `U`) da `Err(LinkError::Code)`.
  - `paired_devices_connect`; `unknown_initiator_is_rejected`; `unknown_responder_is_rejected`.
  - `pairing_and_sync_do_not_mix`: un mensaje de una sesión `Pair` falla en una `Sync`.
  - `altered_repeated_or_reordered_message_closes`: después del fallo, toda operación da `Err(LinkError::Closed)`.
  - `identity_survives_saving`: `from_private(*a.private())` tiene la misma clave pública.
- [ ] **Step 3:** `cargo test -p savebridge-link`. Expected: FAIL, no compila porque falta `Session`.
- [ ] **Step 4:** Implementar `session.rs`. Partir de `switch/probe/crypto/src/lib.rs`. Prólogos: `b"savebridge/1/pair"` y `b"savebridge/1/sync"`. Cualquier error cierra la sesión.
- [ ] **Step 5:** Repetir el comando. Expected: PASS, 10 pruebas o más.
- [ ] **Step 6:** Añadir a `tests.yml`, tras `Test`, el paso `Build for the console`, que instala el target y ejecuta `cargo build --locked -p savebridge-link --no-default-features --target aarch64-unknown-none`. Ejecutarlo también aquí. Expected: exit 0.
- [ ] **Step 7:** Commit: `Add pairing and paired encrypted sessions`.

### Task 2: Registros y mensajes

**Files:**
- Create: `crates/savebridge-link/src/channel.rs`, `src/message.rs`
- Test: `crates/savebridge-link/tests/channel.rs`

**Interfaces:**
- Consumes: `Session`, `Mode`, `LinkError`, `Refusal`.
- Produces:
  - `pub trait Io { fn read_exact(&mut self, &mut [u8]) -> Result<(), LinkError>; fn write_all(&mut self, &[u8]) -> Result<(), LinkError>; }`, implementado para `std::net::TcpStream` con la característica `std` (activa por defecto)
  - `Channel::connect(io: T, mode: Mode, session: Session) -> Result<Channel<T>, LinkError>`: envía el byte de modo y completa el saludo. `Channel::accept(io: T, session: Session)`: lo completa después de que quien llama haya leído ese byte.
  - `send(&mut self, &impl Serialize)`, `recv<M: DeserializeOwned>(&mut self) -> Result<M, LinkError>`, `send_data(&mut self, &[u8])`, `recv_data(&mut self, len: u64, sink: &mut dyn FnMut(&[u8]) -> Result<(), LinkError>)`, `peer(&self) -> Key`
  - `pub struct SaveId { pub title: u64, pub user: [u8; 16] }`
  - `pub struct SaveInfo { pub id: SaveId, pub commit: u64, pub capacity: u64, pub journal: u64 }`
  - `pub struct FileMeta { pub path: String, pub size: u64, pub sha256: [u8; 32] }`
  - `pub struct Listing { pub dirs: Vec<String>, pub files: Vec<FileMeta> }`, `Listing::fingerprint(&self) -> Option<Fingerprint>` y `Listing::without_local_files(self) -> Listing`
  - `pub struct Fingerprint(pub [u8; 32])`
  - `pub enum Request { Hello { version: u16, name: String }, List, Read(SaveId), Replace { id: SaveId, expected: Option<Fingerprint>, new: Listing }, Commit }`
  - `pub enum Response { Hello { version: u16, name: String }, Saves(Vec<SaveInfo>), Listing { commit: u64, listing: Listing }, ReadDone { commit: u64 }, Ready, Replaced { commit: u64, fingerprint: Fingerprint }, Refused(Refusal) }`
  - `pub const VERSION: u16 = 1; MAX_MESSAGE: usize = 256 * 1024; MAX_FILES: usize = 2_000; MAX_DATA: usize = 65_518;`

Formato de un registro: longitud de 2 bytes *big-endian* del texto cifrado y el texto cifrado. Dentro, un byte de tipo (`0` mensaje que continúa, `1` final de mensaje, `2` datos) y el contenido. Los mensajes van en `postcard`; no pueden sobrar bytes.

Huella: SHA-256 de, para cada archivo ordenado por los bytes de `path`: longitud de `path` en `u32` LE, `path`, `size` en `u64` LE y `sha256`. Sin archivos devuelve `None`. Las carpetas vacías se copian, pero no cuentan.

- [ ] **Step 1: Pruebas que fallan** en `tests/channel.rs`, con un par de `TcpStream` locales:
  - `message_round_trip` para cada variante; `long_message_uses_several_records` con 200 KiB.
  - `message_over_limit_is_rejected`: 256 KiB + 1 da `TooLong` al enviar y al recibir.
  - `forged_length_does_not_allocate`: un `Vec` que declara `u32::MAX` elementos da `Protocol`.
  - `data_must_match_declared_length`: de más o de menos da `Protocol`; `data_where_message_expected_fails`.
  - `extra_bytes_after_message_fail`; `closed_connection_is_an_error`.
  - `fingerprint_ignores_order_and_folders`; `fingerprint_changes_with_name_size_or_content`; `local_files_do_not_count`, también en mayúsculas; `empty_save_has_no_fingerprint`.
- [ ] **Step 2:** `cargo test -p savebridge-link --test channel`. Expected: FAIL, falta `Channel`.
- [ ] **Step 3:** Implementar los dos archivos.
- [ ] **Step 4:** Repetir. Expected: PASS. Repetir también la compilación para la consola. Expected: exit 0.
- [ ] **Step 5:** Commit: `Add encrypted message channel`.

### Task 3: Agente y Switch simulada

**Files:**
- Create: `crates/savebridge-link/src/agent.rs`, `src/fake.rs`
- Test: `crates/savebridge-link/tests/agent.rs`

**Interfaces:**
- Consumes: todo lo anterior.
- Produces:

```rust
pub trait Console {
    fn now_ms(&self) -> u64;
    fn save_peer(&mut self, peer: &Key) -> Result<(), Refusal>;
    fn saves(&mut self) -> Result<Vec<SaveInfo>, Refusal>;
    fn game_open(&mut self, title: u64) -> Result<bool, Refusal>;
    /// Reads and hashes the current save.
    fn listing(&mut self, id: &SaveId) -> Result<Listing, Refusal>;
    fn read(&mut self, id: &SaveId, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, Refusal>;
    fn stage_clear(&mut self) -> Result<(), Refusal>;
    fn stage_append(&mut self, path: &str, data: &[u8]) -> Result<(), Refusal>;
    /// Replaces the whole save with the staged files in ONE commit.
    fn replace(&mut self, id: &SaveId, new: &Listing) -> Result<(), Refusal>;
}
```

  - `Agent::new(console: C, identity: Identity, name: String, peer: Option<Key>, enabled: Vec<u64>, rng: Rng) -> Agent<C>`
  - `begin_pairing(&mut self) -> String`, `pairing_left_ms(&self) -> Option<u64>`, `peer(&self) -> Option<Key>`, `forget_peer(&mut self)`, `serve(&mut self, io: impl Io) -> Result<(), LinkError>` para una conexión
  - `fits(&Listing, &SaveInfo) -> bool`: cada archivo ocupa sus bloques de 16 KiB redondeados hacia arriba más uno, cada carpeta uno, y se reservan 64. El total no puede pasar de `capacity` ni de `journal`.
  - `fake::FakeSwitch`: `new()`, `add_save(SaveId, files: &[(&str, &[u8])])`, `files(&SaveId) -> BTreeMap<String, Vec<u8>>`, `play(&SaveId, path, data)` (cambia y aumenta `commit`), `set_open(title, bool)`, `advance_ms(u64)`, `fail_replace(ReplaceFault)`, con `enum ReplaceFault { BeforeCommit, AfterCommit }`. Clonarla comparte el mismo contenido. `replace` prepara aparte y solo cambia la partida al confirmar.

Orden de `Replace`: comprobar que el juego está activado, límites, rutas repetidas y `fits`; `Ready`; recibir los archivos en el orden de `new.files`; al llegar `Commit`, comprobar los SHA-256 de lo preparado, que el juego está cerrado y que la huella actual es `expected`; `replace`; releer y responder `Replaced`. La preparación se vacía al empezar y al terminar.

- [ ] **Step 1: Pruebas que fallan** en `tests/agent.rs`, con el agente en un hilo:
  - `pairs_once`: el segundo intento con el mismo código falla y `peer()` no cambia.
  - `wrong_code_uses_up_the_attempt`: después, el código correcto también falla.
  - `code_expires`: con `advance_ms(120_000)` falla; con `119_999` funciona.
  - `pairing_needs_begin_pairing`; `new_pairing_replaces_the_old_pc`.
  - `unknown_pc_is_rejected_and_the_known_one_still_connects`; `garbage_does_not_stop_the_agent`: 64 bytes `0xFF` y luego una conexión buena.
  - `lists_only_enabled_games`; `disabled_game_cannot_be_read_or_replaced` da `NotEnabled`.
  - `reads_a_save`; `replaces_a_save`; `replaces_an_empty_save` con `expected: None`.
  - `game_open_refuses_read_and_replace` da `GameOpen`, y la partida no cambia.
  - `changed_save_is_not_replaced`: `play` entre leer y sustituir da `Changed`, y queda lo jugado.
  - `altered_file_is_not_written` da `BadData`; `too_big_is_refused_before_sending` da `TooBig`; `fits_counts_blocks` con los bordes exactos.
  - `failed_replace_keeps_the_old_save` con `BeforeCommit`.
- [ ] **Step 2:** `cargo test -p savebridge-link --features fake --test agent`. Expected: FAIL, falta `Agent`.
- [ ] **Step 3:** Implementar `agent.rs` y `fake.rs`. El código se consume al leer el primer mensaje del saludo. `save_peer` se llama antes de confirmar el emparejamiento.
- [ ] **Step 4:** Repetir. Expected: PASS. Repetir la compilación para la consola. Expected: exit 0.
- [ ] **Step 5:** Commit: `Add console agent and simulated Switch`.

### Task 4: Cliente del PC y búsqueda

**Files:**
- Create: `crates/savebridge-sync/Cargo.toml`, `src/lib.rs`, `src/client.rs`, `src/find.rs`; `crates/savebridge-link/src/discovery.rs`
- Modify: `Cargo.toml` (`members`), `crates/savebridge-core/src/lib.rs`, `src/paths.rs`, `src/archive.rs`
- Test: `crates/savebridge-sync/tests/client.rs`, `crates/savebridge-sync/tests/find.rs`

**Interfaces:**
- Consumes: `Channel`, `Request`, `Response`, `Agent`, `FakeSwitch`.
- Produces:
  - En el núcleo: `pub fn check_paths<'a>(files: impl IntoIterator<Item = &'a str>, &Limits) -> Result<()>`, que aplica `is_safe` y `find_collision`; `pub fn inventory(folder: &Path, &Limits) -> Result<Option<Vec<FileEntry>>>`, que devuelve `None` si la carpeta no existe o no tiene archivos que cuenten y falla si cambia mientras se lee.
  - `pub enum SyncError { Link(LinkError), Core(savebridge_core::Error), Io(std::io::Error), State(String) }`
  - `pair(addr: SocketAddr, &Identity, code: &str, name: &str) -> Result<PairedConsole, SyncError>`, con `pub struct PairedConsole { pub key: Key, pub name: String }`
  - `Client::connect(addr: SocketAddr, &Identity, console: &Key, name: &str) -> Result<Client, SyncError>`; `saves(&mut self) -> Result<Vec<SaveInfo>, SyncError>`; `download(&mut self, &SaveId, into: &Path) -> Result<(u64, Option<Fingerprint>), SyncError>`; `replace(&mut self, &SaveId, expected: Option<Fingerprint>, from: &Path) -> Result<(u64, Fingerprint), SyncError>`
  - `folder_listing(&Path) -> Result<Listing, SyncError>`
  - `discovery::query(nonce: [u8; 8]) -> Vec<u8>` = `b"SBQ1"` + nonce; `discovery::answer(query: &[u8], own: &Key) -> Option<Vec<u8>>` = `b"SBA1"` + nonce + 8 primeros bytes de SHA-256 de la clave; `discovery::matches(answer: &[u8], nonce: [u8; 8], console: &Key) -> bool`
  - `search(local: &[IpAddr], to: (&str, u16), console: &Key, rounds: u32) -> Option<IpAddr>`, con 200 ms de espera por dirección; `find(console: &Key) -> Option<IpAddr>`, que la llama con todas las direcciones del PC, `255.255.255.255:28745` y 5 rondas; y `random(&mut [u8])`

- [ ] **Step 1: Pruebas que fallan:**
  - `client.rs`: `pairs_and_reconnects`; `download_matches_the_console`; `replace_matches_the_folder`; `empty_folders_are_copied`; `local_files_stay_here`.
  - `unsafe_names_write_nothing` con `../x`, `CON`, `a:b`, y con `A` junto a `a`: error, y la carpeta superior queda igual.
  - `download_fails_if_the_save_changes`: `play` durante la lectura da `Refused(Changed)`.
  - `different_version_is_reported`: un agente con versión 2 da `Protocol` antes de leer partidas.
  - `find.rs`: `uses_every_address`; `ignores_answers_from_other_consoles`; `ignores_old_nonce`; `ends_without_an_answer`.
- [ ] **Step 2:** `cargo test -p savebridge-sync`. Expected: FAIL, falta `Client`.
- [ ] **Step 3:** Implementar. La búsqueda sale por todas las direcciones IPv4 y el azar es `BCryptGenRandom`; ambos se adaptan de `switch/probe/crypto/src/peer.rs` y `src/bin/peer.rs`. `download` valida todas las rutas antes de crear nada y exige que `into` esté vacía.
- [ ] **Step 4:** `cargo test --locked`. Expected: PASS, incluidas las 37 pruebas anteriores.
- [ ] **Step 5:** Commit: `Add PC client and console search`.

### Task 5: Decidir y recordar

**Files:**
- Create: `crates/savebridge-sync/src/decide.rs`, `src/state.rs`
- Test: `crates/savebridge-sync/tests/decide.rs`, `crates/savebridge-sync/tests/state.rs`

**Interfaces:**
- Consumes: `Fingerprint`, `SaveId`, `SyncError`.
- Produces:
  - `pub enum Side { Pc, Switch }`, `pub enum Decision { Nothing, InSync, Copy { from: Side }, Ask }`
  - `decide(pc: Option<Fingerprint>, switch: Option<Fingerprint>, shared: Option<Fingerprint>) -> Decision`
  - `pub struct Choice { pub keep: Side, pub pc: Fingerprint, pub switch: Fingerprint }`
  - `pub struct GameState { pub shared: Option<Fingerprint>, pub switch: Option<(u64, Fingerprint)>, pub choice: Option<Choice> }` (`switch` es número de confirmación y huella)
  - `State::load(path: &Path) -> Result<State, SyncError>`, `get(&SaveId) -> GameState`, `set(&mut self, &SaveId, GameState) -> Result<(), SyncError>`

- [ ] **Step 1: Pruebas que fallan.** `decision_table`, con `A`, `B` y `C` distintas:

| PC | Switch | Compartida | Resultado |
|---|---|---|---|
| — | — | cualquiera | `Nothing` |
| A | — | cualquiera | `Copy { from: Pc }` |
| — | A | cualquiera | `Copy { from: Switch }` |
| A | A | cualquiera | `InSync` |
| B | A | A | `Copy { from: Pc }` |
| A | B | A | `Copy { from: Switch }` |
| B | C | A | `Ask` |
| A | B | — | `Ask` |

  En `state.rs`: `remembers_after_restart`; `missing_file_is_empty`; `damaged_file_is_set_aside`: el estado queda vacío y el archivo se conserva como `state.json.damaged`; `newer_format_is_an_error`: `version: 2` da `State` y no se modifica el archivo; `interrupted_write_keeps_the_old_state`.
- [ ] **Step 2:** `cargo test -p savebridge-sync --test decide --test state`. Expected: FAIL, falta `decide`.
- [ ] **Step 3:** Implementar. `state.json` lleva `version: 1` y se escribe en un archivo aparte, se sincroniza y se renombra.
- [ ] **Step 4:** Repetir. Expected: PASS.
- [ ] **Step 5:** Commit: `Decide which save to keep`.

### Task 6: Sincronizar

**Files:**
- Create: `crates/savebridge-sync/src/engine.rs`
- Modify: `crates/savebridge-core/src/transaction.rs`, `src/history.rs`, `src/lib.rs`
- Test: `crates/savebridge-sync/tests/engine.rs`, `crates/savebridge-core/tests/restore.rs`

**Interfaces:**
- Consumes: `Client`, `State`, `decide`, `Choice`, `inventory`, `receive_titles`, `recover`, `list_versions`.
- Produces:
  - En el núcleo: `receive_titles_keeping(archive, resolve, state_root, keep: VersionKind) -> Result<Receipt>`. El tipo se guarda en el diario, con `Previous` por defecto para los diarios antiguos, y se respeta al recuperarse. `receive_titles` sigue igual.
  - `pub struct Game { pub name: &'static str, pub switch_title: u64, pub emulator_title: u64 }` y `pub const GAMES: &[Game]`, con Pokémon Pokopia: `0x0100289584648000` y `0x0400A3A01EE4C000`
  - `pub struct Link { pub game: &'static Game, pub user: [u8; 16], pub pc_folder: PathBuf }`
  - `Engine::new(data: PathBuf, links: Vec<Link>, emulator_open: Box<dyn Fn() -> bool>) -> Result<Engine, SyncError>`
  - `sync(&mut self, &mut Client) -> Result<Vec<(SaveId, Outcome)>, SyncError>`; `choose(&mut self, &SaveId, Choice) -> Result<(), SyncError>`; `versions(&self, &SaveId, Side) -> Result<Vec<Version>, SyncError>`
  - `pub enum Outcome { Nothing, InSync, Moved { to: Side }, Ask { pc: Fingerprint, switch: Fingerprint }, Waiting(Wait), CreateOnConsole, TooBig, Failed(String) }`, `pub enum Wait { GameOpen, EmulatorOpen, Changed }`

La copia de la consola vive en `<data>/switch/<título>-<usuario>/save` y sus versiones, en el historial que el núcleo crea al lado. Para cada juego:

1. Con el emulador abierto, `Waiting(EmulatorOpen)` sin leer nada.
2. Si el juego no está en `saves()`, `CreateOnConsole`.
3. Si el número de confirmación y la huella de la copia coinciden con lo recordado, no se vuelve a leer. Si no, se descarga a una carpeta temporal y se instala como copia con el núcleo.
4. Se aplica la elección pendiente si las dos huellas siguen siendo las que vio el usuario; si no, se descarta. Sin elección, `decide`.
5. **PC → Switch:** `replace` con la huella de la copia como `expected`. Se apunta como compartida solo si la huella devuelta es la del PC. Después se actualiza la copia.
6. **Switch → PC:** se comprueba otra vez que el emulador está cerrado y que la partida del PC no ha cambiado; se instala con el núcleo.
7. Al instalar encima de la partida descartada en una elección se usa `VersionKind::Conflict`. La elección se borra al final, así que un corte no pierde ese dato.

`recover` se ejecuta al crear `Engine` y antes de cada `sync`. Un error de red termina `sync`; cualquier otro solo afecta a su juego.

- [ ] **Step 1: Pruebas que fallan** en `restore.rs`: `kept_as_conflict_is_not_pruned` (después de 7 sustituciones más sigue ahí) y `conflict_kind_survives_recovery`.
- [ ] **Step 2: Pruebas que fallan** en `engine.rs`:
  - `pc_progress_reaches_the_switch` y `switch_progress_reaches_the_pc`; repetir da `InSync` y no transfiere nada.
  - `playing_twice_on_the_pc_is_not_a_conflict`: PC → Switch, jugar en PC otra vez y sincronizar da `Moved { to: Switch }`.
  - `both_changed_asks_and_touches_nothing`; `first_time_different_asks`; `lost_state_asks`.
  - `choosing_keeps_the_other_save` en los dos sentidos: `versions` contiene la descartada como `Conflict`.
  - `old_choice_is_ignored`: jugar después de elegir vuelve a dar `Ask`.
  - `missing_save_is_filled_in` en los dos sentidos; `missing_console_space_is_reported`.
  - `emulator_open_waits`; `emulator_opened_meanwhile_waits`; `game_open_waits`; `playing_meanwhile_waits` da `Waiting(Changed)`.
  - `bad_names_only_fail_that_game`: con dos juegos, el otro termina en `Moved`.
  - `console_save_is_backed_up_before_replacing`: si `replace` falla, la copia ya tiene la partida de la consola.
  - `keeps_five_versions_of_each_side`.
- [ ] **Step 3:** `cargo test -p savebridge-core --test restore` y `cargo test -p savebridge-sync --test engine`. Expected: FAIL en las dos.
- [ ] **Step 4:** Implementar.
- [ ] **Step 5:** `cargo test --locked`. Expected: PASS.
- [ ] **Step 6:** Commit: `Synchronize saves in both directions`.

### Task 7: Cortar en todas partes

**Files:**
- Test: `crates/savebridge-sync/tests/cuts.rs`
- Create: `docs/SYNC-PROTOCOL.md`
- Modify: `README.md`, `docs/SECURITY.md`

**Interfaces:**
- Consumes: todo lo anterior. `cuts.rs` pone entre PC y agente un intermediario TCP que corta la conexión tras reenviar `n` registros, contando los dos sentidos.

- [ ] **Step 1: Pruebas** en `cuts.rs`, para una partida de 3 archivos y 200 KiB:
  - `cut_after_every_record`: para cada `n` desde 0 hasta que termina sin cortarse, en los dos sentidos y con una elección pendiente. Tras cada corte, cada lado tiene exactamente la partida antigua o la nueva. Tras otra sincronización sin cortes, los dos son iguales y la partida sustituida está en `versions`.
  - `console_stops_before_and_after_commit`: con cada `ReplaceFault`, el mismo resultado.
  - `cut_while_pairing_can_be_repeated`: para cada `n`, un código nuevo permite emparejar.
- [ ] **Step 2:** `cargo test -p savebridge-sync --test cuts`. Expected: PASS. Comprobar que la prueba detecta fallos: quitar temporalmente la comprobación de `expected` y, aparte, apuntar la compartida antes de `Replaced`. Expected: con cada cambio falla alguna prueba. Deshacer los dos.
- [ ] **Step 3:** Escribir `docs/SYNC-PROTOCOL.md`: emparejamiento, registros, mensajes, límites y qué no protege. La clave de la consola se puede copiar de la tarjeta SD, y alguien en la red puede gastar un código de emparejar, pero no usarlo. Actualizar `SECURITY.md` y `README.md` indicando que aún no funciona en una consola.
- [ ] **Step 4:** Ejecutar a la vez `cargo test --locked`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo fmt --check`, la compilación para la consola y las pruebas de Python. Expected: todo pasa.
- [ ] **Step 5:** Commit: `Test connection cuts at every step`.

## Al terminar

Una revisión independiente de toda la rama y una sola pasada de correcciones. Después, el paso 3: app de PC con Fritchii y la interfaz aprobada.
