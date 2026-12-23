# Prueba en la Switch

Programa desechable que responde a las dudas del
[diseño de la sincronización](superpowers/specs/2026-12-23-sincronizacion-automatica-design.md).
**No es SaveBridge** y no sirve para pasar partidas.

Estado: la app se ha probado en una consola. Falta una parte del apartado A, un paso del D y el módulo.

## Qué toca y qué no

- Las partidas de los juegos solo se abren para leer.
- Las pruebas de escritura usan una partida propia, `0500536176654272`, que se borra al final.
- No cambia Atmosphère ni ningún archivo que ya esté en la tarjeta SD.
- El registro queda en `switch/savebridge-probe/log.txt`. No guarda usuarios, redes, direcciones IP
  ni códigos. De cada partida que inspecciones guarda el identificador del juego, el tamaño y la
  fecha del último guardado.

## Antes de empezar

1. Haz con JKSV una copia de las partidas que te importen y cópialas al PC.
2. Copia al PC la tarjeta SD, al menos las carpetas `atmosphere`, `config`, `switch` y, si
   existe, `emuMMC`.
3. Si tienes emuMMC, haz las pruebas ahí.
4. Comprueba que la consola tiene al menos 200 MB libres en su memoria interna y batería suficiente.

## Archivos

Se compilan en GitHub Actions, en el flujo «Switch probe», y se descargan de su última ejecución:

- `savebridge-probe`: la app de la consola.
- `savebridge-probe-pc`: `peer.exe`, para el PC.
- `savebridge-probe-module`: el módulo, para la segunda parte.

## Primera parte: la app

Copia `switch/savebridge-probe.nro` a la carpeta `switch` de la tarjeta. **No copies todavía el
módulo.** Abre la app desde el Homebrew Menu.

### A. Número de confirmación

Usa un juego en el que no te importe guardar.

1. En `Saves`, busca el juego y pulsa **A**. El registro apunta su número (`Commit`).
2. Abre el juego, no guardes nada y ciérralo. Vuelve a la app y pulsa **A** en el mismo juego.
3. Abre el juego, guarda y ciérralo. Vuelve y pulsa **A** otra vez.

### B. Juego abierto

1. Abre un juego y pulsa HOME sin cerrarlo.
2. Abre el Homebrew Menu **desde el Álbum**, para que el juego siga suspendido, y entra en la app.
3. Pulsa **A** en ese juego. Debe decir `Game open: yes`; apunta qué sale en `Open`.
4. Cierra el juego.

### C. Sustituir una partida

En orden, con ningún juego abierto:

1. `1 Replace the test save` debe decir `PASS`.
2. `2 Replace without committing` debe decir `PASS`.
3. `3 Power cut`: cuando lo pida, mantén pulsado el botón de encendido **hasta que la pantalla se
   quede en negro**, unos 15 segundos. Saldrá un menú: ignóralo, no elijas «Apagar» y sigue pulsando.
4. Enciende la consola, abre la app y elige `4 After a power cut`. Debe decir `PASS`.
5. `5 Power cut while committing`: espera unos segundos y corta la corriente igual que antes.
6. Enciende la consola y elige otra vez `4 After a power cut`. Debe decir `PASS`.
7. `6 Delete the test save` debe decir `PASS`.

Las pruebas 3 y 5 cortan la corriente mientras se escribe. Están pensadas para afectar solo a la
partida de prueba, pero ningún apagón forzado está libre de riesgo; por eso las copias van primero.
La 5 demuestra poco con un solo intento: el corte puede no coincidir con la confirmación.

### D. Transferencia cifrada

1. Entra en `Encrypted transfer`. Aparece un código.
2. En el PC, abre una terminal en la carpeta de `peer.exe` y ejecuta el comando que muestra la
   consola. Debe terminar con `OK`.
3. Repítelo tres veces. El código cambia en cada intento.
4. Hazlo una vez cambiando un número o una letra del código por un `7`, o por un `8` si ya era un `7`.
   Debe fallar en los dos lados y aparecer otro código.

Si no encuentra la consola, añade al final la dirección que se ve en pantalla.

## Segunda parte: el módulo

Solo si la primera ha ido bien. Con la consola apagada, copia la carpeta `atmosphere` del módulo a la
raíz de la tarjeta. Añade una carpeta nueva y no sustituye nada.

1. Enciende la consola con wifi y espera un minuto.
2. Ponla en reposo y despiértala tres veces, esperando medio minuto cada vez. Al volver la red debe
   verse un rectángulo azul con `SaveBridge` durante tres segundos.
3. Abre un juego que no te importe, sin nada pendiente de guardar, y espera 20 segundos. Debe verse el mismo aviso y el juego seguir bien.
4. Apaga, quita el wifi en los ajustes, enciende y espera un minuto. Después vuelve a activarlo.

## Si algo va mal

- **La consola no arranca o da un error al arrancar:** pon la tarjeta en el PC y borra la carpeta
  `atmosphere/contents/4200000000005B01`. Nada más.
- **No sale del reposo:** mantén pulsado el botón de encendido, y borra la misma carpeta.
- **La app da `FAIL` o un error:** no repitas la prueba. El registro tiene lo necesario.

## Al terminar

1. En la app, ejecuta `6 Delete the test save` si no lo has hecho.
2. Copia al PC `switch/savebridge-probe/log.txt`.
3. Borra de la tarjeta `switch/savebridge-probe.nro`, `switch/savebridge-probe` y
   `atmosphere/contents/4200000000005B01`.

## Resultados

### App, 2026-12-23

Switch 1 con Atmosphère. Una sola consola y una sola ejecución de cada corte.

| Prueba | Resultado |
|---|---|
| A. Número de confirmación | Leer y abrir el juego no lo cambian. **Falta comprobar que cambia al guardar en un juego**; en la partida de prueba sí cambió |
| B. Juego abierto | La partida del juego abierto da el error `0xe02` y no se puede leer. Las de los demás juegos sí |
| C. Sustituir 8 MB de una vez | PASS, en 276 ms |
| C. Escribir sin confirmar | PASS: queda la partida anterior |
| C. Corte de corriente al escribir | PASS: queda la partida anterior |
| C. Corte de corriente al confirmar | PASS: queda una partida completa. Con un solo intento es un indicio, no una demostración |
| D. Transferencia cifrada de 8 MB | PASS tres veces: ida y vuelta en unos 3 segundos |
| D. Código incorrecto | Falta probarlo en la consola |
| Rust enlazado con `libnx` | Funciona |

`Game open: yes` sale en todas las partidas porque indica si hay algún juego abierto, no cuál.

El PC no encontró la consola sin escribir su dirección: la búsqueda salía por un adaptador de red
virtual. Ahora pregunta por todos los adaptadores; falta confirmarlo con la consola.

### Módulo

Pendiente.
