# Cómo instalar SaveBridge

## Antes de empezar

SaveBridge está en pruebas. Haz una copia de tu partida en la consola (por ejemplo, con JKSV) y otra
de la carpeta de partidas del emulador, y guárdalas aparte.

Abre el juego al menos una vez en los dos aparatos y guarda. Así existe una partida en cada uno.

## En la Switch

1. Apaga la consola y pon la tarjeta SD en el PC.
2. Descomprime `SaveBridge-Switch.zip` en la raíz de la tarjeta. Solo añade archivos nuevos:
   - `switch/SaveBridge.nro`, la app.
   - `atmosphere/contents/4200000000005B10`, el agente en segundo plano.
3. Pon la tarjeta en la consola y enciéndela.

El agente arranca solo con la consola. Si prefieres probar primero la app, no copies la carpeta
`atmosphere`: SaveBridge funcionará solo mientras la app esté abierta.

## En el PC

1. Guarda `SaveBridge.exe` en una carpeta fija y ábrelo.
2. Windows puede avisar de que no conoce el programa, porque no está firmado. En «Más información»
   aparece «Ejecutar de todas formas». Puedes comparar antes el archivo con `SHA256SUMS.txt`.
3. Si el cortafuegos pregunta, permite el acceso en **redes privadas**.

## Vincularlos

1. En la consola, abre SaveBridge y entra en **PC**. Aparece un código que dura dos minutos.
2. Escribe el código en SaveBridge del PC.
3. Si el PC no encuentra Fritchii, elige la carpeta que contiene `fritchii.exe`. Comprueba qué partida de
   la Switch va con qué perfil y pulsa **Activar**. Si las dos partidas son distintas, pregunta
   cuál usar y guarda la otra.

Si el PC no encuentra la consola, comprueba que están en la misma red y escribe en el PC la dirección
que se ve en la consola.

## El día a día

No hay que hacer nada. Cuando los dos están encendidos, el que se quedó atrás recibe la última
partida. Espera unos segundos al encender la consola antes de abrir el juego: con el juego abierto,
la partida no se toca.

## Quitarlo

Borra de la tarjeta `atmosphere/contents/4200000000005B10`, `switch/SaveBridge.nro` y
`config/SaveBridge`. En el PC, desactiva «Iniciar con Windows» en los ajustes, cierra SaveBridge desde
su icono junto al reloj y borra `SaveBridge.exe`.

**Si la consola no arranca o falla al despertar,** pon la tarjeta en el PC y borra solo
`atmosphere/contents/4200000000005B10`.
