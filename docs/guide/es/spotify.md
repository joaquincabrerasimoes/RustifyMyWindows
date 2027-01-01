# Spotify

[English](../spotify.md) · [Índice](../README.md)

Muestra un pequeño reproductor de Spotify en la barra de tareas o el escritorio, con portada y controles.

## Dónde aparece

La franja de la barra de tareas está marcada con 1. Púlsala para abrir el panel grande, marcado con 2. El reproductor que puede quedarse en el escritorio está marcado con 3.

![Franja de Spotify en 1, panel grande en 2 y reproductor del escritorio en 3](../images/spotify.jpg)

## Cómo usarlo

Reproduce una canción en Spotify. Pulsa el reproductor de la barra de tareas y usa anterior, pausa o siguiente en el panel grande.

## Ajustes

- **Dentro de la barra de tareas**: Muestra el reproductor dentro de la barra.
- **Icono**: Elige el aspecto del icono.
- **Reproductor en pantalla**: Muestra un reproductor en el escritorio.
- **Colores del reproductor en pantalla**: Cambia los colores del reproductor.

## Qué necesita

Spotify reproduciendo mediante una sesión multimedia de Windows.

## Qué no hace

Controla Spotify mediante la sesión multimedia de Windows; no inicia sesión ni organiza listas.

## Datos y privacidad

Lee la sesión multimedia de Spotify en Windows, incluidos título, artista y portada. Envía los botones de reproducción a esa sesión y guarda la escala del reproductor en la carpeta de datos del complemento. No se conecta directamente a los servidores de Spotify.

## Si algo falla

Si no aparece la canción, reprodúcela en la aplicación de Spotify y comprueba que Windows muestre su sesión multimedia.

## Cómo quitarlo

Abre Panel de control > Rustify My Windows > Tienda > Complementos y elige Desinstalar. Te pregunta si conservar su configuración y sus datos, o eliminarlos. También puedes desactivarlo en la página Complementos.

Código: [Spotify](../../../plugins/spotify/src/main.rs)
