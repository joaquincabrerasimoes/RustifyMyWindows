# Microsoft Calendar

[English](../microsoft-calendar.md) · [Índice](../README.md)

Muestra los eventos de Outlook o Microsoft 365 al pulsar el reloj y en la ventana Calendario; puedes cambiarlos allí.

## Dónde aparece

Pulsa el reloj para ver eventos en el panel del día. La ventana Calendario muestra las agendas de Outlook o Microsoft 365 en la lista lateral.

![La ventana Calendario con eventos inventados](../../images/calendar.png)

## Cómo usarlo

Inicia sesión con Microsoft en Complementos. Pulsa el reloj y elige un día, o abre Calendario para crear y editar un evento.

## Ajustes

- **Iniciar sesión en Microsoft**: Abre el navegador para iniciar sesión.
- **Cerrar sesión**: Desconecta esta cuenta del complemento.
- **Cuenta**: Muestra la cuenta con la que has iniciado sesión.
- **Id. de aplicación (cliente)**: Usa el identificador de tu propia aplicación.

## Qué necesita

Una cuenta de Outlook.com o Microsoft 365. La versión publicada incluye un identificador de aplicación; uno propio es opcional.

## Datos y privacidad

Consulta agendas y eventos en `graph.microsoft.com/v1.0` y envía allí los cambios. El inicio de sesión usa `login.microsoftonline.com`. Rusty Explorer guarda una copia local de los eventos y cifra el inicio de sesión para tu cuenta de Windows.

## Si algo falla

Si faltan eventos, revisa la cuenta y si la agenda está marcada en Calendario.

## Cómo quitarlo

Abre Panel de control > Rustify My Windows > Tienda > Complementos y elige Desinstalar. Te pregunta si conservar su configuración y sus datos, o eliminarlos. También puedes desactivarlo en la página Complementos.

Código: [Microsoft Calendar](../../../plugins/microsoft-calendar/src/main.rs)
