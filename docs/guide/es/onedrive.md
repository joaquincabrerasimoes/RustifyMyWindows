# OneDrive

[English](../onedrive.md) · [Índice](../README.md)

Añade carpetas de OneDrive a la barra lateral y una columna Estado que muestra la sincronización y los archivos solo en línea.

## Dónde aparece

Abre el administrador de archivos. Tus carpetas de OneDrive están en la barra lateral, marcadas con 1. Dentro de ellas, la vista Detalles tiene la columna Estado, marcada con 2.

![Administrador de archivos con la carpeta OneDrive en la barra lateral y la columna Estado](../images/onedrive.jpg)

## Cómo usarlo

Pulsa la carpeta OneDrive y elige Detalles para ver si cada archivo está solo en línea, sincronizándose o guardado en el equipo.

## Ajustes

- **Columna Estado**: Muestra el estado de los archivos en la vista Detalles.

## Qué necesita

La aplicación OneDrive de Microsoft, con una cuenta iniciada.

## Qué no hace

Muestra el estado de OneDrive; no sincroniza archivos por sí mismo.

## Datos y privacidad

Lee las carpetas y los estados de la aplicación de nube de este PC. Este complemento no sube archivos; la aplicación de nube se encarga de sincronizarlos.

## Si algo falla

Si falta la carpeta, inicia sesión en la aplicación OneDrive y deja que cree su carpeta local.

## Cómo quitarlo

Abre Panel de control > Rustify My Windows > Tienda > Complementos y elige Desinstalar. Te pregunta si conservar su configuración y sus datos, o eliminarlos. También puedes desactivarlo en la página Complementos.

Código: [OneDrive](../../../plugins/onedrive/src/lib.rs)
