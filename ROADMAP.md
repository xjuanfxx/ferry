# Ferry — Gestor de descargas ultraligero

> Antes se llamaba «Nimbo». Al abrirse, Ferry mueve solo los datos de `%APPDATA%\Nimbo` a `%APPDATA%\Ferry`.

## Objetivo

Un gestor de descargas con **las funciones de Rayburst**, una interfaz **compacta como AB Download Manager** y un consumo de RAM **mínimo**.

| | RAM (Administrador de tareas) | Notas |
|---|---|---|
| Rayburst | ~367 MB privados (480 MB en uso) | 7 procesos `msedgewebview2` + aria2 |
| AB Download Manager | ~251 MB privados (con ajustes de JVM) | JVM + Skia |
| **Ferry (objetivo)** | **< 40 MB en total** | Interfaz ~6–10 MB + aria2 ~12–30 MB |
| **Nimbo v0.1 (medido)** | **13 MB privados** (59 MB en uso) | Con 2 descargas activas: interfaz 8 MB + aria2 5 MB |
| **Nimbo v0.2 (medido)** | **11 MB privados** | En reposo con historial: interfaz 7,6 MB + aria2 3,3 MB |
| **Ferry v0.1** | ~8 MB la interfaz | Mismo motor; nueva interfaz sin marco de Windows |

## Decisiones de arquitectura

- **Interfaz:** Rust + [Slint](https://slint.dev) con **renderizado por software**. Medido en el prototipo: ~6 MB privados y 25 MB en uso. Sin WebView, sin Java, sin GPU.
- **Motor de descargas:** [`aria2-next`](https://github.com/AnInsomniacy/aria2-next) 3.1.3 (fork de aria2, el mismo que usa Rayburst) como proceso aparte, junto a `ferry.exe`. Guarda su estado en `%APPDATA%\Ferry\state` (`--state-dir`). Sigue funcionando con el `aria2c.exe` original. Se controla por JSON-RPC en `127.0.0.1` con un token secreto aleatorio en cada arranque.
  - Nos da gratis: multiconexión, reanudación, HTTP/HTTPS/FTP/SFTP, BitTorrent, magnet, metalink, límites de velocidad y proxy.
  - Licencia: aria2 es GPL-2.0. Si lo **incluimos como ejecutable aparte**, hay que distribuir su licencia y ofrecer su código fuente. La app en sí puede tener la licencia que quieras.
- **Persistencia:**
  - Las descargas se guardan con la sesión de aria2 (`--save-session` / `--input-file`), así sobreviven a reinicios.
  - Los ajustes van en `%APPDATA%\Ferry\settings.json`.
  - El historial de completadas, en un JSON ligero (más adelante SQLite si hace falta).
- **Sin transparencias en ventanas:** ventanas sólidas con las esquinas y la sombra nativas de Windows 11. Así evitamos el tipo de bug que tiene Rayburst con WebView2.
- **Comunicación entre la interfaz y el motor:** un hilo en segundo plano consulta a aria2 cada 1 s (`tellActive`, `tellWaiting`, `tellStopped`, `getGlobalStat`) y manda los resultados al hilo de la interfaz con `slint::invoke_from_event_loop`. Cuando la ventana está oculta en la bandeja y no hay ninguna ventana emergente abierta, la consulta baja a cada 5 s; al volver a mostrarla se consulta al momento.

## Interfaz (Ferry v2, inspirada en los mockups FlowDown y Undertow)

- **Colores:** grises casi negros y neutros, con un solo acento ámbar (#e8b26a). Los estados usan ámbar (descargando), gris (en pausa), verde (completada) y rojo (error). Texto en Segoe UI Variable; los números, enlaces y rutas en Cascadia Mono. Las dos fuentes vienen con Windows 11.
- **Barra lateral (224 px):**
  - Logotipo y nombre. El logo es una flecha de descarga cuya punta es el casco de un barco, sobre una ola, en un cuadrado ámbar. Lo dibuja tools/make_icon.py, que genera assets/logo-*.png, ferry.ico y ferry.res. build.rs enlaza ferry.res en el exe para que tenga icono en el Explorador; la ventana y la barra de tareas usan el mismo icono.
  - Biblioteca: Todas · Activas · En cola · Completadas · Con error, con contador.
  - Tipos de archivo: vídeo, audio, comprimidos, documentos, programas, imágenes, imágenes de disco, otros. Solo aparecen los que tienes.
  - Abajo, una tarjeta con la velocidad total y su gráfica de los últimos 60 s.
- **Barra superior:**
  - Campo «Pega un enlace y pulsa Enter»: añade al momento con la carpeta y las conexiones por defecto.
  - «Añadir».
  - Botón de opciones: abre «Nueva descarga» con el enlace ya puesto.
  - Buscador (Ctrl+F).
  - Mostrar u ocultar el panel de detalles.
  - Ajustes y los botones de la ventana.
- **Filas de 56 px en dos líneas:**
  - Icono por tipo y nombre; debajo, tamaño y enlace.
  - Estado con porcentaje y barra de progreso.
  - Velocidad, tiempo restante y hora en que se añadió.
  - Al pasar el ratón aparecen botones: pausar, reanudar, reintentar o abrir según el estado, carpeta, y «⋯» para el menú.
- **Panel de detalles (348 px):**
  - Una descarga: velocidad grande con su gráfica de 60 s, pico y media; progreso con «X de Y» y tiempo restante; tamaño, tipo, carpeta, fecha en que se añadió, conexiones activas (o fecha de fin); un recuadro rojo con el error si falló; botones según el estado.
  - Varias seleccionadas: cuántas son, tamaño total, estados, y botones para reanudar, pausar y quitar.
  - Ninguna (resumen): una tarjeta con la velocidad total y su gráfica de 60 s a todo el ancho, con pico y media. Debajo, 4 contadores de colores (activas, en cola, completadas, con error). Luego el espacio libre en el disco de la carpeta de descargas, con barra y lo que ocupa Ferry. Por último, las descargas completadas recientes (hasta 4, según el alto); al hacer clic en una se selecciona.
  - Se oculta solo si la ventana mide menos de 1040 px de ancho. Si se oculta, vuelve la barra flotante de selección.
- **Ancho estrecho:** con la lista entre 700 y 730 px, el tiempo restante pasa junto al porcentaje. Por debajo de 700 px, las filas se apilan: el estado, el porcentaje, la velocidad y el tiempo restante pasan bajo el nombre, con la barra de progreso debajo, y solo queda la columna de hora. Si la ventana mide menos de 1040 px, «Añadir» se queda en solo icono, el buscador se estrecha y el campo de enlace dice «Pega un enlace». Si la ventana mide menos de 700 px de alto, la tarjeta de velocidad oculta su gráfica.
- **Pie:** elementos, activas y completas, y «Quitar completadas».
- **Todo lo dibuja la app:** menú, diálogos y campos. Única excepción: el explorador de carpetas de Windows.
- **Idioma:** inglés por defecto. En Ajustes: Sistema, English o Español.
- **Tamaño de la interfaz:** el diseño base ya es grande: letras e iconos un 15 % más grandes que en v2, y también controles más altos. La ventana se abre a 1060×660, como Rayburst, y nunca ocupa más de dos tercios de la pantalla. El tamaño mínimo es 900×500. El ajuste de zoom se quitó (v3): solo se usa la escala de Windows. La ventana nunca se abre más grande que la pantalla.
- **Memoria:** la interfaz ocupa 10,6 MB privados con 3 descargas activas (antes 7,7 MB).

- **v3 (04/12/2026):**
  - Barra lateral con **categorías** (Todas, Vídeo, Audio, Comprimidos, Documentos, Programas, Imágenes, Imágenes de disco, Otros) y pestañas de estado arriba de la lista (Todas · Activas · En cola · Hechas · Fallidas), con contadores.
  - Las descargas a la carpeta por defecto van a una subcarpeta por categoría (`Descargas\Video`…). Se puede desactivar en Ajustes.
  - Panel derecho estrecho (224 px, como la barra lateral): resumen o «Detalles de la tarea» al seleccionar.
  - Icono en la bandeja: clic = mostrar; menú con Mostrar · Pausar todo · Reanudar todo · Salir. Cerrar la ventana la deja en la bandeja (desactivable).
  - Aviso de actualización arriba de la tarjeta de velocidad (consulta GitHub Releases al arrancar y cada 12 h, sin descargar nada).
  - Arrastre de la ventana nativo (WM_NCHITTEST): las zonas vacías de la barra superior y de la barra lateral cuentan como barra de título y los bordes como bordes de redimensionar. Windows hace el arrastre, Aero Snap y el doble clic (solo en la barra superior). Ya no se traba.
  - Fondos más oscuros (el centro se veía grisáceo).
  - El hover de los iconos de las filas tiñe en ámbar translúcido (antes era un gris frío que desentonaba con la fila seleccionada).
  - `ferry.exe` lleva información de versión y manifiesto de aplicación (Defender marcó el exe como falso positivo; sin firma de código puede volver a pasar).
  - Logo vectorial más grande; los diálogos se cierran al hacer clic fuera; botones de la ventana centrados; animaciones ligeras; doble clic en la barra lateral ya no maximiza; arreglo de la ventana que dejaba de moverse.

## Funciones y fases

### Fase 0 — Base ✅ (hecha esta noche)
- [x] Prototipos de Slint y GPUI con medición de RAM. Ganó Slint por software.
- [x] Proyecto `nimbo/` con Slint y renderizado solo por software.
- [x] Lanzar aria2 como proceso hijo (puerto libre y token aleatorio), y cerrarlo al salir.
- [x] Cliente JSON-RPC (addUri, pause, unpause, remove, tellActive/Waiting/Stopped, getGlobalStat).
- [x] Tabla compacta con estado en vivo, filtros de la barra lateral y barra de estado.
- [x] Diálogo de nueva descarga (URLs, nombre, conexiones, carpeta).
- [x] Acciones sobre la selección: pausar, reanudar, eliminar, abrir carpeta, y doble clic para abrir el archivo.
- [x] Sesión de aria2 persistente (las descargas sin terminar sobreviven a reinicios).
- [x] Selector de carpeta nativo (botón "…" en el diálogo).
- [x] Enlaces por línea de comandos: `ferry.exe [--dir=CARPETA] URL...` (base para la extensión del navegador).
- [x] Selección múltiple con Ctrl y Shift (programada, **falta probarla con ratón real**).

**Probado el 03/12/2026** con un servidor local lento: varias descargas simultáneas con progreso, velocidad y tiempo restante en vivo; error HTTP 404 mostrado; pausar, reanudar y eliminar; filtros de la barra lateral; diálogo "Nueva descarga" (se abre y cierra); cierre limpio (aria2 se cierra con la app); restauración de la sesión al reabrir.
**No se pudo probar automáticamente:** escribir en el diálogo y Ctrl/Shift+clic, porque los eventos simulados no llevan teclado real. Hay que probarlos a mano.

**Correcciones tras tu prueba (03/12/2026):**
- Los botones − / + del selector de conexiones no respondían al clic (solo a la rueda). Arreglado y probado.
- El botón del cesto y Supr ahora preguntan antes de quitar, como Rayburst, con la casilla «Mandar también el archivo a la papelera». Desde el menú, «Quitar y borrar archivo…» abre el mismo aviso con la casilla ya marcada.
- Espacio pausa o reanuda las descargas en curso. Sobre una completada no hace nada, por diseño.
- Si el archivo ya existía en la carpeta, aria2 daba la descarga por completada sin bajar nada (`--continue=true`). Ahora se descarga con otro nombre (`archivo.1.ext`). Las descargas a medias siguen reanudándose al reabrir (probado).

**Tema GPUI en toda la interfaz, probado el 03/12/2026:** menú contextual, confirmación de borrado y diálogo «Nueva descarga» dibujados por la app; «Copiar enlace» copia la URL; la confirmación quita la descarga; el selector de conexiones baja con «−». Memoria: interfaz 7,7 MB.

**Menú y atajos, probado el 03/12/2026:** el menú contextual se abre (nativo, tema oscuro) con las opciones correctas activadas o desactivadas; Supr quita la descarga seleccionada del historial. Memoria: interfaz 7,6 MB + aria2 1,7 MB. **Falta probar a mano** (los clics simulados no llegan a los menús nativos ni llevan Ctrl): elegir opciones del menú (sobre todo «Copiar enlace» y «Quitar y borrar archivo»), Ctrl+N, Ctrl+A, Espacio, Enter y Esc.

**Fase 1, probado el 03/12/2026** (con una carpeta de datos aparte): una descarga completada, un 404 y un vídeo de 600 MB en curso; al cerrar y reabrir siguen las tres y el vídeo continúa donde iba; «Reintentar» sobre el 404 (con el archivo ya disponible) la completa; «Eliminar» sobre una completada la quita del historial; aria2 se cierra con la app.

**Ferry, probado el 03/12/2026:**
- Diálogo «Ya descargado»: aparece al añadir un enlace que ya está en la lista o cuyo archivo ya existe. Con «Descargar de nuevo con otro nombre» se bajó `small-doc.1.pdf` y el original se conservó.
- Barra flotante de selección.
- Maximizar, restaurar y cerrar (aria2 se cierra con la app).
- Idioma «Sistema» → inglés, y cambio a español al momento desde Ajustes.

**Ferry v2, probado el 03/12/2026:**
- Panel de detalles con descargas activas, fallidas y completadas.
- Filtro por tipo (Vídeo).
- Ocultar el panel (vuelve la barra flotante).
- Pausar desde el botón de la fila, y el menú «⋯» (con él se reanudó).
- Ajustes, y cambio a español.
- Una descarga a medias continuó al reabrir la app.

**Falta probar a mano:**
- Las opciones Reemplazar, Mostrar la existente y Omitir del diálogo de duplicados.
- Escribir en el buscador.
- Ctrl+V para pegar enlaces, Ctrl+N y Ctrl+A.
- Redimensionar desde los bordes.

### Fase 1 — Uso diario (MVP)
- [x] **Historial de completadas** en `%APPDATA%/Ferry/history.json`. Las terminadas y las fallidas pasan de aria2 a nuestro historial y siguen en la lista tras reiniciar (las más recientes arriba). Si una descarga en curso se pierde (por ejemplo, si la app se cierra de golpe), queda como «Error: Interrumpida» para poder reintentarla.
- [x] Botón **Reintentar** para las descargas con error: las vuelve a añadir con la misma URL, carpeta, nombre y conexiones.
- [x] Columna **«Añadida»**: hora si es de hoy, día y hora si es de este año, fecha si es más antigua.
- [x] Recordar la última carpeta usada (`settings.json`).
- [x] Carpetas recientes en el diálogo: botón junto a «Examinar…» en Nueva descarga y en la ventana del navegador, con las últimas 6 carpetas usadas.
- [x] **Menú contextual** propio con el tema de la app (clic derecho en una fila): Abrir · Abrir carpeta · Copiar enlace · Reanudar · Pausar · Reintentar · Quitar de la lista · Quitar y borrar archivo… Las opciones se desactivan según el estado. Si haces clic derecho fuera de la selección, actúa solo sobre esa fila; si no, sobre todas las seleccionadas.
- [x] «Quitar y borrar archivo» pide confirmación y manda el archivo (y su `.aria2`) a la **papelera**, no lo borra para siempre. (Ya no: ahora se borran para siempre, ver abajo.)
- [x] **Atajos:** Supr = quitar (con aviso) · Ctrl+N = nueva · Ctrl+A = seleccionar todo · Espacio = pausar/reanudar · Enter = abrir · Esc = cerrar el diálogo. El diálogo pone el cursor en el campo de enlaces al abrirse.
- [x] Icono propio de la app: flecha-barco sobre una ola, en la barra lateral, la ventana, la barra de tareas y el exe.
- [x] Ordenar por columnas: clic en el encabezado (nombre, estado, velocidad, restante, añadida); otro clic invierte el orden y un tercero vuelve al normal. Se recuerda.
- [x] Ajustes: idioma, carpeta por defecto, conexiones por defecto y descargas simultáneas.
- [x] Ajustes: iniciar con Windows (Ajustes → General). Usa el mismo valor `Run` del registro que el instalador, así que los dos coinciden.
- [x] **Enlace ya descargado:** pregunta qué hacer, como ABDM:
  - Descargar de nuevo con otro nombre.
  - Reemplazar el archivo existente.
  - Mostrar la descarga existente.
  - Omitir.

  Con varios enlaces repetidos, la casilla «Hacer lo mismo con todos» aplica la misma respuesta a todos.
- [x] **Buscador** en la barra de título y **Ctrl+V** para pegar enlaces del portapapeles en «Nueva descarga».
- [x] Icono en la bandeja del sistema con velocidad, y minimizar a la bandeja.
- [x] Notificaciones de Windows al terminar o fallar, desde el icono de la bandeja (sin sonido de Windows: Ferry pone el suyo). Al hacer clic se abre la carpeta con el archivo, o Ferry con la descarga fallida seleccionada. No salen si su ventana de progreso ya está a la vista. Se desactivan en Ajustes.
- [x] Sonidos (los mismos de LiquidCat y AeTint, sintetizados): al empezar, al terminar y al fallar. Se desactivan en Ajustes.
- [x] Minimizar en las ventanas «Añadir descarga» y de progreso; minimizadas aparecen en la barra de tareas.
- [x] Una sola instancia: abrir la app otra vez enfoca la ventana existente y le pasa las URLs (mutex `Local\Ferry.SingleInstance` + `POST /add` o `/show` al endpoint local).
- [x] Tema claro / oscuro / según el sistema (Ajustes → General → Tema). El claro es un tono papel cálido, sin blanco puro y con texto gris oscuro, para que no canse la vista. Con «Sistema» sigue el modo de apps de Windows y cambia solo si lo cambias en Windows. Todas las ventanas y el borde fino de las ventanas sin marco lo siguen.

### Fase 2 — Integración con el navegador
- [x] Extensión para Chrome/Edge (Manifest V3) que intercepta descargas y las manda a Ferry (`extension/`, se carga sin empaquetar). Cancela la descarga del navegador y manda el enlace con cookies, página de origen y user agent; si Ferry está cerrado, el navegador descarga normal. Menú contextual «Download with Ferry» e interruptor en el botón de la barra.
- [x] Enlaces que Ferry no puede usar se quedan en el navegador: antes de quitarle la descarga, Ferry pide el primer byte con las mismas cookies (`POST /probe`). Si responde 404/410 (enlaces de un solo uso que el navegador ya gastó, como los de paneles de servidores de juegos), 401/403, 429 o la comprobación de Cloudflare, el navegador sigue con su descarga.
  - Reenvía el referer, las cookies y el user-agent (necesario para descargas con sesión iniciada).
  - Captura por tipo de archivo y tamaño mínimo, y una lista de sitios excluidos.
- [x] Endpoint HTTP local en `127.0.0.1:17860` (`/ping`, `/add`, `/show`). Exige la cabecera `X-Ferry` (obliga a un preflight CORS que siempre se rechaza) y rechaza orígenes de páginas web.
- [x] **Ventana «Añadir descarga»** (inspirada en ABDM) para cada descarga del navegador: enlace, carpeta (con «Guardar en la carpeta de la categoría»), nombre, tipo y tamaño; **Descargar**, **Añadir en pausa** o **Cancelar**. Si el enlace ya está en la lista o el archivo ya existe, muestra un aviso con «Conservar ambos» / «Reemplazar» y «Mostrar». Compacta (440×232), centrada en la pantalla y se arrastra por la cabecera.
- [x] **Ventana de progreso** (como ABDM) por cada descarga del navegador: siempre encima, centrada en la pantalla (varias se escalonan). Nombre, estado, porcentaje, velocidad, tiempo restante, barra, tamaño y conexiones; **Pausar/Reanudar** y **Cancelar** (borra el archivo a medias); al terminar, **Abrir** y **Abrir carpeta**; si falla, **Reintentar**. Se arrastra por la cabecera.
- [x] **Fase 2 — native messaging:** `ferry.exe` es su propio host. Si Ferry está cerrado, la extensión lo abre en la bandeja (`--background`) y le pasa la descarga. Ferry se registra en cada arranque para Chrome, Edge, Brave, Chromium, Vivaldi y Firefox (HKCU, sin admin). Se puede desactivar en el botón de la extensión.
- [x] En Chromium la descarga se toma en `onDeterminingFilename`: antes de escribir el archivo y antes del diálogo «Guardar como».
- [x] ID fijo de la extensión (clave en el manifiesto): `ebcelebbmdemhjeiemjlphphofkflbeo`.
- [x] Las ventanas sin marco ya no se agrandan dos veces al pasar a un monitor con otra escala (winit y Slint reescalaban los dos).
- [x] Varias descargas seguidas desde el navegador: cada «Añadir descarga» y cada ventana de progreso lleva el nombre del archivo en su título («archivo.zip — Ferry»), tiene su propio botón en la barra de tareas y sale en Alt+Tab (antes, si hacías clic en otra ventana, quedaba detrás sin forma de volver), y se escalonan 40 px para que la nueva no tape a las anteriores.
- [x] Extensión para Firefox (Manifest V2, `tools/pack_extension.py` genera `dist/extension-firefox`). Publicada en AMO (addons.mozilla.org/firefox/addon/ferry, 0.2.4 aprobada y en la tienda el 2026-12-15; 0.2.2 y 0.2.3 fueron «unlisted»): cada release toma la versión firmada de AMO o la manda a firmar (`tools/sign_firefox.sh`) y sube `ferry-extension-firefox.xpi`. En Ajustes → Navegador, Firefox y sus variantes muestran la guía con el botón «Consíguelo en Complementos de Firefox», que abre la página de Ferry en AMO en ese navegador (desde ahí se actualiza sola; en una variante que Ferry no conoce, en el navegador predeterminado). «Instalarla desde un archivo» descarga ese `.xpi` de la release de su versión (comprobado con SHA256SUMS), lo abren en el navegador para instalarlo para siempre o muestran un chip para arrastrarlo; si no hay `.xpi`, la guía temporal de siempre.
- [x] Manejador del protocolo `magnet:` y asociación con archivos `.torrent` (opción del instalador: aparece en «Abrir con» y solo se queda con lo que ningún otro programa abre).
- [x] **Ajustes → Navegador** muestra los navegadores instalados (Chrome, Edge, Firefox, Brave, Opera, Opera GX, Vivaldi, Zen, Helium, Chromium, LibreWolf, Floorp, Waterfox, Thorium), detectados en sus carpetas habituales o en App Paths, y no abre ninguno (los Chromium bloquean sus páginas internas desde fuera y abrían una ventana entera): Ferry copia la dirección de su página de extensiones (chrome://, helium://, edge://…) y muestra tres pasos con un dibujo de cada uno: pegar la dirección, activar el modo de desarrollador y **arrastrar la carpeta** (un chip que se arrastra como desde el Explorador) a la página. En Firefox, los pasos son pegar about:debugging y la ruta de manifest.json en «Nombre de archivo» de «Cargar complemento temporal…». «¿No está? Otro Chromium / Otro basado en Firefox» para el resto. El host de native messaging se registra también para las variantes de Firefox.
- [x] **Ajustes → Navegador:** Ferry lleva la extensión dentro; al elegir el navegador la escribe en una carpeta, copia su ruta y abre la página de extensiones. Muestra si la extensión está conectada (y desde qué navegador). Al abrir, Ferry reescribe la carpeta de la extensión si quedó vieja tras una actualización (el navegador la carga al reiniciarse o con «Recargar»).
- [x] Popup de la extensión rediseñado con el estilo de la app: estado en vivo (descargas activas y velocidad), botón «Abrir Ferry», en inglés y español.

### Servicios debrid (como JDownloader)
- [x] Real-Debrid, AllDebrid, Premiumize y TorBox: en Ajustes → Debrid se pone la clave de API de cada uno (con «Obtener clave» y la comprobación de la cuenta: usuario y fecha de fin del premium). Las claves se guardan cifradas con DPAPI para el usuario de Windows y solo se mandan a su servicio, por HTTPS con WinHTTP.
- [x] Al añadir un enlace de un servidor de archivos (rapidgator, 1fichier, mega…), el primer servicio activo que lo admite (según su lista de dominios, guardada 6 h) da el enlace directo y el nombre real; la descarga cae en la carpeta de su categoría. Mientras tanto aparece como «Obteniendo el enlace…». Los magnets que el servicio ya tiene en caché se convierten en un enlace por archivo.
- [x] Si falla, queda en «Con error» con el motivo (p. ej. «Real-Debrid: hoster unavailable»); «Reintentar» pide un enlace nuevo al servicio, porque los enlaces directos caducan.
- [x] Probado con un servidor falso que imita las cuatro API (`FERRY_DEBRID_TEST`). Falta probarlo con cuentas reales.
- [x] Respaldo entre servicios: un enlace solo va a los servicios que admiten su host, en orden, y si uno falla se prueba el siguiente.
- [x] Torrents (magnets y `.torrent`) por debrid: si un servicio ya lo tiene en caché, se baja directo de él; si no, se quita de la cuenta del servicio y Ferry lo descarga por P2P.
- [x] Elegir archivos también con debrid: si el servicio tiene en caché un magnet con varios archivos, Ferry pregunta cuáles bajar (con los nombres y tamaños del servicio) y solo añade esos. Mientras no contestas queda en pausa en la lista; «Reanudar» o «Elegir archivos…» vuelven a preguntar. Los enlaces solo se guardan en memoria (caducan): si cierras Ferry sin contestar, al abrirlo se piden de nuevo al servicio y vuelve a preguntar. En un `.torrent`, lo elegido se reconoce por nombre y tamaño (dos `cover.jpg` de carpetas distintas ya no se confunden), y «Reintentar» un archivo de un magnet pide solo ese archivo. Lo que quedó en «Obteniendo el enlace…» al cerrar Ferry se vuelve a pedir al abrirlo. Con Real-Debrid la lista sale de los archivos del torrent y los enlaces directos se piden solo para los archivos elegidos (antes, uno por cada archivo antes de preguntar); si Real-Debrid juntó los archivos en un solo `.rar`, Ferry pregunta al siguiente servicio (p. ej. TorBox, que da los archivos sueltos) y solo usa el `.rar` si ningún otro lo tiene. Si eliges todos los archivos, baja el `.rar` (una sola descarga); si eliges algunos, los baja sueltos del otro servicio. La lista muestra la carpeta de cada archivo dentro del torrent (`Disc 1\cover.jpg`, `Disc 2\cover.jpg`) y Ferry baja exactamente el que elegiste, aunque otro se llame igual y pese lo mismo. Lo que bajas por debrid queda en las mismas carpetas del torrent, como con P2P.
- [x] Origen de cada descarga: una etiqueta en la lista (y «Origen» en Detalles) dice de dónde viene: P2P, Real-Debrid, TorBox, AllDebrid o Premiumize. Las descargas por debrid de antes de esto salen como «Debrid».
- [x] Lista de archivos en árbol (P2P y debrid): carpetas plegables con su tamaño, casilla por carpeta (marca o desmarca todo lo de dentro, con guion si solo hay una parte), y «Contraer todo» / «Expandir todo».
- [x] Un torrent por debrid ocupa una sola fila, como P2P: progreso y velocidad sumados, «N de M archivos», y pausar / reanudar / reintentar / quitar actúan sobre todos sus archivos. Un solo aviso cuando termina el torrent entero.
- [x] El árbol de archivos de un torrent agrupado se despliega dentro de su propia fila (con la píldora «N de M archivos» o el icono de carpeta), con barrita de progreso por archivo y carpetas que se pliegan.
- [x] Quitar un torrent mandando los archivos a la Papelera también borra sus carpetas que quedan vacías (nunca la carpeta de descargas).
- [x] «Comprobar checksum» ya no sale en un torrent agrupado (es para un solo archivo).
- [x] Arreglado: Suprimir y luego Enter abría el archivo en vez de confirmar la eliminación.
- [x] Arreglado: reintentar un archivo de debrid dentro de una carpeta del torrent la anidaba dos veces.
- [x] Enlaces de debrid que nacen rotos y hosters caídos (visto el 2026-12-13 con ClicknUpload en Real-Debrid: `503` con `X-Error: failed_generation`). Antes de pedir el enlace, Ferry mira si el hoster está caído en el servicio (Real-Debrid: `/hosts/status`; AllDebrid: `/hosts`; se guarda 10 min) y, si lo está, pasa al siguiente servicio que lo admita. Si ninguno puede, la fila lo dice en palabras: «ClicknUpload está caído en Real-Debrid ahora mismo. Prueba más tarde.» Una descarga por debrid que falla por la red o con un 5xx se reintenta sola (5 s, 10 s, 20 s…) con un enlace nuevo, y desde el segundo intento se pregunta antes a los otros servicios. Comprobado con un Real-Debrid de prueba local.
- [x] Detalles en una ventana baja: si no cabe todo, se esconden la gráfica y la línea de pico/promedio, el nombre queda en dos líneas y las filas se juntan, para que Carpeta y Enlace sigan a la vista.
- [x] La extensión saluda a Ferry al abrir el navegador y cada minuto, así Ajustes → Navegador la marca conectada sin abrir su ventana (antes, en Chrome, solo al abrirla).
- [x] Ventanas del navegador (Añadir descarga y progreso): arriba solo al abrirse, luego ventanas normales que el navegador puede tapar. Al terminar, la de progreso tiene «Cerrar».
- [x] Una sola sesión de red para toda la app: guarda el proxy que encontró Windows y reusa conexiones (la prueba del enlace del navegador ya no empieza de cero).
- [x] Botones en el orden de ABDM: en «Añadir descarga», Añadir en pausa · Descargar a la izquierda y Cancelar a la derecha; en el progreso, Abrir · Abrir carpeta (o Pausar, Reintentar) a la izquierda y Cerrar / Cancelar a la derecha.
- [x] La extensión toma la descarga más rápido: la prueba del enlace ya confirma que Ferry está abierto (sin un /ping antes) y las cookies se leen una sola vez.
- [x] Límites de cada servicio debrid, para no romper sus términos. Sus términos y ayudas (revisados el 2026-12-10) no dan cifras de conexiones; lo que sí dan sus API se respeta: Real-Debrid dice con cada enlace cuántas conexiones permite para ese archivo (`chunks`) y AllDebrid limita algunas descargas a la vez por servidor (`limitSimuDl`). Además, Ajustes → Debrid: conexiones por archivo (8 por defecto) y descargas a la vez por servicio (4); las demás esperan («Esperando a Real-Debrid») y empiezan solas cuando termina una. Los errores de «demasiadas descargas» de Real-Debrid (21) y AllDebrid se explican en la fila. Comprobado con un Real-Debrid de prueba local: con `chunks` 2 y «2 a la vez», nunca hubo más de 2 conexiones por archivo ni más de 2 archivos a la vez. En uso real (2026-12-10) un archivo de Rapidgator por partes vía debrid bajó y se extrajo bien.
- [x] Controles por archivo dentro de un torrent agrupado: al pasar el ratón por un archivo, pausar / reanudar / reintentar y quitar (con el aviso de siempre).
- [x] Extraer automáticamente con el 7-Zip incluido (7z.exe + 7z.dll 26.06, del `.msi` oficial x64, comprobado por SHA-256 en el build): ZIP, RAR, 7z y TAR, también por partes (`.part1.rar`, `.r00`, `.7z.001`, `.z01`). Empieza cuando todas las partes de ese comprimido que hay en la lista están completas y está la primera; extrae en una carpeta nueva con su nombre («Nombre», «Nombre (2)»…). La fila dice «Extrayendo… 45 %», «Extraído» o por qué no se pudo (contraseña, falta una parte, sin espacio). Ajustes → Descargas: extraer (activado) y después borrar los comprimidos (desactivado). «Extraer» en el menú de una descarga la vuelve a intentar. Abrir / Mostrar en carpeta van a la carpeta extraída.
- [x] Contraseñas para comprimidos: primero sin contraseña, luego las guardadas en Ajustes → Descargas → Contraseñas, en orden (a la vista y sin cifrar: casi siempre son las que publica cada web; las claves de debrid sí van cifradas). Si ninguna sirve, la fila dice que tiene contraseña y el menú ofrece «Extraer con contraseña…» (con «probarla también en otros comprimidos», que la guarda). Van a 7-Zip por su entrada (`-sccUTF-8`, sirven ñ y €), nunca en la línea de comandos. En Ajustes la lista va plegada en una línea («Contraseñas guardadas (2)») y se despliega al hacer clic.
- [x] Lo que se está extrayendo (o espera para extraer) cuenta como activo: sale en «Activas» y no en «Completas», «Quitar completadas» no lo quita de la lista (así se sigue viendo el progreso), y «Suspender / Apagar al terminar» espera a que acabe la extracción.
- [x] Ferry aparece en «Selecciona una aplicación para abrir este vínculo magnet» y en Aplicaciones predeterminadas aunque otro programa (qBittorrent…) ya tenga los magnet: el instalador lo declara en RegisteredApplications (magnet y .torrent).
- [x] Arrastrar las descargas terminadas fuera de Ferry (a una carpeta, al escritorio u otro programa), desde la lista (una o varias seleccionadas) y desde la ventana de descarga terminada. Siempre copia. Un torrent arrastra su carpeta. Las que ya se extrajeron, o se están extrayendo, no.
- [x] Ajustes ya no se corta por la derecha en español con la ventana pequeña: las casillas con texto largo bajan a una segunda línea en vez de ensanchar todo.
- [x] Borrar los comprimidos solo si la extracción salió limpia: 7-Zip comprueba el CRC de cada archivo al extraer; con un error o un aviso, el comprimido se queda.
- [x] Sonidos propios al extraer (tres notas que suben, Mi-Sol#-Si) y al fallar (dos notas graves a medio tono), sintetizados como los demás.
- [x] El difuminado arriba y abajo de Ajustes usa el color del diálogo (antes se veía una franja más clara).
- [x] Reanudar una extracción cortada al cerrar Ferry o apagar la PC: el historial guarda «extrayendo», y al abrir Ferry la vuelve a empezar. La carpeta a medias lleva un archivo oculto `.ferry-extracting` y se reemplaza en vez de crear «Nombre (2)».
- [x] **Extraer gasta muchos recursos** (medido el 2026-12-10 en la PC del autor: i5-10300H, 4 núcleos / 8 hilos, NVMe). Un 7z de prueba de 573 MiB → 1 GiB, con el comando exacto de Ferry y el 7-Zip 26.06 incluido:

  | 7-Zip | Tiempo | CPU media / pico | RAM pico |
  |---|---|---|---|
  | Como hoy (todos los hilos) | 4,1 s | 33 % / 71 % | **1,6 GB** |
  | `-mmt2` | 5,5 s | 20 % / 25 % | 0,4 GB |
  | `-mmt1` | 9,1 s | 11 % / 13 % | 43 MB |

  Además, Ferry extrae **varios a la vez**: en el uso real, dos 7z terminaron con 2 s de diferencia y se extrajeron en paralelo, cada uno con su 7-Zip (≈3 GB de RAM juntos). Cada extracción empieza 1–2 s después de terminar la descarga (el sondeo de 1 s).
  Hecho: dos modos en Ajustes → Descargas. **Ligero** (por defecto): un comprimido a la vez (los demás dicen «Esperando para extraer»), 7-Zip con `-mmt2` y prioridad por debajo de lo normal. **Rápido**: como antes, todos a la vez con todos los hilos.
- [x] Al quitar una descarga ya extraída, una segunda casilla en el aviso, desmarcada: «Borrar también la carpeta extraída (Nombre)». «Borrar también los archivos» sigue borrando solo lo descargado.
- [x] Ajustes: sin difuminado al hacer scroll (los degradados se veían con franjas). Ahora una línea fina marca el borde de arriba o de abajo cuando hay más, junto a la pastilla «Más abajo / Volver arriba».
- [x] Extraer también `.tar.gz`, `.tgz`, `.tar.bz2`, `.tar.xz` (dos pasos: sale el `.tar`, se abre y se borra) y `.gz`, `.bz2`, `.xz` sueltos.
- [x] Al quitar una descarga con «Borrar también los archivos del disco», se borran para siempre en lugar de ir a la papelera (el aviso dice que no se puede deshacer). Ya no se usa la librería `trash`.

### Fase 3 — Torrents (paridad con Rayburst)
- [x] Magnets y archivos `.torrent` («Abrir .torrent…» en Nueva descarga, la línea de comandos o doble clic). Se sigue la descarga real después de los metadatos del magnet (`followedBy`), y termina al completarse (sin sembrar, `--seed-time=0`).
- [x] Selección de archivos dentro del torrent: «Elegir archivos…» en el menú de clic derecho (cuando ya se conocen los archivos). Ferry pausa, cambia `select-file` y reanuda. aria2-next guarda los trozos de lo que no elegiste en un archivo oculto `.<hash>.parts`, que Ferry borra al terminar. Al abrir un `.torrent` con varios archivos, Ferry pregunta antes qué archivos bajar. Con un magnet pregunta en cuanto llegan los metadatos (`--pause-metadata`): la descarga espera en pausa hasta que eliges; si se cancela, se queda en pausa en la lista. Si cierras Ferry sin contestar, vuelve a preguntar al abrirlo. Antes de reanudar un magnet así, Ferry fija `select-file`: aria2-next 3.1 deja colgadas al 100 % (nunca «completadas») las descargas paradas por `pause-metadata` si se reanudan sin cambiarlo.
- [x] Ventana «Añadir torrent» para magnets y `.torrent` que llegan de fuera de Ferry (navegador, protocolo `magnet:`, doble clic): como «Añadir descarga», con la carpeta (y las recientes), el árbol de archivos con casillas, «Todo» / «Nada», el tamaño de lo elegido y Descargar · Añadir en pausa · Cancelar. Un `.torrent` muestra su lista al momento; un magnet dice «Obteniendo la lista de archivos…» mientras llegan los metadatos (o el servicio debrid contesta) y ofrece «Descargar todo» sin esperar. Si un servicio debrid lo tiene en caché, lo dice («Real-Debrid lo tiene listo»). Cancelar lo quita de la lista. Dentro de la app (Nueva descarga, «Abrir .torrent…») sigue el diálogo de siempre.
- [x] Panel de detalles: pares conectados, semillas, trackers, subido, ratio y velocidad de subida.
- [x] Ajustes → Descargas → Torrents: DHT, PEX, solo conexiones cifradas, y seguir compartiendo al terminar hasta un ratio (1–10) o unas horas (0 = sin límite). Mientras comparte, el torrent sale como completado («Compartiendo · ↑ 1,2 MB/s»): se avisa y se extrae al terminar de bajar. Los cambios reinician el motor (las descargas siguen).

### Fase 4 — Vídeo de sitios web (yt-dlp + ffmpeg + Deno) · hecha
Prioridad alta: es lo que más se pide en un gestor de descargas y cubre también HLS/DASH. Un complemento opcional: si no se instala, Ferry pesa y consume lo mismo que ahora, y yt-dlp/ffmpeg solo corren mientras descargan.
- [x] **Complemento «Vídeo»** (Ajustes → Vídeo): «Instalar» baja `yt-dlp.exe` nightly (la que recomiendan sus autores; comprobado con su `SHA2-256SUMS`) y el build de ffmpeg de yt-dlp (`checksums.sha256`), a `%LOCALAPPDATA%\Ferry\tools`. Unos 115 MB de descarga y 210 MB en disco, con barra de progreso; se puede quitar. No va en el instalador ni en el zip.
- [x] yt-dlp se actualiza solo: un minuto después de abrir y cada 12 h, con su checksum. Deno va con el complemento desde la versión siguiente a la 0.6.0: sin él YouTube aún llega a 2160p, pero yt-dlp avisa de que ese modo está obsoleto y faltan formatos. Quien ya tenía el complemento lo recibe solo; se renueva una vez al mes como mucho (pesa 42 MB).
- [x] Detección: al pegar un enlace a una página (sin extensión de archivo) o un `.m3u8`/`.mpd` en Nueva descarga, o desde la extensión, Ferry pregunta a yt-dlp (`-J`). Si no hay vídeo, sigue como descarga normal; «Descargar como archivo» también.
- [x] Opciones: calidad (la mejor y las alturas que tenga, con tamaño aproximado), solo audio (m4a, mp3, opus, con portada), contenedor (mp4 con H.264 primero, para que lo abra cualquier reproductor, o mkv), subtítulos incrustados (español e inglés) y metadatos. Se recuerdan las últimas elegidas; «Guardar en» va a la carpeta Vídeo o Música según lo elegido.
- [x] Listas de reproducción: elegir qué vídeos bajar (Todos / Ninguno); cada vídeo es una descarga en la lista.
- [x] Descarga: yt-dlp baja con trozos en paralelo (`-N 4`); progreso, velocidad y tiempo en la lista normal, pausa y reanudación (sigue con los `.part`, también al reabrir Ferry), límite de velocidad, dos a la vez, estados «Uniendo vídeo y audio…» y «Convirtiendo el audio…». No se usa aria2 como descargador externo: con él yt-dlp no informa el progreso.
- [x] Cookies, página y user agent: los que manda la extensión, como cabeceras (`--add-headers`); nunca se leen los perfiles del navegador.
- [x] HLS/DASH en cualquier página: la extensión ve los `.m3u8`/`.mpd` que carga la pestaña y los ofrece en el popup.
- [x] Extensión 0.2.0: «Descargar vídeo con Ferry» en el clic derecho (página, vídeo, enlace) y «Vídeo de la página» en el popup. Si algún día se publica en las tiendas, esa parte no va (la tienda de Chrome prohíbe descargar de YouTube).
- [x] Errores en palabras: vídeo privado, por edad, no disponible en tu país, hace falta iniciar sesión, yt-dlp desactualizado.
- [x] **Detección más rápida**: lo que contesta yt-dlp (`-J`) se guarda 10 minutos por enlace y la descarga lo usa con `--load-info-json` (sin volver a preguntar al sitio, si tiene menos de 2 h). Cuando el botón de la extensión lleva un momento sobre un vídeo, Ferry ya pregunta en segundo plano (dos a la vez como mucho, solo si Ferry está abierto).
- [x] **Presets** (Ajustes → Vídeo), uno para vídeo («La mejor calidad · MP4», «1080p», «720p») y otro para audio (MP3, M4A), o «Preguntar cada vez» (por defecto); el diálogo tiene «Descargar así a partir de ahora». Desde el navegador (botón sobre los vídeos, popup o clic derecho) se abre una ventana pequeña como la de «Añadir descarga», sin abrir Ferry entero: pregunta Vídeo o Audio; con preset solo pide dónde guardar (Descargas por defecto, o Vídeo/Música) y el nombre, y «Cambiar» muestra las calidades; sin preset, las calidades salen ahí mismo. Luego la ventana de progreso. Los enlaces pegados en Ferry usan el diálogo completo. Con uno elegido, la descarga empieza al momento sin diálogo (las listas siguen preguntando) y, desde la extensión, sin abrir Ferry; el nombre sale del título de la pestaña y luego del que da yt-dlp.
- [x] El botón no sale en miniaturas, previsualizaciones ni mini reproductores.
- [x] yt-dlp en su versión de carpeta (`yt-dlp_win.zip`): arranca en ~1 s en vez de 2,5 s (la de un solo exe se descomprime en cada uso). Cada versión en su carpeta, así actualizar no toca la que está corriendo; las instalaciones de 0.4.0 se pasan solas en la siguiente comprobación. Si se pulsa descargar mientras la consulta en segundo plano sigue, la descarga la espera en vez de preguntar otra vez.
- Presentación: «vídeo de sitios web», sin nombrar YouTube en el README, el sitio ni las capturas. Licencias: yt-dlp es dominio público (Unlicense); ffmpeg (GPL) se baja aparte, no va dentro de Ferry.

### Fase 5 — Control avanzado
- [x] Límite de velocidad global y por descarga. El general, al hacer clic en la tarjeta de velocidad o desde el menú de la bandeja (sin límite, 1, 5, 10, 25 MB/s o personalizado); el de cada descarga, desde el menú de clic derecho. Los dos se guardan (el de cada descarga, también en la sesión de aria2) y se ven en la tarjeta y en los detalles.
- [x] Horario: descargar solo entre dos horas (Ajustes → Descargas, también cruzando la medianoche). Fuera de ese horario pausa lo que esté descargando y lo reanuda al llegar la hora; la tarjeta de velocidad dice «En pausa hasta las HH:MM».
- [x] Al terminar todo: suspender o apagar el equipo (Ajustes → Descargas o menú de la bandeja), una sola vez, con un aviso de 60 s para cancelar.
- [x] Horario por días de la semana (Lun–Dom). Si la ventana cruza la medianoche, la madrugada cuenta como parte del día en que empezó. La tarjeta dice «En pausa hasta el lun 01:00» si no abre hoy.
- [x] Categorías automáticas por extensión, con una carpeta por categoría.
- [x] Varias descargas seguidas del navegador (p. ej. las partes de un archivo grande de Google Drive) ya no abren una ventana cada una: van en cola en la misma ventana «Añadir descarga», que dice cuántas esperan («2 descargas más en espera después de esta») y ofrece «Descargar todas aquí» con la misma carpeta. La X cierra la ventana y descarta las que esperan.
- [x] Colas con prioridad: Alta, Normal y Baja (menú de clic derecho). La siguiente en empezar es siempre de la cola más alta que tenga algo; no se para nada de lo que ya está bajando. Se conserva en los reintentos y al reiniciar.
- [x] Proxy HTTP para las descargas (Ajustes → Descargas, `all-proxy` de aria2).
- [x] Proxy SOCKS5 (`socks5://host:puerto`) y «Usar el proxy de Windows»: lee el proxy manual de Windows (Configuración → Red → Proxy). Los scripts automáticos (PAC) no se pueden usar con aria2.
- [x] Reintentos automáticos: aria2 reintenta cada conexión (`--max-tries=5 --retry-wait=3`) y, si la descarga falla por la red, Ferry la vuelve a lanzar sola hasta N veces (3 por defecto, configurable) tras 5, 10, 20 s… sin avisar del error hasta el último intento. Los reintentos (y «Reintentar») conservan las cookies que mandó el navegador, solo en memoria. Un 4xx (403, 404…) no se reintenta, salvo 408 y 429, y el error se explica en palabras.
- [x] «Comprobar checksum…» en el menú de una descarga completada: calcula el hash (por partes, sin cargar el archivo en memoria) y lo compara con el que pegues. SHA-256, SHA-1 o MD5 según la longitud de lo que pegues.
- [x] Checksum al añadir (campo «Checksum» en Nueva descarga, un solo enlace): aria2 comprueba el archivo al terminar y, si no coincide, falla con «El checksum no coincide» sin reintentar.
- [x] Detalles de la conexión (menú de clic derecho): mapa de los trozos, conexiones, servidor y dirección reales tras las redirecciones, los pares de un torrent y, al pulsar «Preguntar al servidor», sus cabeceras (sin las cookies).
- [x] Debrid-Link: enlaces, torrents en caché y estado de la cuenta, como los demás. De los torrents de la cuenta solo se quita el que añadió Ferry.
- [x] **Apagar, hibernar o suspender sin perder progreso** (idea del autor, 2026-12-23; hecho el 2026-12-24, en la 0.8.0).
  - [x] Medido antes: al cerrar Windows se perdían hasta unos 10 s de descarga (el motor apunta su avance cada 10 s), y una descarga añadida hacía menos de 30 s quedaba en «Interrumpida». Despidiéndose bien no se pierde nada y tarda menos de 0,1 s.
  - [x] Apagar, reiniciar o cerrar sesión en Windows: Ferry se cierra antes que el motor, guarda y termina (`WM_ENDSESSION`). Además la lista se guarda en disco en cuanto se añade, pausa o reanuda algo, por si se va la luz.
  - [x] Suspender e hibernar: pausa y guarda antes de dormir (`WM_POWERBROADCAST` en Windows, `PrepareForSleep` de logind con un retraso en Linux). Al despertar espera a que haya conexión y sigue solo con lo que estaba descargando, también los vídeos. Si el PC se apaga estando dormido, sigue al abrir Ferry.
  - [x] Un enlace de debrid caducado se pide de nuevo y continúa desde donde estaba, también al darle a Reintentar.
  - [x] Ajustes → Descargas → «Tras suspender o apagar»: seguir solo (por defecto) o dejarlo en pausa.
  - [x] Arreglado de paso: lo que el horario tenía en pausa al cerrar Ferry no seguía si se abría dentro del horario, y los vídeos no hacían caso al horario.
  - [x] Suspensión de verdad en Windows (2026-12-24, portátil del autor, 11 s dormido): pausó y guardó antes de dormir, siguió solo 3 s después de volver y los dos archivos quedaron idénticos. En Linux se suspendió y se cortó la corriente de una máquina virtual.
  - [ ] Falta en Windows un apagado y una hibernación de verdad (hasta ahora, con los mismos avisos que manda Windows).
- [x] Iconos en Windows 10 (issue 2, 2026-12-25, en la 0.8.1): usaban una fuente que solo trae Windows 11 y no se veía ninguno. Ferry y su instalador llevan ahora los suyos y los usan cuando falta. Confirmado en un Windows 10 real por quien abrió el issue.
- [ ] (En pausa) Offcloud y LinkSnappy. Offcloud no documenta cómo saber qué servidores admite ni cómo comprobar la cuenta; LinkSnappy pide usuario y contraseña en la dirección en vez de una clave.
- [x] Carpetas de servidores (mega, 1fichier, mediafire, rapidgator, turbobit) con Real-Debrid o AllDebrid: Ferry pregunta qué archivos bajar y cada uno va por su enlace, en una sola fila. Si la carpeta no se puede leer, lo dice y no baja nada. Contraseñas de enlaces: si hace falta, Ferry la pide y lo vuelve a intentar (también en «Contraseña del enlace…», clic derecho). Probado con un servicio simulado; con cuentas reales lo prueban los usuarios, que avisan con un issue (hay plantilla).

### Fase 6 — Pulido y distribución
- [x] Instalador propio (`crates/setup`, Slint, sin Inno ni NSIS): instala para el usuario en `%LOCALAPPDATA%\Programs\Ferry` sin admin, con acceso en Inicio, entrada en Configuración → Aplicaciones y desinstalador; opciones de escritorio, iniciar con Windows y torrents. Diseño tipo tarjeta. La versión portable (zip) sigue disponible.
- [x] Actualización en un clic: un Ferry instalado baja el `Ferry-Setup.exe` nuevo, lo comprueba con `SHA256SUMS.txt` y lo ejecuta con `--update` (cierra, instala y vuelve a abrir). Ajustes → Actualizaciones: «Comprobar ahora» y búsqueda automática opcional. La búsqueda automática se hace nada más abrir (si no hay red, reintenta cada minuto durante un rato) y luego cada 12 h. Al actualizar desde Ferry, el instalador sale en una ventana pequeña solo con el progreso: sin opciones (se mantienen las que había) ni pantalla final; abre Ferry y se cierra. Al abrir, Ferry borra de `%TEMP%` los instaladores que dejaron las actualizaciones anteriores.
- [x] El motor (aria2-next) se actualiza solo desde sus releases de GitHub: misma versión mayor, comprobado con su archivo de checksums, se cambia el exe y se reinicia cuando no hay descargas en curso (si el nuevo no arranca, vuelve al anterior). El instalador no reemplaza un motor más nuevo por el que lleva dentro.
- [x] La X pregunta la primera vez si dejar Ferry en la bandeja o salir (se cambia en Ajustes). Lista de categorías plegable (plegada por defecto).
- [x] Idiomas: inglés y español (`lang/es/LC_MESSAGES/ferry.po`).
- [x] Textos listos para traducir: todos están en un solo archivo `.po` por idioma. Añadir un idioma es añadir ese archivo (guía en [lang/README.md](lang/README.md)); lo que falte sale en inglés.
- [ ] Más idiomas: los traduce la comunidad. Con más de cuatro o cinco, el selector de Ajustes tendrá que pasar a una lista desplegable.
- [x] Importar una lista de enlaces (Nueva descarga → «Importar lista…»): saca los enlaces de un .txt, .csv, .json… y entran como cola de descarga. Exportar se descartó.

## Presupuesto de rendimiento (no negociable)

- RAM total (interfaz + aria2) en reposo: **< 40 MB**.
- CPU en reposo con la ventana abierta: **~0 %** (sin redibujos si nada cambia).
- Ejecutable: **< 12 MB** (sin contar aria2).
- Arranque: **< 300 ms** hasta ver la ventana.

Medido el 5 de diciembre de 2026 (3000 descargas en el historial): memoria privada de Ferry + aria2 ~24 MB en reposo; CPU ~0,01 % oculto en la bandeja y ~0,4–0,7 % con la ventana abierta; arranque 70–210 ms.

## Cómo compilar

```powershell
$env:CARGO_TARGET_DIR = "$env:TEMP\ferry-target"   # evita el límite de 260 caracteres de Windows
cargo build --release
```

Pon `aria2-next.exe` ([releases](https://github.com/AnInsomniacy/aria2-next/releases)) junto a `ferry.exe`. Ferry busca el motor así:
1. `aria2-next.exe` o `aria2c.exe` junto a `ferry.exe`.
2. La variable de entorno `FERRY_ARIA2` (o `NIMBO_ARIA2`).
3. `aria2c` en el `PATH`.

### Publicación

- [x] Licencia GPL-3.0-only (Slint se usa con su licencia GPL-3.0). aria2-next (GPL-2.0-or-later) va como programa aparte con su licencia y enlace a su código; las demás crates son MIT/Apache/BSD/Zlib/ISC y sus avisos van en `THIRD-PARTY-LICENSES.txt`.
- [x] GitHub Actions compila en cada push y, con una etiqueta `v*`, publica el zip, las extensiones y `SHA256SUMS.txt` en Releases.
- [x] Página web en `docs/` (GitHub Pages): https://xjuanfxx.github.io/ferry/
- [ ] (Irrelevante por ahora) Firmar el exe (evita avisos de SmartScreen/Defender). Aplicar a la SignPath Foundation cuando el proyecto tenga uso (estrellas, descargas, comunidad); plan B, el certificado de Certum para código abierto.

## Importantísimo, cuando esté todo lo demás

- [ ] **Versiones para Linux (hecha, desde la 0.7.0) y macOS.** Slint y aria2 son multiplataforma; hay que rehacer lo propio de Windows (instalador, bandeja, registro, actualizador, conexión con el navegador, arrastrar archivos, suspender / apagar).
  - **Linux**, por pasos:
    - [x] Separar en el código lo que es solo de Windows, sin cambiar nada allí (`src/sys`).
    - [x] Que Ferry abra y descargue en Linux (probado en WSL con X11 y Wayland), con el mismo diseño: letras e iconos equivalentes a los de Windows incluidos, y claves guardadas en el llavero del escritorio.
    - [x] Bandeja, avisos, abrir carpetas, suspender / apagar, iniciar con el sistema, conexión con el navegador y complemento de vídeo, con los mismos textos de Ajustes que en Windows. Probado en WSL con el escritorio XFCE y Chrome; suspender y apagar, con un simulador. Diferencias: arrastrar archivos fuera de Ferry no es posible en Linux, GNOME solo muestra la bandeja con una extensión, y un navegador instalado como Flatpak no puede abrir Ferry si está cerrado.
    - [x] **AppImage** (`tools/appimage.sh`): un archivo de 19 MB con aria2-next, 7-Zip, las licencias y las librerías que falten en el sistema. Se añade al menú de aplicaciones (se puede quitar en Ajustes), abre magnet y `.torrent`, y se actualiza en un clic. Probado en contenedores de Debian 12, Fedora, Arch y openSUSE; pide glibc 2.35 o más nueva (Ubuntu 22.04, Debian 12).
    - [x] **Probarlo en un escritorio Linux de verdad**: Fedora 45 en una máquina virtual, con GNOME 51 y KDE Plasma 6.8 en Wayland, en español e inglés. Firefox (también en Flatpak), LibreWolf, Brave y Chromium funcionan de verdad con la extensión; Edge, Vivaldi, Opera, Zen, Floorp, Waterfox, Helium y Thorium solo se detectan. Un navegador Flatpak o Snap usa Ferry si está abierto; si está cerrado, descarga él. `vendor/softbuffer` lleva un arreglo para que Ferry no se congele en KDE.
    - [x] El AppImage y su línea de `SHA256SUMS.txt` van en las versiones publicadas desde la 0.7.0, a la vez que los archivos de Windows. La actualización en un clic, comprobada con la versión publicada: de la 0.6.1 a la 0.7.0 en Fedora 45 con KDE. La web y el README ya hablan de los dos sistemas.
    - [x] La ficha de Firefox (addons.mozilla.org) dice «Windows y Linux». Sus textos salen de `store/firefox.md` («Update Firefox listing» en GitHub Actions los envía).
    - [ ] **Flatpak** después: aísla la aplicación, y eso complica el navegador y apagar el equipo.
    - [ ] `.deb`, `.rpm` y AUR: solo si se piden.
  - **El nombre sigue siendo Ferry.** Ya hay otro gestor llamado así en Linux (codesxlab/ferry, que planea Windows para 2027). AppImage y Flatpak no chocan con él (en Flatpak, el identificador sería `io.github.xjuanfxx.Ferry`); la carpeta de ajustes tiene que ser distinta de la suya. En `.deb`, `.rpm` y AUR el paquete `ferry` sí chocaría: se decide si llega el momento.
  - macOS, después de Linux: hace falta un Mac para probarlo.

## Para el final

Irrelevante por ahora: lo que cuesta dinero o depende de otros.

- [ ] Publicar la extensión en Chrome Web Store, Edge Add-ons y AMO. La tienda de Chrome cobra una cuota.
  - [x] Firefox: en la tienda (AMO) desde el 2026-12-15 (0.2.4); desde ahí se actualiza sola. Ajustes → Navegador abre su página, con el `.xpi` como alternativa.
  - Chrome y Edge: al final. La versión para sus tiendas irá sin el botón de vídeo, la opción del popup ni el clic derecho en YouTube (youtube.com, music.youtube.com, youtu.be y reproductores incrustados); pegar el enlace en Ferry sigue funcionando. Ferry tendrá que aceptar el ID que asigna cada tienda. Edge Add-ons también es gratis: Ferry abriría su página o la registraría (`ExternalExtensions` con `update_url`) para que Edge pregunte al abrirse. Con la tienda de Chrome ($5), lo mismo para Chrome, Brave, Vivaldi, Opera y Helium. El registro con un `.crx` local no sirve en Windows.
- [x] Ajuste (Ajustes → Navegador, apagado por defecto): dejar al navegador los archivos de menos de X MB y las descargas de ciertos sitios.
