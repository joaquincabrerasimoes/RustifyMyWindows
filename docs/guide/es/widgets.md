# Widgets

[English](../widgets.md) · [Índice](../README.md)

Añade un icono Widgets a la barra de tareas; úsalo para poner relojes, medidores, el tiempo y rompecabezas en el escritorio.

## Dónde aparece

El control Widgets está marcado con 1; un widget del escritorio, con 2.

![Icono de Widgets junto al reloj y widgets del escritorio](../images/widgets.jpg)

## Cómo usarlo

Pulsa Widgets y añade un reloj, un medidor, el tiempo o un rompecabezas. Arrastra el widget por el escritorio y cambia su tamaño desde las esquinas.

Elige **Reloj** para ver agujas o cifras, **Medidor de CPU** para procesador y memoria, **Medidor de GPU** para la tarjeta gráfica, **El tiempo** para la localidad escrita en Complementos o **Rompecabezas** para ordenar las piezas de una imagen.

![Widget de reloj](../images/widgets-clock.jpg) ![Widget de CPU](../images/widgets-cpu.jpg)

![Widget de GPU](../images/widgets-gpu.jpg) ![Widget del tiempo](../images/widgets-weather.jpg) ![Widget de rompecabezas](../images/widgets-puzzle.jpg)

## Ajustes

- **El tiempo: lugar**: Elige la ciudad consultada en Open-Meteo.
- **El tiempo: unidades**: Elige las unidades de temperatura y velocidad.
- **El tiempo en la barra de tareas**: Muestra el tiempo en la barra.
- **Icono**: Elige el aspecto del icono.
- **Mostrar el icono en la barra de tareas**: Muestra el acceso a los widgets en la barra.
- **Añadir o cambiar widgets**: Abre la configuración de los widgets.

## Qué necesita

Conexión a Internet para el tiempo; los otros widgets funcionan localmente.

## Datos y privacidad

Lee la hora y las medidas del PC. Para el tiempo consulta a Open-Meteo con los lugares escritos en Ajustes; sin lugar no hace esa consulta.

## Si algo falla

Si el tiempo está vacío, escribe una localidad en Complementos y comprueba la conexión.

## Cómo quitarlo

Abre Panel de control > Rustify My Windows > Tienda > Complementos y elige Desinstalar. Te pregunta si conservar su configuración y sus datos, o eliminarlos. También puedes desactivarlo en la página Complementos.

Código: [Widgets](../../../plugins/widgets/src/main.rs)
