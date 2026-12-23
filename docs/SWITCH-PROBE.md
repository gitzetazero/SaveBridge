# Prueba en la Switch

Programa desechable que responde a las dudas del
[diseño de la sincronización](superpowers/specs/2026-12-23-sincronizacion-automatica-design.md).
**No es SaveBridge** y no sirve para pasar partidas.

Estado: compila; pendiente de probar en una consola.

## Qué toca y qué no

- Las partidas de los juegos solo se abren para leer.
- Las pruebas de escritura usan una partida propia, `0500536176654272`, que se borra al final.
- No cambia Atmosphère ni ningún archivo que ya esté en la tarjeta SD.
- El registro queda en `switch/savebridge-probe/log.txt`. No guarda usuarios, redes, direcciones IP
  ni códigos. Sí guarda los identificadores de los juegos que inspecciones.

## Antes de empezar

1. Haz con JKSV una copia de las partidas que te importen y cópialas al PC.
2. Copia al PC la tarjeta SD, al menos las carpetas `atmosphere`, `config` y `switch`.
3. Si tienes emuMMC, haz las pruebas ahí.
4. Comprueba que la consola tiene al menos 200 MB libres en su memoria interna y batería suficiente.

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
3. `3 Power cut`: cuando lo pida, mantén pulsado el botón de encendido hasta que se apague.
4. Enciende la consola, abre la app y elige `4 After the power cut`. Debe decir `PASS`.
5. `5 Delete the test save` debe decir `PASS`.

La prueba 3 corta la corriente mientras se escribe. Está pensada para afectar solo a la partida de
prueba, pero ningún apagón forzado está libre de riesgo; por eso las copias van primero.

### D. Transferencia cifrada

1. Entra en `Encrypted transfer`. Aparece un código.
2. En el PC, abre una terminal en la carpeta de `peer.exe` y ejecuta el comando que muestra la
   consola. Debe terminar con `OK`.
3. Repítelo tres veces. El código cambia en cada intento.
4. Hazlo una vez con el código mal escrito. Debe fallar en los dos lados y aparecer otro código.

Si no encuentra la consola, añade al final la dirección que se ve en pantalla.

## Segunda parte: el módulo

Solo si la primera ha ido bien. Con la consola apagada, copia la carpeta `atmosphere` del módulo a la
raíz de la tarjeta. Añade una carpeta nueva y no sustituye nada.

1. Enciende la consola con wifi y espera un minuto.
2. Ponla en reposo y despiértala tres veces, esperando medio minuto cada vez. Al volver la red debe
   verse un rectángulo azul con `SaveBridge` durante tres segundos.
3. Abre un juego y espera 20 segundos. Debe verse el mismo aviso y el juego seguir bien.
4. Apaga, quita el wifi en los ajustes, enciende y espera un minuto. Después vuelve a activarlo.

## Si algo va mal

- **La consola no arranca o da un error al arrancar:** pon la tarjeta en el PC y borra la carpeta
  `atmosphere/contents/4200000000005B01`. Nada más.
- **No sale del reposo:** mantén pulsado el botón de encendido, y borra la misma carpeta.
- **La app da `FAIL` o un error:** no repitas la prueba. El registro tiene lo necesario.

## Al terminar

1. En la app, ejecuta `5 Delete the test save` si no lo has hecho.
2. Copia al PC `switch/savebridge-probe/log.txt`.
3. Borra de la tarjeta `switch/savebridge-probe.nro`, `switch/savebridge-probe` y
   `atmosphere/contents/4200000000005B01`.

## Resultados

Pendiente.
