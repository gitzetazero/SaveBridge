# Interfaz y marca

Fecha: 2026-12-23. Estado: **pendiente de aprobación**. Nada de esto está programado.

Completa el [diseño de la sincronización](2026-12-23-sincronizacion-automatica-design.md), que sigue
mandando en qué se sincroniza y cuándo. Los [bocetos](2026-12-23-interfaz-y-marca-bocetos.html) se
abren en un navegador.

## Para qué

SaveBridge trabaja solo. La interfaz sirve para emparejar los aparatos, comprobar de un vistazo que
la partida está al día, elegir si has avanzado en los dos lados y recuperar una versión anterior.
También tiene que dar confianza: la app de Switch debe parecer parte de la consola.

## Decidido por el usuario

- Las dos apps tienen interfaz gráfica.
- La de Switch se parece al menú de la consola, en el estilo «Inicio» de los bocetos.
- SaveBridge tiene marca propia: «Tarjeta», en verde.

Lo demás son propuestas de este documento.

## Fuera de alcance

- Tener SaveBridge abierto para que sincronice. La interfaz es opcional en el día a día.
- Historial y elección entre dos partidas en la consola: están en el PC.
- Un icono propio en el menú HOME. La app se abre desde el Homebrew Menu; el icono exigiría
  instalar otro paquete.
- Logotipos, sonidos, tipografías o imágenes de Nintendo dentro del proyecto.

## Marca

- **Símbolo:** una tarjeta de memoria cuyo hueco forma el arco de un puente. Un solo color, para que
  se distinga a 16 píxeles. Archivos: [símbolo](../../../assets/brand/mark.svg) e
  [icono](../../../assets/brand/icon.svg).
- **Nombre:** «SaveBridge», junto y con dos mayúsculas.
- **Colores:** verde `#0B6E69` sobre fondo claro y `#8FD6CD` sobre fondo oscuro. Ámbar solo para lo
  que necesita una decisión. El estado se dice siempre también con palabras.
- **Tono:** frases cortas que dicen qué ha pasado y qué hacer. Sin tecnicismos.

## App de Switch

```text
 [icono] SaveBridge                              ● PC conectado   18:45

  Pokémon Pokopia
 ┏━━━━━━━━━━━┓ ┌───────────┐ ┌─ ─ ─ ─ ─ ┐
 ┃   icono   ┃ │   icono   │ │  Añadir   │
 ┃  del juego┃ │  del juego│ │  juego    │
 ┗━━━━━━━━━━━┛ └───────────┘ └─ ─ ─ ─ ─ ┘
  ● Al día
  Hoy, 18:42, recibida del PC
                    (PC)  (Ajustes)  (Ayuda)
 ─────────────────────────────────────────────────────────────────────
                       (X) Comprobar ahora   (+) Salir   (A) Ver partida
```

- Solo aparecen los juegos activados, con el icono que la consola ya tiene de cada uno.
- Usa el tema claro u oscuro y el idioma de la consola: español, e inglés en los demás casos.
- Se maneja con mando y con pantalla táctil. El juego elegido lleva un borde verde visible.
- La letra es la de la propia consola, leída al abrir la app. No se copia en el proyecto.

Otras pantallas:

- **Primera vez / PC:** código de 16 caracteres en grupos de cuatro, cuenta atrás de dos minutos y
  qué hacer en el PC. Si ya hay un PC, muestra su nombre y permite olvidarlo, con confirmación.
- **Ver partida (A):** última partida, de dónde llegó, tamaño y activar o desactivar el juego.
- **Añadir juego:** los juegos instalados que SaveBridge admite. Si no hay ninguno, lo explica.
- **Ajustes:** usuario de la consola y avisos sí o no.
- **Ayuda:** qué hacer si no se encuentran los aparatos, y versión.

## App de PC

- Normalmente solo se ve un icono junto al reloj. Al pulsarlo se abre la ventana, y cerrarla no
  detiene SaveBridge. En el menú del icono: Abrir, Comprobar ahora y Salir.
- **Ventana:** juegos a la izquierda y estado de la Switch debajo. A la derecha, el juego elegido y
  sus versiones guardadas, con fecha y aparato.
- **Has avanzado en los dos lados:** las dos partidas, con su fecha, y un botón para cada una. Ninguna
  viene elegida. Las fechas orientan, pero se avisa de que dependen del reloj de cada aparato.
- **Recuperar una versión:** pide confirmación, dice qué partida sustituye y guarda antes la actual.
- **Primera vez:** escribir el código de la consola, elegir el usuario de la Switch y el perfil de
  Fritchii, y activar juegos. Se puede cancelar en cualquier paso sin dejar nada a medias.
- **Ajustes:** iniciar con Windows, carpeta de Fritchii, avisos y aparato emparejado.
- Tema claro u oscuro según Windows. Todo se puede usar con teclado.

## Estados

| Situación | Switch | PC |
|---|---|---|
| Sin emparejar | «Vincula tu PC para empezar» | «Vincula tu Switch para empezar» |
| Buscando | «Buscando el PC» | «Buscando la Switch» |
| No aparece el otro aparato | «No encuentro el PC. Puede haber una partida más nueva allí» | «Switch no conectada» |
| Pasando la partida | «Recibiendo la partida. No abras el juego» y progreso | Igual, con el sentido |
| Al día | «Al día» y cuándo | «La misma partida está en el PC y en la Switch» |
| Juego abierto | «Cierra el juego para actualizar la partida» | «Esperando a que cierres el juego» |
| Avance en los dos | «Has avanzado en los dos aparatos. Elige en el PC qué partida quieres usar» | La elección |
| La consola no tiene partida creada | «Abre el juego una vez para crear su partida» | Igual |
| Error | Qué ha pasado, que la partida anterior sigue ahí y qué hacer | Igual |

«La partida anterior sigue ahí» solo se muestra si se ha comprobado. Un estado que no se conoce se
muestra como desconocido, nunca como «Al día».

## Formas consideradas de construirlo

### Switch

1. **[borealis](https://github.com/xfangfang/borealis)**, biblioteca en C++ que imita la consola. Es lo
   más rápido de empezar y trae mando y táctil. Añade C++ y varias dependencias, y va contra hacer en
   Rust todo lo posible.
2. **[Slint](https://slint.dev)** en los dos lados. Está escrita en Rust, pero su licencia gratuita sin
   GPL excluye los sistemas embebidos y no está claro si una consola lo es. SaveBridge es MIT.
3. **Pantallas propias en Rust. Elegida.** Rust decide qué se ve y lo dibuja en una imagen; una capa
   mínima en C la muestra y entrega los botones. Usa `tiny-skia` y `fontdue`, con licencias
   permisivas. Hay que programar la navegación, a cambio de que **la misma interfaz se puede abrir y
   probar en el PC**, sin la consola.

Se ha comprobado que esas dos bibliotecas compilan para la consola. Su velocidad allí no se ha
medido. Si es mala, se redibuja solo lo que cambia antes de pensar en borealis.

### PC

1. **Tauri:** interfaz web dentro de una app Rust. Muy flexible, pero añade otro lenguaje y depende
   del navegador incluido en Windows.
2. **Slint:** aspecto cuidado; mismas dudas de licencia si se quisiera compartir con la consola.
3. **`egui` con `tray-icon`. Elegida.** Todo Rust, licencias permisivas y activas. Su aspecto de serie
   es de herramienta, así que hay que darle el estilo de los bocetos.

## Partes

- **Textos y estados**, compartidos por las dos apps, en español e inglés.
- **Pantallas de Switch**, en Rust: reciben estado y botones, y devuelven una imagen y una acción.
- **Visor de PC** para desarrollo: abre esas mismas pantallas en una ventana.
- **App de Switch**, capa en C: pantalla, mando, táctil, iconos, tema e idioma.
- **App de PC:** ventana, icono junto al reloj y avisos.

La interfaz no toma decisiones sobre partidas: muestra lo que dice el núcleo y le pide acciones.

## Orden de trabajo

No cambia el orden general. El protocolo cifrado y las decisiones siguen siendo lo siguiente, porque
sin ellos las pantallas no tendrían nada real que mostrar. Después:

1. La app de PC nace ya con esta interfaz.
2. La app de Switch se construye primero en el visor de PC y luego pasa a la consola.

## Cómo se comprueba

- Imágenes de referencia de cada pantalla y estado, en los dos temas e idiomas.
- Textos largos, nombres con acentos y listas de cero, uno y muchos juegos.
- Recorrido completo solo con mando, solo táctil y, en el PC, solo con teclado.
- Contraste suficiente en los dos temas.
- En la consola: portátil y televisor, y fluidez al moverse entre juegos.

## Queda a criterio de quien lo construya

Animaciones, tamaños exactos, iconos de los botones redondos y forma de guardar los textos.
