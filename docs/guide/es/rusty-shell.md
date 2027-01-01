# Rusty Shell

[English](../rusty-shell.md) · [Índice](../README.md)

Funciona detrás de Rusty Explorer para abrir aplicaciones de Windows y ofrecer Alt+Tab, Win+Tab, escritorios y Win+V; experimental.

## Dónde aparece

Funciona detrás de Rusty Explorer y no tiene ventana propia. Verás sus cambios en Alt+Tab, Win+Tab y Win+V.

## Cómo usarlo

Usa Alt+Tab para cambiar de ventana, Win+Tab para los escritorios y Win+V para el historial del portapapeles cuando esté activado.

## Ajustes

No tiene ajustes propios en la página de aplicaciones.

## Qué necesita

Rusty Explorer y una versión compatible de Windows 11; esta aplicación es experimental.

## Qué no hace

El panel de emojis (Win+.) y el dictado (Win+H) no forman parte de él: Rusty Explorer tiene los suyos.

## Datos y privacidad

Lee el estado de aplicaciones, ventanas y portapapeles necesario para sus funciones. Registra errores con números en rusty-shell.log.

## Si algo falla

Es experimental; si falla, Rusty Explorer vuelve al proceso anfitrión de Microsoft.

## Cómo quitarlo

Abre Panel de control > Rustify My Windows > Tienda > Aplicaciones y elige Desinstalar. Te pregunta si conservar su configuración y sus datos, o eliminarlos. Sin Rusty Explorer, abre el instalador Rustify My Windows, desmarca esta aplicación y aplica los cambios; eso conserva su configuración.

Código: [Rusty Shell](../../../apps/Rusty%20Shell/src/serve.rs)
