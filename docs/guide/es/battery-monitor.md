# Battery Monitor

[English](../battery-monitor.md) · [Índice](../README.md)

Muestra la batería de los dispositivos inalámbricos en la barra de tareas; pulsa un indicador para ver detalles y ajustes.

## Dónde aparece

El control de batería junto al reloj está marcado con 1; las lecturas de los dispositivos, con 2.

![Indicador de batería junto al reloj y ventana de dispositivos](../images/battery-monitor.jpg)

## Cómo usarlo

Pulsa un indicador de batería para ver los dispositivos y sus niveles. Abre Configurar Battery Monitor en Complementos para elegir qué indicadores se muestran.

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
