# OneDrive Sync

[English](../onedrive-sync.md) · [Índice](../README.md)

Añade una carpeta sincronizada con OneDrive a la barra lateral y a la columna Estado; sincroniza en ambos sentidos sin la aplicación OneDrive.

## Dónde aparece

La carpeta sincronizada está en la barra lateral del administrador de archivos, marcada con 1. Dentro de ella, la vista Detalles tiene la columna Estado, marcada con 2. El icono de nube junto al reloj abre la actividad.

![Administrador de archivos con la carpeta sincronizada en la barra lateral y la columna Estado](../images/onedrive-sync.jpg)

## Cómo usarlo

Inicia sesión en Complementos y abre la carpeta. En el menú contextual de un archivo, elige Mantener siempre en este dispositivo o Liberar espacio.

## Ajustes

- **Iniciar sesión en OneDrive**: Abre el navegador para iniciar sesión.
- **Cuenta**: Muestra la cuenta con la que has iniciado sesión.
- **Carpeta**: Elige la carpeta de este PC que se sincronizará.
- **Archivos solo en línea**: Deja los archivos sin descargar hasta que los abras.
- **Solo estas carpetas**: Sincroniza únicamente las carpetas indicadas.
- **Excluir estas carpetas**: No sincroniza las carpetas indicadas.
- **Archivos a la vez**: Cambia el número de archivos transferidos en paralelo.
- **Sincronizar ahora**: Inicia una sincronización en ese momento.
- **Pausar o reanudar**: Detiene o reanuda la sincronización.
- **Mostrar problemas**: Abre la lista de problemas de sincronización.
- **Permitir las eliminaciones pendientes**: Continúa después de pedir confirmación para eliminar muchos archivos.
- **Empezar de nuevo**: Vuelve a comparar la carpeta con OneDrive sin borrar archivos.
- **Cerrar sesión**: Desconecta esta cuenta del complemento.
- **Id. de aplicación (cliente)**: Déjalo vacío para usar el que incluye esta versión; puedes escribir uno propio.

## Qué necesita

Una cuenta de Microsoft y una carpeta NTFS local. Esta versión incluye un identificador de aplicación; uno propio es opcional. Los archivos solo en línea también necesitan el controlador de archivos en la nube de Windows.

## Datos y privacidad

Lee la carpeta elegida y se comunica con Microsoft Graph. Envía a OneDrive los archivos cambiados y las eliminaciones. En `%LOCALAPPDATA%\RustyExplorer\plugin-data\onedrive-sync\` guarda `state.jsonl`, `status.json` y `recent.json`; Rusty Explorer cifra el inicio de sesión.

## Si algo falla

Si no abre un archivo solo en línea, revisa la conexión y el complemento. Antes de quitarlo, desactiva Archivos solo en línea y espera las descargas.

## Cómo quitarlo

Abre Panel de control > Rustify My Windows > Tienda > Complementos y elige Desinstalar. Te pregunta si conservar su configuración y sus datos, o eliminarlos. También puedes desactivarlo en la página Complementos.

Código: [OneDrive Sync](../../../plugins/onedrive-sync/src/main.rs)
