# Battery Monitor

[English](../battery-monitor.md) · [Índice](../README.md)

Muestra la batería de los dispositivos inalámbricos en la barra de tareas; pulsa un indicador para ver detalles y ajustes.

## Dónde aparece

Cada dispositivo tiene su propio icono en la barra de tareas, marcados con 1. Pulsa uno para abrir su panel, marcado con 2.

![Iconos de batería de unos auriculares, un mando y un ratón en la barra de tareas, y el panel de los auriculares](../images/battery-monitor.jpg)

Los mismos iconos de cerca: unos auriculares con su batería de repuesto en un solo icono, un mando y un ratón. Verde es la mitad o más, ámbar es menos, y rojo es cuando te avisa.

![Los iconos de batería ampliados](../images/battery-monitor-icons.jpg)

Configuración en el panel, o el botón de arriba, abre la ventana donde añades iconos y eliges el dispositivo, el estilo y los colores de cada uno.

![Ventana de Battery Monitor con los tres iconos y la lista de estilos](../images/battery-monitor-settings.jpg)

## Cómo usarlo

Pulsa un icono de batería para ver los detalles de ese dispositivo. Abre su configuración para añadir un icono para un dispositivo y elegir su estilo, su color y una segunda batería para el mismo icono.

## Ajustes

- **Configurar Monitor de batería**: Abre la ventana de configuración.
- **Registro detallado**: Escribe detalles de diagnóstico sin nombres ni direcciones de dispositivos.
- **Abrir carpeta de registros**: Abre la carpeta de registros de diagnóstico.

## Qué necesita

Un dispositivo inalámbrico compatible.

## Datos y privacidad

Consulta la batería de dispositivos compatibles. No cambia los dispositivos ni envía datos por Internet; el registro detallado omite nombres y direcciones.

## Si algo falla

Si falta un dispositivo, comprueba si su controlador es compatible; Registro detallado puede explicar por qué no se leyó.

## Cómo quitarlo

Abre Panel de control > Rustify My Windows > Tienda > Complementos y elige Desinstalar. Te pregunta si conservar su configuración y sus datos, o eliminarlos. También puedes desactivarlo en la página Complementos.

Código: [Battery Monitor](../../../plugins/battery-monitor/src/main.rs)
