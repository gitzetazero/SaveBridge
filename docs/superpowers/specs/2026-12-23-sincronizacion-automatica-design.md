# Sincronización automática entre Switch y PC

Fecha: 2026-12-23. Estado: **aprobado el 2026-12-23**. Nada de esto está programado todavía.

## Para qué

Abrir un juego en la Switch o en el PC y continuar siempre por la última partida, sin mover
archivos ni pulsar nada. Ejemplo: desbloqueas a Charmander en el PC, enciendes la Switch y
Charmander está ahí. Al revés, igual.

SaveBridge es para su autor y también para otras personas, así que tiene que poder instalarse y
entenderse sin ayuda.

## Objetivos

- Sincronizar en segundo plano, en los dos sentidos.
- Hablar directamente entre Switch y PC, dentro de la red local.
- Cifrar todo y aceptar solo aparatos emparejados.
- No perder nunca una partida: toda la que se sustituye queda guardada antes.
- Molestar lo mínimo: una sola pregunta posible y avisos solo cuando sirven.

## Requisito añadido: interfaz y marca

Pedido por el usuario el 2026-12-23, después de aprobar este diseño. Tiene su propio
[diseño](2026-12-23-interfaz-y-marca-design.md).

- La app de Switch tendrá interfaz gráfica, parecida al menú de la propia consola, para que parezca
  una app del sistema.
- La app de PC también tendrá interfaz gráfica.
- SaveBridge necesita una marca propia.

## Fuera de alcance

- Nube, cuentas, servidores o cualquier otro intermediario.
- Sincronizar fuera de casa.
- Combinar dos partidas en una.
- Sincronizar entre dos consolas o entre dos PC.
- Emuladores distintos de Fritchii en la primera versión.

## Qué sería un fracaso

- Perder progreso, aunque sea una vez.
- Seguir jugando con una partida antigua sin saberlo cuando SaveBridge podía avisar.
- Que cerrar un juego provoque preguntas o avisos.
- Que una actualización de Atmosphère impida arrancar la consola por culpa de SaveBridge.

## Cómo se comporta

**El aparato que enciendes recibe la partida del otro si es más nueva.** Cerrar un juego no
provoca nada visible, porque no se sabe dónde se jugará después.

| Situación | Resultado |
|---|---|
| Juegas en PC y luego otra vez en PC | Nada |
| Juegas en PC y enciendes la Switch | La Switch recibe la partida del PC |
| La Switch la recibe, pero vuelves a jugar en PC | Nada; la próxima vez recibirá la más nueva |
| Juegas en Switch y enciendes el PC, con la consola encendida | El PC recibe la partida de la Switch |
| Has avanzado en los dos lados | Pregunta cuál usar y guarda la otra |

Avisos:

- **Partida pasada:** «Pokopia ya está en tu Switch. Puedes apagar el PC.» O al revés.
- **La Switch no encuentra el PC:** aviso discreto de que no ha podido comprobar si hay una
  partida más nueva. Se puede jugar igualmente.
- **El PC no encuentra la Switch:** solo cambia el icono junto al reloj. Un aviso en cada
  arranque molestaría.
- **Avance en los dos lados:** la pregunta aparece en el PC y no caduca. Mientras no se
  responde, no se toca ninguna partida.

Límites que hay que explicar al usuario:

- Los dos aparatos tienen que coincidir encendidos y en la misma red unos segundos. La consola
  en reposo no tiene conexión.
- Solo se pasa lo que se haya guardado dentro del juego.
- Una partida no se sustituye con su juego abierto, aunque la consola esté en reposo.
- Al encender la consola hay que esperar unos segundos antes de abrir el juego.
- Si el PC se apaga antes de encender la Switch, la consola no puede saber que allí había una
  partida más nueva.

## Formas consideradas de construirlo

1. **Dos aplicaciones completas, una por aparato.** Cada una decide, guarda historial y resuelve
   conflictos. Hay que escribir y probar dos veces lo más delicado, y la parte de la consola es la
   más difícil de probar.
2. **Interceptar el inicio del juego en la Switch**, como hace
   [NXSync](https://github.com/Daedalus9/NXSync). Da la mejor garantía, pero modifica `dmnt`, una
   pieza interna de Atmosphère, y exige versiones exactas.
3. **El PC dirige y la Switch solo obedece. Elegida.** El usuario pidió la forma más eficiente de
   desarrollar la idea. El PC siempre participa en una sincronización, así que toda la lógica puede
   vivir allí. La consola lleva un agente pequeño.

También se descartaron la nube, un aparato siempre encendido y encender el PC por la red: el
usuario no quiere intermediarios, y lo último depende de cada placa base.

## Diseño

```text
PC (Rust)                                      Switch
┌──────────────────────────────┐   cifrado   ┌─────────────────────────┐
│ Icono junto al reloj, avisos │             │ Agente en segundo plano │
│ Decide qué partida vale      │ ──────────► │  · listar partidas      │
│ Historial y recuperación     │  el PC      │  · leer una partida     │
│ Adaptador de Fritchii        │  se conecta │  · sustituirla entera   │
└──────────────────────────────┘             └─────────────────────────┘
```

### Cómo decide

El PC recuerda, para cada juego, la huella SHA-256 de la última partida que ambos compartieron.

| PC | Switch | Acción |
|---|---|---|
| Iguales entre sí | | Nada; se apunta como compartida |
| Ha cambiado | Igual que la compartida | PC → Switch |
| Igual que la compartida | Ha cambiado | Switch → PC |
| Ha cambiado | Ha cambiado | Preguntar |
| No hay compartida y son distintas | | Preguntar |

- **No se usan fechas**, porque los relojes pueden estar mal.
- Los archivos propios de cada aparato (`.yuzu_save_size`, `.nx_save_meta.bin`) no cuentan.
- Una partida que falta nunca sustituye a una que existe. Si falta en un lado, se copia allí la
  otra. Si la consola aún no tiene espacio creado para el juego, se pide abrirlo una vez.
- Si el PC pierde sus datos, vuelve a preguntar. No adivina.

### Sustituir una partida

**En el PC** se usa el núcleo que ya existe: prepara, verifica, cambia, y se recupera de un corte.

**En la Switch:**

1. El PC lee la partida actual de la consola, la verifica y la guarda en su historial.
2. El agente recibe la nueva completa en la tarjeta SD y comprueba sus huellas.
3. Justo antes de escribir, comprueba que el juego está cerrado y que la partida actual sigue
   siendo la que guardó el PC. Si no, lo deja para más tarde sin tocar nada.
4. La escribe y la confirma en **un solo paso**.
5. La vuelve a leer y el PC comprueba el resultado. Solo entonces se apunta como compartida.

Si la conexión se corta después del paso 4, la siguiente sincronización ve que las dos partidas ya
son iguales y lo apunta entonces.

La Switch guarda los cambios en un registro y no los aplica hasta confirmarlos. Si se corta antes,
queda la partida anterior. En la consola probada, Pokopia reserva 64 MB para la partida y 32 MB
para el registro, y las partidas vistas ocupan entre 4 y 8 MB, así que deberían caber en una sola
confirmación. Si una no cabe, la primera versión no la sustituye y lo dice.

Se conservan las últimas 5 versiones de cada juego y aparato en el PC. Las descartadas en un
conflicto no se borran solas. Recuperar una versión es elegirla en una lista.

### Saber si algo ha cambiado

- **PC:** al cerrarse Fritchii y al arrancar SaveBridge se calcula la huella. Con Fritchii abierto
  no se escribe.
- **Switch:** cada partida tiene un número de confirmación que debería cambiar al guardar. El
  agente lo consulta y solo relee la partida si es distinto. La huella tiene la última palabra.

### Encontrarse y conectarse

- El PC pregunta por la red cada pocos segundos y la Switch emparejada responde. Encontrarse no da
  ningún permiso.
- El PC inicia siempre la conexión, así que no hay que abrir un puerto en el cortafuegos de Windows.

### Seguridad

- **Emparejar, una vez:** la consola muestra un código de 16 caracteres y se escribe en el PC. Vale
  para un solo intento y caduca a los dos minutos. Es largo a propósito: uno corto se podría
  adivinar a partir del tráfico grabado.
- Después, cada aparato recuerda la clave pública del otro y rechaza a los demás.
- **Cifrado:** protocolo Noise con la biblioteca [`snow`](https://github.com/mcginty/snow). Está
  escrita en Rust y su documentación indica que funciona sin sistema operativo. No ha recibido
  ninguna auditoría formal, y hay que decirlo. No se inventa criptografía propia.
- La clave del PC se protege con la cuenta de Windows. La de la consola queda en la tarjeta SD, y
  quien tenga la tarjeta podría copiarla. Hay que decirlo.
- El protocolo antiguo sin cifrar no se incluye en la versión publicada.
- El agente limita tamaños y tiempos, y solo da acceso a los juegos activados.

### Identificar juegos y perfiles

Un mismo juego puede tener identificadores distintos. El PC guarda una tabla de equivalencias
comprobadas, que empieza con Pokopia. Al configurar se elige qué usuario de la Switch corresponde a
qué perfil de Fritchii.

### Lenguaje

Todo lo posible en Rust. El protocolo, el cifrado y las comprobaciones van en un módulo compartido
por los dos lados. En la consola, una capa pequeña en C sobre `libnx` da acceso a las partidas y a
la red. El soporte de Rust para Switch es de nivel 3, sin pruebas automáticas, y por eso no se
apoya todo en él.

## Orden de trabajo

1. **Prueba en la consola.** Un programa desechable responde a las dudas de abajo. Si alguna
   respuesta es mala, el diseño se corrige antes de invertir más.
2. **Protocolo cifrado y decisiones**, con una Switch simulada en el PC. Permite probar cortes y
   conflictos sin arriesgar partidas.
3. **App de PC** con adaptador de Fritchii, historial y avisos.
4. **Agente de Switch como app normal**, abierto a mano. Primera sincronización real, con un juego
   cuya partida no importe y después con Pokopia.
5. **Agente en segundo plano.**
6. **Publicación:** instalador, guía y textos en español e inglés.

Cada paso se puede usar o comprobar por sí solo. A partir del 4 ya no hace falta JKSV.

## Dudas que resuelve la prueba en la consola

- ¿El número de confirmación cambia cada vez que se guarda, y solo entonces?
- ¿Qué pasa al abrir una partida con su juego abierto o suspendido?
- ¿Una partida de 8 MB entra en una sola confirmación, y un corte deja la anterior intacta?
- ¿Cuánto tarda la red en estar lista al encender y al salir del reposo?
- ¿Cuánta memoria necesita el agente con cifrado, y cuánta queda libre para él?
- ¿Cómo puede mostrar avisos sin depender de otros complementos?
- ¿Funciona el módulo de Rust enlazado con `libnx`?

Si no se pueden mostrar avisos en la consola, los de la Switch saldrían en el PC, salvo el de no
encontrar el PC, que habría que replantear.

## Queda a criterio de quien lo construya

Biblioteca gráfica del PC, formato de los mensajes, dónde se guardan los datos en Windows y cada
cuánto se buscan los aparatos.

## Cómo se comprueba

- Pruebas automáticas de cada fila de la tabla de decisiones.
- Cortes simulados en cada paso de una sustitución: siempre queda una partida completa.
- Rechazo de aparatos no emparejados, códigos usados o caducados y mensajes repetidos o alterados.
- En hardware: los dos sentidos, reposo, juego abierto, apagado a mitad y pérdida de wifi.
- Solo se anuncia como compatible lo probado en un juego y un emulador concretos.
