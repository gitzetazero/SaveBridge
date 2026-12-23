# Prueba en la consola Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Responder en una Switch real a las siete dudas del diseño antes de construir la sincronización automática.

**Architecture:** Un programa desechable, `switch/probe/`, con dos partes: una app que se abre a mano y un módulo en segundo plano. El cifrado está en una biblioteca Rust sin sistema operativo, enlazada desde C con `libnx`. GitHub Actions compila todo y el usuario copia el resultado a la tarjeta SD.

**Tech Stack:** C con devkitA64 y libnx (imagen `devkitpro/devkita64:20260219`), Rust 1.100.1 para `aarch64-unknown-none`, `snow` 0.10.3, GitHub Actions.

**Spec:** `docs/superpowers/specs/2026-12-23-sincronizacion-automatica-design.md`

Este plan cubre solo el paso 1 del orden de trabajo del diseño. Los pasos 2 a 6 tendrán su propio plan cuando se conozcan los resultados.

## Global Constraints

- Nunca escribir en la partida de un juego. Las pruebas de escritura usan una partida propia, con el identificador `0x0500536176654272`.
- Abrir las partidas de juegos solo con `fsOpenReadOnlySaveDataFileSystem`.
- No modificar Atmosphère ni ningún archivo que ya exista en la tarjeta SD.
- El módulo se instala en `atmosphere/contents/4200000000005B01/` y se quita borrando esa carpeta.
- Los registros van a `sdmc:/switch/savebridge-probe/log.txt` y no incluyen identificadores de usuario, nombres de red, direcciones IP ni contenido de partidas.
- Cifrado: `Noise_XXpsk0_25519_ChaChaPoly_SHA256`.
- El código es desechable. Lo que valga se reescribe en el paso 2 con sus propias pruebas.
- Commits con la identidad pública `gitzetazero`, su correo noreply y `TZ=UTC`.

## Review Focus

1. Ya existe una partida con el identificador de prueba, de un intento anterior: se reutiliza o se borra solo si coinciden identificador y propietario (Tarea 3).
2. Se abre la app con un juego suspendido: informa del error al abrir la partida y sigue funcionando (Tarea 2).
3. La consola no tiene wifi al arrancar: el módulo sigue activo y apunta que no hubo red (Tarea 5).
4. El otro lado usa un código distinto o corta a mitad: la conexión se cierra y se puede volver a probar (Tarea 4).
5. La tarjeta SD está llena o no deja escribir el registro: la app lo muestra en pantalla y no hace la prueba de escritura (Tarea 3).

## Archivos

| Archivo | Para qué |
|---|---|
| `switch/probe/crypto/` | Biblioteca Rust `savebridge-probe-crypto`: cifrado, interfaz C y programa de PC `peer` |
| `switch/probe/app/source/main.c` | Menú y texto en pantalla |
| `switch/probe/app/source/saves.c`, `saves.h` | Listado, número de confirmación y apertura de partidas |
| `switch/probe/app/source/commit.c`, `commit.h` | Escritura en la partida de prueba |
| `switch/probe/app/source/net.c`, `net.h` | Descubrimiento y transferencia cifrada |
| `switch/probe/module/source/main.c` | Módulo en segundo plano |
| `switch/probe/common/log.c`, `log.h` | Registro compartido |
| `.github/workflows/probe.yml` | Compilación y archivo descargable |
| `docs/SWITCH-PROBE.md` | Instrucciones y resultados |

`switch/probe/crypto` se excluye del workspace de `Cargo.toml`, para que `cargo test` en la raíz no cambie.

---

### Task 1: Compilar una app de Switch con Rust dentro

**Files:**
- Create: `switch/probe/crypto/Cargo.toml`, `switch/probe/crypto/src/lib.rs`, `switch/probe/app/Makefile`, `switch/probe/app/source/main.c`, `switch/probe/common/log.c`, `switch/probe/common/log.h`, `.github/workflows/probe.yml`
- Modify: `Cargo.toml` (`exclude = ["switch/probe/crypto"]`)

**Interfaces:**
- Produces: `uint32_t sbp_version(void)`, que devuelve `1`; `bool log_open(void)`; `bool log_line(const char *fmt, ...)`. El artefacto se llama `savebridge-probe` y contiene `switch/savebridge-probe.nro`.

- [ ] **Step 1: Crear la biblioteca Rust.** `crate-type = ["staticlib", "rlib"]`; `no_std` con `alloc` salvo con la característica `std`. En la consola, el asignador llama a `memalign` y `free` de C, y un `panic` llama a `abort`.
- [ ] **Step 2: Crear la app.** Muestra en pantalla `SaveBridge probe`, el valor de `sbp_version()` y si el registro se puede escribir. **+** sale.
- [ ] **Step 3: Crear el flujo.** Se ejecuta con `workflow_dispatch` y en pull requests que toquen `switch/probe/**` o el propio flujo. Permisos `contents: read`, acciones fijadas por hash e imagen fijada como `devkitpro/devkita64@sha256:1fc388c3a0d34bd2045a6dadcb1020e069d5f876a187fd705de14b4440c00282`. Compila la biblioteca con `cargo build --release --target aarch64-unknown-none` y `RUSTFLAGS="-C relocation-model=pic"`, y después ejecuta `make`.
- [ ] **Step 4: Comprobar.** Run: `cargo test --locked` en la raíz. Expected: los mismos 37 tests pasan. En GitHub: el trabajo termina bien y el artefacto contiene el `.nro`.
- [ ] **Step 5: Commit.** `Add Switch probe build with a Rust library`

### Task 2: Leer partidas sin tocarlas

**Files:**
- Create: `switch/probe/app/source/saves.c`, `switch/probe/app/source/saves.h`
- Modify: `switch/probe/app/source/main.c`

**Interfaces:**
- Consumes: `log_line`
- Produces: `Result saves_list(FsSaveDataInfo *out, size_t max, size_t *count)`; `Result saves_extra(const FsSaveDataInfo *info, FsSaveDataExtraData *out)`; `Result saves_try_open(const FsSaveDataInfo *info)`, que abre en solo lectura y cierra

- [ ] **Step 1: Implementar las tres funciones.** `saves_list` devuelve solo partidas de tipo cuenta.
- [ ] **Step 2: Añadir la pantalla «Partidas».** Muestra el identificador del juego, tamaño, registro y número de confirmación. **A** apunta en el registro esos datos, el resultado de `saves_try_open` y si `pmdmntGetApplicationProcessId` encuentra un juego. Un error se muestra en hexadecimal y no cierra la app.
- [ ] **Step 3: Comprobar que no puede escribir.** Run: `grep -nE "fsOpenSaveDataFileSystem\(|fsdevMountSaveData\(|fsFsCommit|fsdevCommitDevice" switch/probe/app/source/saves.c`. Expected: sin resultados.
- [ ] **Step 4: Compilar en GitHub.** Expected: correcto.
- [ ] **Step 5: Commit.** `Read save commit IDs in the Switch probe`

### Task 3: Comprobar que una partida se sustituye de una sola vez

**Files:**
- Create: `switch/probe/app/source/commit.c`, `switch/probe/app/source/commit.h`
- Modify: `switch/probe/app/source/main.c`

**Interfaces:**
- Consumes: `log_line`
- Produces: `Result commit_prepare(AccountUid uid)`; `Result commit_replace(uint8_t fill, bool commit)`; `int commit_check(void)`, que devuelve el valor de relleno, `-1` si hay mezcla o falta algo y `-2` si no se puede leer; `Result commit_remove(void)`

- [ ] **Step 1: Implementar la partida de prueba.** `commit_prepare` crea una partida de 64 MB con registro de 32 MB, identificador y `owner_id` `0x0500536176654272`. Si ya existe, comprueba ambos valores y la reutiliza. `commit_remove` los comprueba de nuevo y borra por el `save_data_id` encontrado; si no coinciden, no borra nada.
- [ ] **Step 2: Implementar la sustitución.** Borra el contenido y escribe siete archivos que suman 8.314.915 bytes, todos con el byte `fill`. Con `commit = true` confirma una sola vez al final. Con `false` cierra sin confirmar.
- [ ] **Step 3: Añadir las pruebas al menú.** Si el registro no se puede escribir, quedan desactivadas.
  1. **Normal:** sustituye con `0xA1`, confirma y espera `commit_check() == 0xA1`. Apunta el tiempo y el número de confirmación antes y después.
  2. **Sin confirmar:** sustituye con `0xB2` sin confirmar, vuelve a abrir y espera `0xA1`.
  3. **Apagón:** escribe `0xC3` sin confirmar y muestra «Mantén pulsado el botón de encendido hasta que se apague». Al abrir de nuevo la app se espera `0xA1`.
  4. **Limpiar:** borra la partida de prueba y comprueba que ya no aparece en `saves_list`.
- [ ] **Step 4: Compilar en GitHub.** Expected: correcto.
- [ ] **Step 5: Commit.** `Test atomic save replacement on a probe-owned save`

### Task 4: Conectar PC y Switch con cifrado

**Files:**
- Modify: `switch/probe/crypto/src/lib.rs`, `switch/probe/crypto/Cargo.toml`, `switch/probe/app/source/main.c`
- Create: `switch/probe/crypto/src/bin/peer.rs`, `switch/probe/crypto/include/sbp.h`, `switch/probe/app/source/net.c`, `switch/probe/app/source/net.h`
- Test: `switch/probe/crypto/tests/handshake.rs`

**Interfaces:**
- Produces, en Rust: `Session::initiator(code: &str, rng: fn(&mut [u8])) -> Result<Session, Error>`; `Session::responder(...)` con los mismos parámetros; `write(&mut self, plain: &[u8], out: &mut [u8]) -> Result<usize, Error>`; `read(&mut self, msg: &[u8], out: &mut [u8]) -> Result<usize, Error>`; `is_ready(&self) -> bool`
- Produces, en C: `sbp_responder_new`, `sbp_write`, `sbp_read`, `sbp_is_ready`, `sbp_free`; los errores son negativos
- En la red: UDP 28745 para encontrarse, TCP 28746 para la conexión. Cada mensaje lleva delante su longitud en 2 bytes, big-endian.

- [ ] **Step 1: Escribir los tests que fallan.**

```rust
#[test] fn same_code_exchanges_8_mb()        // lo recibido == lo enviado (8_314_915 bytes)
#[test] fn different_code_is_rejected()      // Err antes de is_ready()
#[test] fn altered_message_is_rejected()     // cambiar 1 bit => read() es Err
#[test] fn repeated_message_is_rejected()    // el mismo mensaje dos veces => el segundo es Err
#[test] fn truncated_handshake_is_an_error() // sin panic, is_ready() == false
#[test] fn codes_ignore_case_and_dashes()    // "ABCD-EFGH-JKMN-PQRS" == "abcdefghjkmnpqrs"
```

- [ ] **Step 2: Ejecutarlos.** Run: `cargo test --manifest-path switch/probe/crypto/Cargo.toml --features std`. Expected: FAIL, `Session` no existe.
- [ ] **Step 3: Implementar `Session`.** `snow` con `default-features = false` y `default-resolver`, `use-curve25519`, `use-chacha20poly1305`, `use-sha2`. El azar llega por `rng`; en la consola usa `randomGet`. La clave previa es SHA-256 del código normalizado. El código tiene 16 caracteres de un alfabeto de 32 sin `I`, `L`, `O` ni `U`.
- [ ] **Step 4: Repetir los tests.** Expected: 6 passed.
- [ ] **Step 5: Implementar la red.** La app muestra un código nuevo, responde a la búsqueda UDP y acepta una conexión. `peer <código>` busca la consola, conecta, envía 8.314.915 bytes, los recibe de vuelta y muestra `OK` y los tiempos. Espera máxima de 10 segundos por lectura. Tras un fallo, la app descarta el código y muestra otro.
- [ ] **Step 6: Añadir los tests y el programa `peer.exe` al flujo de GitHub**, en un trabajo de Windows. Expected: todo correcto.
- [ ] **Step 7: Commit.** `Add encrypted transfer to the Switch probe`

### Task 5: Módulo en segundo plano

**Files:**
- Create: `switch/probe/module/Makefile`, `switch/probe/module/module.json`, `switch/probe/module/source/main.c`
- Modify: `.github/workflows/probe.yml`

**Interfaces:**
- Consumes: `log_line`, las funciones `sbp_*`
- Produces: `atmosphere/contents/4200000000005B01/exefs.nsp` y `flags/boot2.flag`, en un artefacto aparte llamado `savebridge-probe-module`

- [ ] **Step 1: Medir la red.** Al arrancar y en cada salida del reposo (`PscPmState_Awake`), apunta los milisegundos hasta tener wifi. Consulta cada 500 ms durante 60 segundos como máximo. Si no hay red apunta `network: none` y sigue activo.
- [ ] **Step 2: Medir la memoria.** Apunta el total y el uso de `PhysicalMemorySystemInfo_System` antes y después de reservar 1 MB y completar un cifrado de prueba entre dos sesiones propias. Repite la medida con un juego abierto.
- [ ] **Step 3: Probar un aviso.** Cuando hay red, muestra durante 3 segundos un rectángulo con el texto `SaveBridge` en una capa propia de `vi`, y después libera la capa. Si falla, apunta el error y continúa.
- [ ] **Step 4: Asegurar que no bloquea el arranque.** Ningún error llama a `fatalThrow` ni a `diagAbortWithResult`; el módulo termina. Run: `grep -nE "fatalThrow|diagAbort" switch/probe/module/source/main.c`. Expected: sin resultados.
- [ ] **Step 5: Compilar en GitHub.** Expected: el artefacto contiene solo esos dos archivos.
- [ ] **Step 6: Commit.** `Add background module to the Switch probe`

### Task 6: Probar en la consola y cerrar las dudas

**Files:**
- Create: `docs/SWITCH-PROBE.md`
- Modify: `docs/superpowers/specs/2026-12-23-sincronizacion-automatica-design.md`

- [ ] **Step 1: Escribir las instrucciones.** Primero, copia de seguridad en el PC de las partidas y de la tarjeta SD. Usar emuMMC si existe. Primero solo la app; el módulo se instala después, por separado. Incluye cómo quitarlo todo desde el PC si la consola no arranca.
- [ ] **Step 2: El usuario hace las pruebas de la app.**
  - Número de confirmación: abrir y cerrar un juego sin guardar, y luego guardando.
  - Abrir una partida con su juego suspendido.
  - Las cuatro pruebas de la Tarea 3.
  - `peer` tres veces, y una con el código mal escrito.
- [ ] **Step 3: El usuario instala el módulo y hace sus pruebas.** Encender, tres ciclos de reposo, abrir un juego y arrancar una vez sin wifi.
- [ ] **Step 4: Decidir con estos criterios.**

| Duda | El diseño sigue igual si | Si no |
|---|---|---|
| Número de confirmación | Cambia siempre que se guarda | Releer la partida cada vez; la huella decide |
| Juego abierto | Se puede detectar | Detener y rediseñar esa protección |
| Confirmación única | Las pruebas 1 a 3 dan lo esperado | Detener y rediseñar la sustitución |
| Red | Lista en 15 segundos o menos | Avisar de una espera mayor |
| Memoria | Quedan al menos 4 MB libres con un juego abierto | Abrir el proceso solo al sincronizar |
| Avisos | El texto se ve y el juego sigue bien | Llevar los avisos al PC y replantear el de «no encuentro el PC» |
| Rust con `libnx` | Cifra 8 MB sin errores | Usar una biblioteca C de Noise en la consola |

- [ ] **Step 5: Anotar resultados.** En `docs/SWITCH-PROBE.md`, sin datos personales, y corregir el diseño donde haga falta.
- [ ] **Step 6: Limpiar.** Borrar la partida de prueba desde la app, y la app y el módulo de la tarjeta SD.
- [ ] **Step 7: Commit.** `Record Switch probe results`
