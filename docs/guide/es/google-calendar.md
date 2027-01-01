# Google Calendar

[English](../google-calendar.md) · [Índice](../README.md)

Muestra los eventos de Google Calendar al pulsar el reloj y en la ventana Calendario; puedes cambiarlos allí.

## Dónde aparece

Pulsa el reloj para ver eventos en el panel del día. La ventana Calendario muestra las agendas de Google en la lista lateral.

![La ventana Calendario con eventos inventados](../../images/calendar.png)

## Cómo usarlo

Inicia sesión con Google en Complementos. Pulsa el reloj y elige un día, o abre Calendario para crear y editar un evento.

## Ajustes

- **Iniciar sesión en Google**: Abre el navegador para iniciar sesión.
- **Cerrar sesión**: Desconecta esta cuenta del complemento.
- **Cuenta**: Muestra la cuenta con la que has iniciado sesión.
- **Id. de cliente OAuth**: Usa tu propio identificador para iniciar sesión.
- **Secreto de cliente OAuth**: Guarda el secreto de tu cliente OAuth.

## Qué necesita

Una cuenta de Google. La versión publicada incluye un ID de cliente OAuth; uno propio es opcional.

## Datos y privacidad

Consulta agendas y eventos en `www.googleapis.com/calendar/v3` y envía allí los cambios. El inicio de sesión usa `accounts.google.com` y `oauth2.googleapis.com`. Rusty Explorer guarda una copia local de los eventos y cifra el inicio de sesión para tu cuenta de Windows.

## Si algo falla

Si faltan eventos, revisa la cuenta y si la agenda está marcada en Calendario.

## Cómo quitarlo

Abre Panel de control > Rustify My Windows > Tienda > Complementos y elige Desinstalar. Te pregunta si conservar su configuración y sus datos, o eliminarlos. También puedes desactivarlo en la página Complementos.

Código: [Google Calendar](../../../plugins/google-calendar/src/main.rs)
