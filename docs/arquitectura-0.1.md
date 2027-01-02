# Ateneo 0.1 — Arquitectura y orden de construcción

Nov 27, 2026 · James Paul Vizuete Davila

Este documento fija la estructura, las decisiones técnicas y el orden de trabajo de la versión 0.1 (Cimientos). Completa a `docs/planificacion.md`, que sigue siendo la referencia para el producto y los mockups.

## Alcance

| Entra en la 0.1 | Pasa a la 0.2 |
|---|---|
| Instalación por consola (cliclack), `ateneo.toml` y estados del sitio | Inicio de sesión con Google y Microsoft, y dominios permitidos |
| Modelo de datos completo; las tablas de lectores se crean, pero no se usan todavía | Cuentas de lector, "Mis datos" y vincular otro acceso |
| Cuentas del personal con correo y contraseña (argon2id), roles y 2FA (TOTP con 10 códigos de respaldo) | Paso 4 del asistente (Google o Microsoft) |
| Depósito, sitio público, búsqueda (Tantivy) y OAI-PMH | Respaldos programados y cifrados (age), con destinos OpenDAL y "Probar restauración" |
| ARK para cada obra | Handle anterior, que llega con la importación desde DSpace |
| `ateneo backup now`: local, sin cifrar, solo para datos de prueba | |
| `ateneo backup restore`, `ateneo update`, `ateneo export` y `ateneo uninstall` | Exportación cifrada (age) |
| Módulo de IA vacío (`ateneo-mod-ai`) y texto de cada página de los PDF | |

Como la 0.1 no tiene respaldos programados, el valor por defecto "Respaldos: locales, diarios a las 02:00" se activa en la 0.2.

## Workspace

```
ateneo/
├── Cargo.toml              workspace
├── deny.toml               reglas de cargo-deny
├── crates/
│   ├── ateneo/             binario
│   │   ├── src/
│   │   │   ├── cli/        init, config, admin, status, verify, backup, export, update, uninstall, reindex
│   │   │   ├── server/     arranque de Axum y rutas
│   │   │   ├── api/        API del panel
│   │   │   ├── site/       sitio público con minijinja
│   │   │   ├── oai/        OAI-PMH
│   │   │   └── panel/      archivos del panel con rust-embed
│   │   ├── templates/      plantillas minijinja
│   │   └── dist/           panel compilado (fuera de git, dentro del paquete)
│   ├── ateneo-core/
│   │   ├── migrations/     migraciones centrales
│   │   ├── .sqlx/          consultas preparadas para compilar sin base
│   │   └── src/
│   │       ├── config/     ateneo.toml y tabla settings
│   │       ├── db/         conexión y migraciones centrales
│   │       ├── auth/       usuarios, sesiones, roles, permisos y 2FA
│   │       ├── ark/        generación, validación y resolución de ARK
│   │       ├── jobs/       cola de tareas y trabajadores
│   │       ├── ocfl/       objetos OCFL, sin depender del resto de Ateneo
│   │       ├── storage/    archivos de cada obra, unidos con la base
│   │       ├── text/       extracción del texto de cada página
│   │       ├── items/      obras, colaboradores, revisiones y archivos
│   │       ├── search/     índice Tantivy
│   │       ├── backup/     ateneo backup now y backup restore
│   │       ├── export/     ateneo export
│   │       └── module/     trait Module, registro, estado, migraciones y salud de los módulos
│   └── ateneo-mod-ai/      módulo de IA (vacío en la 0.1)
└── panel/                  React + MUI con Vite
```

### Crates

La regla "cada módulo en su propio crate" se aplica a los módulos que se activan desde el panel. Todo lo demás vive en dos crates.

| Crate | Contenido | Depende de |
|---|---|---|
| `ateneo` | Binario: CLI, servidor, API, sitio público, OAI-PMH y panel incluido | `ateneo-core`, `ateneo-mod-*` |
| `ateneo-core` | Todas las áreas comunes y el `trait Module` | — |
| `ateneo-mod-ai` | Módulo de IA; en la 0.1 solo se registra y declara su configuración | `ateneo-core` |

`ateneo-core` existe como crate aparte porque un módulo no puede depender del binario.

### Publicación en crates.io

`cargo install ateneo` necesita que los tres crates estén publicados.

| Nombre | Cuándo |
|---|---|
| `ateneo` | Ya publicado (0.0.1) |
| `ateneo-core` | Con la 0.1 |
| `ateneo-mod-ai` | Con la 0.1 |
| `ateneo-mod-stats`, `ateneo-mod-ocr`, `ateneo-mod-sword`, `ateneo-mod-ranking`, `ateneo-mod-library` | Cuando cada uno tenga código real |

Las reglas de crates.io no permiten reservar nombres en masa con crates vacíos, por eso los módulos futuros se publican cuando existan.

Para que el paquete compile sin PostgreSQL ni Node:

- El paquete incluye `.sqlx/` (y se compila con `SQLX_OFFLINE=true`), `migrations/`, `templates/` y el panel ya compilado en `dist/`.
- `dist/` está en `.gitignore`. Cargo omite por defecto lo que ignora git, así que `crates/ateneo/Cargo.toml` lo agrega de forma explícita en `include`.
- Cada paquete pesa menos de 10 MB (límite de crates.io); las tipografías son lo que más pesa.
- Cada `Cargo.toml` lleva `license = "AGPL-3.0-or-later"`, salvo `crates/ateneo`, que lleva `"AGPL-3.0-or-later AND MIT"` porque `src/terminal/theme.rs` adapta el tema por defecto de cliclack, y `crates/ateneo-core`, que lleva lo mismo desde el paso 3 porque incluye la lista de contraseñas de SecLists (ambas MIT, texto en `LICENSES/MIT.txt`). Las dependencias internas usan `path` y `version`.
- Se publica con `cargo publish --workspace`, que respeta el orden de dependencias.

## Modelo de datos: piezas nuevas

Las tablas de `docs/planificacion.md` se mantienen. Estas son las que la 0.1 define con detalle.

### `storage_objects`

Un objeto OCFL por obra. Las reglas están en "Archivos y texto (paso 5)".

| Columna | Tipo | Detalle |
|---|---|---|
| `id` | UUID | El mismo de la obra, desde el paso 6 |
| `head` | entero | Última versión del objeto, desde 1 |
| `created_at` | fecha y hora | |
| `checked_at` | fecha y hora o nulo | Última revisión de sus sumas |
| `problem` | texto o nulo | Código fijo del problema encontrado |
| `problem_at` | fecha y hora o nulo | Cuándo se encontró; va siempre junto con `problem` |

### `files`

| Columna | Tipo | Detalle |
|---|---|---|
| `id` | UUID | |
| `object_id` | referencia a `storage_objects` | |
| `content_path` | texto | Ruta dentro del objeto, con formato fijo |
| `sha512` | texto | 128 caracteres hexadecimales |
| `size_bytes` | entero | Mayor que 0 |
| `media_type` | texto | En la 0.1 solo `application/pdf` |
| `original_name` | texto | De 1 a 255 caracteres, sin caracteres de control ni de dirección del texto |
| `pages` | entero | Desde 1 |
| `active_content` | sí o no | Si tiene JavaScript, abre programas o lleva adjuntos |
| `added_in` | entero | Versión en que se agregó |
| `removed_in` | entero o nulo | Versión en que se quitó; mayor que `added_in` |
| `text_status` | `pending`, `done`, `empty` o `failed` | |
| `text_error` | texto o nulo | Código fijo, solo con `failed` |
| `failed_pages` | entero | Páginas que no se pudieron leer |
| `created_at` | fecha y hora | |
| `created_by` | referencia a `users` o nulo | Quién lo subió |

El mismo contenido no se repite entre los archivos vigentes de una obra.

### `file_texts`

El texto de cada página de cada PDF. Una página sin texto no tiene fila. Lo usa el buscador desde la 0.1 y la IA después.

| Columna | Tipo | Detalle |
|---|---|---|
| `file_id` | referencia a `files` | Se borra con el archivo |
| `page` | entero | Desde 1 |
| `text` | texto | Texto de la página |
| `source` | `pdf` u `ocr` | En la 0.1 solo `pdf`; `ocr` lo llena el módulo de OCR |

Clave primaria: `(file_id, page, source)`.

### `jobs`

| Columna | Tipo | Detalle |
|---|---|---|
| `id` | identificador | |
| `kind` | texto | Por ejemplo `text.extract`, `search.index`; las de un módulo, `module.<id>.<tarea>` |
| `payload` | JSONB | Datos de la tarea |
| `run_at` | fecha y hora | Desde cuándo puede ejecutarse |
| `attempts` | entero | Intentos hechos |
| `max_attempts` | entero | Límite de intentos; 5 si la tarea no dice otro |
| `progress` | entero 0–100 | Lo que muestra la cola en el panel |
| `locked_at` | fecha y hora o nulo | Cuándo la tomó un trabajador, o cuándo avisó por última vez que sigue con ella |
| `locked_by` | identificador o nulo | Qué trabajador la tiene |
| `unique_key` | texto o nulo | Evita repetir una tarea que todavía no termina |
| `finished_at` | fecha y hora o nulo | Cuándo terminó, bien o mal |

También lleva `status` (`queued`, `running`, `done` o `failed`), `last_error` y `created_at`, necesarios para la pantalla de la cola.

- Los trabajadores toman tareas con `SELECT … WHERE run_at <= now() AND locked_at IS NULL … FOR UPDATE SKIP LOCKED`, solo de los tipos que saben ejecutar y nunca las de un módulo apagado.
- Al insertar una tarea se hace `pg_notify('ateneo_jobs', …)`; los trabajadores esperan con `LISTEN ateneo_jobs`. Una revisión cada 30 segundos atiende las tareas con `run_at` futuro y recupera las que quedaron bloqueadas por un trabajador caído (`locked_at` de hace más de 5 minutos).
- Una tarea que falla vuelve a la cola con espera creciente hasta su límite de intentos: 1, 5, 30 y 120 minutos.
- Las reglas completas están en "Módulos y cola (paso 4)".

### `module_migrations`

| Columna | Detalle |
|---|---|
| `module_id` | Id del módulo |
| `version` | Número de la migración, desde 1; junto con `module_id` es la clave |
| `name` | Nombre: palabras en minúsculas unidas con guion bajo |
| `checksum` | SHA-256 del SQL, con los saltos de línea como LF |
| `applied_at` | Fecha de aplicación |

### `modules`

| Columna | Detalle |
|---|---|
| `module_id` | Id del módulo |
| `enabled` | Si está activado |
| `changed_at` | Fecha del último cambio |
| `changed_by` | Quién lo cambió; vacío si lo guardó Ateneo |

Desde que un módulo tiene fila, solo vale lo guardado. La fila se crea así:

- **Instalación nueva:** `ateneo init` guarda cada módulo con el estado que declara.
- **Instalación que ya existe:** un módulo que llega con una actualización se guarda apagado al arrancar, aunque declare que viene encendido.
- **Cómo se distinguen:** `ateneo init` guarda los módulos en la misma transacción que el resto de la instalación. Si `site.state` todavía no existe, la instalación es nueva; si ya existe, vale como una actualización. Ninguno de los dos casos cambia una fila que ya está.
- **Módulo sin fila:** cuenta como apagado.
- **Fila de un módulo que ya no está en el programa:** se conserva y no cuenta. No se puede encender ni apagar (`unknown_module`), y si el módulo vuelve, vale lo guardado.

Así una actualización nunca enciende nada sin que alguien lo decida: ni un módulo nuevo, por ejemplo el OCR, que usa mucho procesador, ni uno que cambia lo que declara. Tampoco apaga uno que ya estaba en uso.

## Migraciones

- **Centrales:** en `crates/ateneo-core/migrations/`, aplicadas con `sqlx::migrate!` al arrancar y en `ateneo init`.
- **De cada módulo:** `Module::migrations` devuelve una lista fija; el SQL de cada una se carga con `include_str!`. Se aplican en orden, cada una en su transacción, y se registran en `module_migrations`. Se aplican al activar el módulo y, si ya está activado, al arrancar.
- **Solo tablas `mod_<id>_*`:** antes de confirmar la transacción, Ateneo compara `pg_catalog` y las filas escritas con lo que había al empezar; si cambió algo que no empieza con `mod_<id>_`, deshace la migración y el módulo no se activa.
- Si el `checksum` de una migración ya aplicada cambia, el arranque se detiene con un error claro.
- **Desde el paso D, las migraciones de una actualización las aplica solo `ateneo update`**, después de un respaldo verificado. Si el servidor arranca y encuentra migraciones pendientes, centrales o de un módulo activo, no aplica ninguna: se detiene y pide ejecutar `ateneo update`. Hasta ese paso las aplica al arrancar, como dicen los puntos de arriba, porque todavía no hay instalaciones que actualizar. `ateneo init` y activar un módulo las siguen aplicando igual.
- Las reglas completas están en "Migraciones de los módulos", dentro de "Módulos y cola (paso 4)".

## Módulos y salud

- `trait Module` con `id`, `info`, `depends_on`, `settings_schema`, `migrations` y `health` desde el paso 4. `on_event` llega en el paso 6, con los primeros eventos, y `routes` y `admin_menu` en el paso 7, con Axum y el panel.
- `info` declara el nombre, la explicación que se muestra junto al interruptor, las conexiones externas y si el módulo viene encendido por defecto.
- Cada área de `ateneo-core` que lo necesita (db, storage, search, jobs, backup) expone su propia revisión de salud, y `module` reúne todas con las de los módulos activos en un único informe.
- `ateneo status` y el Inicio del panel usan ese mismo informe: base de datos, disco, índice, cola de tareas, último respaldo y módulos. Desde el paso 4, `Registry::overview` reúne la cola y los módulos; cada área se agrega en su paso.

## Estado del sistema

Todo es solo para ver: Ateneo revisa y avisa, pero nunca cambia nada del servidor. Las revisiones salen del informe único de "Módulos y salud".

### Cómo se muestra

- **Semáforo general:** verde, amarillo o rojo, según el problema más grave.
- **Primero la causa:** el fallo raíz va arriba como "arregla esto primero", y sus consecuencias van debajo. Por ejemplo, si PostgreSQL no responde, la cola de trabajos y OAI-PMH aparecen como consecuencias, no como problemas aparte.
- **Cada problema dice:** su gravedad (crítico, aviso o información), qué pasa, por qué falla, a quién afecta y cómo arreglarlo en palabras simples, con el comando exacto cuando haga falta.
- **Dónde se ve:** cada paso agrega sus revisiones a `ateneo status`. Desde el paso 7 también hay una página de estado en el panel, con un botón "Volver a revisar", un historial corto y avisos internos.
- **"Certificado":** en toda esta sección significa siempre el certificado SSL/TLS del dominio del repositorio (el que da el candado y el https en el navegador), nunca certificados académicos ni de otro tipo. En la interfaz se muestra como "Certificado de seguridad del sitio (SSL/TLS)".

### Quién lo ve

- La página de estado y `ateneo status` en el panel tienen un permiso propio, "Ver estado del sistema". Por defecto lo tienen los roles super admin y administrador, y se puede dar a otras personas con un rol propio, como los demás permisos.
- Nadie más ve versiones, datos del servidor, IP, intentos fallidos ni errores.
- La ruta pública `/health` solo responde si Ateneo funciona o no, sin ningún detalle (ASVS V8, V13 y V16).

### Encendido y apagado

- **Encendido por defecto:** todo lo que Ateneo revisa de sí mismo y de su servidor.
- **Apagado por defecto:** lo que consulta a servicios externos: vencimiento del dominio por RDAP, versión nueva de Ateneo y alertas de seguridad. Cada uno tiene en el panel su explicación junto al interruptor (qué consulta, a dónde se conecta y qué datos envía) y pide confirmación antes de activarse, como cualquier conexión externa.

### Revisiones

- **PostgreSQL:** si responde, tiempo de respuesta, versión, tamaño de la base y conexiones usadas frente al máximo. También la fecha de fin de soporte de esa versión, con aviso cuando falte poco:

  | Versión | Fin de soporte |
  |---|---|
  | 15 | 2027-11-11 |
  | 16 | 2028-11-09 |
  | 17 | 2029-11-08 |
  | 18 | 2030-11-14 |

- **Cola de trabajos (paso 4):** trabajos pendientes, fallidos y el más antiguo que sigue atascado. Ya está en `ateneo status`, junto con los módulos (ver "La cola y los módulos en `ateneo status`").
- **Archivos (paso 5):** carpeta de datos, espacio libre e integridad. Una revisión periódica de checksums detecta archivos dañados o faltantes.
- **Índice de búsqueda (paso 8):** obras indexadas frente a obras existentes, y la última actualización del índice.
- **OCR:** si está instalado y funciona, cuando está activado.
- **OAI-PMH y cosechadores (paso 10):**
  - si OAI-PMH responde;
  - la cosecha en curso, en vivo: quién cosecha y cuántas obras lleva entregadas de cuántas;
  - el historial de cosechas, guardado 90 días: quién, inicio, fin, obras entregadas y si terminó bien o se cortó;
  - el último contacto de cada cosechador, con semáforo según la frecuencia esperada. El administrador puede indicar esa frecuencia; si no la indica, Ateneo la deduce del historial;
  - los errores, explicados en palabras simples;
  - los cosechadores se reconocen por su User-Agent y su dirección, y el administrador puede ponerle nombre a uno desconocido (por ejemplo, "RRAAE");
  - si un cosechador deja de venir, el aviso sugiere revisar el certificado SSL/TLS del dominio y su cadena intermedia.
- **Cosechas mientras se administra:** OAI-PMH es solo lectura y lee directamente de PostgreSQL, así que nunca hace falta detener el trabajo de administración.
  - Una obra editada durante una cosecha se entrega actualizada en la siguiente, según su fecha de cambio.
  - Una obra pasada a "no publicar por ahora" se entrega como retirada.
  - Para que un cosechador no vuelva lento el sitio, las entregas van por partes, cada cosechador tiene un límite de velocidad y una parte de las conexiones a la base queda reservada para el panel.
- **Respaldos (paso 11):** fecha y resultado del último respaldo.
- **Certificado SSL/TLS del dominio:**
  - días que faltan para que venza, con umbrales pensados para certificados cortos: el máximo es de 200 días desde 2026, 100 en 2027 y 47 en 2029; Let's Encrypt baja a 64 días desde febrero de 2027 y a 45 desde febrero de 2028;
  - emisor, dominios que cubre, versión de TLS y si HTTP redirige a HTTPS;
  - aviso si un certificado gratuito no se renovó al llegar al último tercio de su vida. Let's Encrypt ya no envía correos de vencimiento desde 2025, así que este aviso reemplaza ese correo.
- **Cadena intermedia del certificado SSL/TLS:** Ateneo comprueba de forma estricta que la cadena esté completa. Si falta el certificado intermedio, explica que en una computadora la página puede abrir bien, pero que algunos celulares y navegadores mostrarán "conexión no segura" y que los cosechadores (como la RRAAE o LA Referencia) no podrán conectarse a recoger las obras. Para arreglarlo, hay que agregar en el servidor el archivo intermedio que entregó el proveedor.
- **Certificado SSL/TLS de pago:**
  - Ateneo no lo compra ni lo instala. Se compra con el proveedor, y quien administra el servidor lo configura en Nginx, Apache u otro proxy.
  - Ateneo le hace las mismas revisiones, con un aviso amarillo unos 30 días antes de que venza, porque la renovación es manual.
  - La clave privada nunca se sube por el panel.
  - Con el límite de 200 días (y menos desde 2027), un certificado pagado por un año se reemite e instala varias veces al año.
- **Dominio y DNS:**
  - servidores de nombres y la IP a la que apunta el dominio (IPv4 e IPv6), y si coincide con este servidor;
  - si el dominio pasa por un proxy como Cloudflare. En ese caso explica que el certificado SSL/TLS que se ve es el del proxy, no el del servidor;
  - una prueba de punta a punta: Ateneo visita su propio `/health` por el dominio. Si la red no permite que el servidor se visite a sí mismo, muestra "no se pudo comprobar".
- **Vencimiento del dominio:** se consulta por RDAP (para `.ec`, `https://rdap.registry.ec`). Viene apagado por defecto. Si el servicio no responde, muestra "no se pudo consultar".
- **Servidor:** solo datos, sin detectar fallos de hardware. Sistema operativo, procesador y núcleos, memoria, disco, tiempo encendido, si corre en Docker, zona horaria y hora, versiones de Ateneo y de PostgreSQL, y si el sistema informa que el reloj está sincronizado (importa para la verificación en dos pasos).
- **Seguridad:** administradores con verificación en dos pasos (por ejemplo, "2 de 3"), intentos fallidos de inicio de sesión en las últimas 24 horas, IP bloqueadas por descargas masivas y permisos de `ateneo.toml`.
- **Contenido:** embargos que terminan pronto, obras en "no publicar por ahora" y obras sin archivo.
- **Inicio de sesión con Microsoft (0.2):** al configurarlo se pide la fecha de vencimiento de la clave secreta de la aplicación en Microsoft Entra (máximo 24 meses), y se muestra con semáforo, porque Entra ID no avisa cuando vence.
- **Versión nueva de Ateneo y alertas de seguridad de la versión instalada:** apagado por defecto.
  - **Solo avisa:** muestra la versión nueva y los pasos para actualizar según cómo se instaló. No hay botón de actualizar, porque el programa nuevo lo pone quien administra el servidor (ver "`ateneo update`").
  - **Cómo se activa:** en Ajustes, con `settings.manage`. Junto al interruptor se explica que Ateneo consulta las versiones publicadas en GitHub, que no envía datos del repositorio y que GitHub ve la IP del servidor. Pide confirmación, como cualquier conexión externa.
  - **Quién ve el aviso:** quien tiene `system.status.view`.
  - **Pendiente del paso 7, aviso de versión nueva:** el interruptor, la consulta y el aviso. Es la primera conexión del núcleo a un servicio externo, así que se vuelven a marcar los controles 13.1.1 y 13.2.4 del paso 4, y se justifica la dependencia que haga falta para consultar.

### Descartado

- Detectar fallos de hardware.
- Avisos por correo.
- Arreglos automáticos.
- Mostrar detalles al público.
- Instrucciones para instalar certificados SSL/TLS, porque quien administra el servidor ya sabe hacerlo.

### Fase de investigación

- Estudiar si conviene que Ateneo obtenga y renueve él mismo certificados SSL/TLS gratuitos, como hace Caddy.

### Manual

- Si el servidor se apaga por completo, el panel tampoco se ve. El manual explicará cómo usar un monitor externo (por ejemplo, Uptime Kuma) que revise `/health` desde afuera.

## Texto de los PDF

Al subir un PDF se crea una tarea `text.extract`. Esta tarea guarda el texto de cada página en `file_texts` con `source = pdf` y, desde el paso 8, crea una tarea `search.index` para la obra. Los PDF escaneados quedan sin texto hasta que exista el módulo de OCR. Las reglas completas están en "Archivos y texto (paso 5)".

## Identificadores ARK

| Opción | Por defecto |
|---|---|
| `ark.naan` | `99999` (de pruebas) |
| `ark.shoulder` | `fk4` (de pruebas) |

- **NAAN:** lo normal son 5 dígitos, pero la especificación ARK actual admite otras longitudes. Por eso se acepta cualquier cadena no vacía de caracteres betanuméricos (`0123456789bcdfghjkmnpqrstvwxz`) y se rechaza todo lo demás.
- **Shoulder:** caracteres betanuméricos que terminan en el primer dígito (convención "first-digit"), por ejemplo `fk4`, `x5` o `b7`.
- **Forma:** `ark:/<naan>/<shoulder><8 caracteres al azar><carácter de control>`. El carácter de control usa el algoritmo NCDA. El identificador es opaco y no revela el número interno de la obra.
- **Asignación:** al crear la obra, una sola vez. Se guarda completo en `items.ark` con índice único, así que cambiar el NAAN solo afecta a las obras nuevas. Una obra retirada conserva su ARK y muestra una página que lo indica.
- **Rutas:** `/ark:/<naan>/<nombre>` y `/ark:<naan>/<nombre>` redirigen a `/obra/{id}/{slug}`; con `?info` devuelven una ficha breve de metadatos.
- **Dónde aparece:** ficha de la obra, etiquetas `citation_*`, schema.org y `dc.identifier` en OAI-PMH.
- **Configuración:** `ateneo config set ark.naan <valor>`, `ateneo config set ark.shoulder <valor>` y el paso 5 del asistente.
- **Aviso:** mientras el NAAN sea `99999`, el Inicio del panel muestra "Pendientes: NAAN de prueba". Un NAAN propio se pide gratis en arks.org.

## `ateneo backup now`

Al ejecutarse muestra este aviso y pide confirmar (o acepta `--yes`):

> ⚠ Respaldo local y SIN CIFRAR. Úsalo solo con datos de prueba. Los respaldos cifrados llegan en la 0.2.

Crea `respaldos/ateneo-AAAAMMDD-HHMMSS.tar.zst` con:

- `db.dump`: `pg_dump -Fc` de la base;
- `objetos/`: los archivos OCFL (el índice no, porque se regenera);
- `manifest.json`: versiones de Ateneo y de PostgreSQL, y el SHA-256 de cada parte.

Se registra en `backups` con `encrypted = false` y en la auditoría.

### `pg_dump` de la misma versión del servidor

1. Ateneo lee `SHOW server_version_num` (por ejemplo, `170004` corresponde a la versión mayor 17).
2. Busca `pg_dump` en este orden:
   - `backup.pg_dump_path`, si está configurado;
   - las rutas de esa versión: `/usr/lib/postgresql/<N>/bin` (Debian y Ubuntu), `/usr/pgsql-<N>/bin` (RHEL), `postgresql@<N>` de Homebrew y `C:\Program Files\PostgreSQL\<N>\bin`;
   - el `PATH`.
3. Ejecuta `pg_dump --version` y solo acepta la misma versión mayor. Un `pg_dump` más nuevo puede leer un servidor viejo, pero su salida no siempre se restaura en ese servidor; por ejemplo, el 17 escribe `SET transaction_timeout`, que el 16 no entiende. Si no lo encuentra, se detiene y dice qué paquete instalar.
4. La contraseña va en la variable `PGPASSWORD` del proceso hijo, nunca en la línea de comandos.

**Con Docker:** el contenedor de Ateneo no ejecuta comandos en el contenedor `db`, porque eso exigiría montar el socket de Docker. La imagen de Ateneo instala desde el repositorio PGDG los clientes de todas las versiones de PostgreSQL con soporte (`postgresql-client-15` a `-18`, y la 19 si ya salió al publicar). Cada uno queda en `/usr/lib/postgresql/<N>/bin`, donde el paso 2 lo encuentra. El `docker compose` fija `postgres:17`, y si alguien cambia la versión sigue funcionando.

### `ateneo backup restore`

Decisión aprobada el 30 de diciembre de 2026. Restaura un respaldo de Ateneo, y es lo que usa el paso "volver atrás" de `ateneo update`.

- **Verifica antes de tocar nada:** el SHA-256 de cada parte y que `pg_restore --list` pueda leer `db.dump`. Usa un `pg_restore` de la misma versión mayor que el servidor, buscado igual que `pg_dump`.
- **Solo en una base vacía:** si tiene alguna tabla, se detiene. La base vacía la crea quien administra el servidor. Su dirección se da en un archivo, nunca en el comando, porque lleva la contraseña.
- **No borra lo anterior:** la base que estaba en uso queda igual, y la carpeta de datos se conserva con otro nombre. Al terminar, `ateneo.toml` apunta a la base restaurada.
- **Servidor detenido:** toma el mismo candado que `ateneo update`, en la base nueva y también en la anterior si responde, porque en PostgreSQL cada base tiene sus propios candados.
- **Confirmación:** muestra de cuándo es el respaldo y con qué versión se hizo, y pide escribir el dominio.
- **Versión del programa:** la misma del respaldo o una más nueva. Si es más nueva, después hay que ejecutar `ateneo update`.
- **Necesita el `ateneo.toml` guardado aparte:** sin su clave, las verificaciones en dos pasos no se pueden leer.
- **Al terminar:** cierra todas las sesiones, para que no revivan las que ya se habían cerrado, lo anota en la auditoría y pide ejecutar `ateneo reindex`.
- **Pendiente del paso 11, restauración:** `ateneo backup restore` completo, con una prueba que respalde, restaure en otra base y compare.

## `ateneo export`

Decisión aprobada el 30 de diciembre de 2026. Saca toda la información en formatos abiertos, para que ninguna institución quede atrapada en Ateneo.

**No es un respaldo:** el respaldo sirve para restaurar en Ateneo; la exportación sirve para llevar las obras a otro sistema, y Ateneo no se restaura desde ella.

- **Qué contiene:**
  - los archivos originales de cada obra;
  - los metadatos en Dublin Core XML, JSON y CSV;
  - las obras en SAF (Simple Archive Format), el formato que importa DSpace;
  - todo dentro de un paquete BagIt, con el SHA-256 de cada archivo;
  - `LEEME.txt`, que explica en palabras simples qué es cada cosa.
- **Qué no contiene nunca:** hashes de contraseñas, semillas TOTP, códigos de respaldo, sesiones, IP, intentos de inicio de sesión ni los secretos de `ateneo.toml`.
- **Obras privadas y embargadas:** se incluyen, marcadas como tales y con la fecha en que termina el embargo. Antes de empezar, Ateneo dice cuántas son y avisa que el archivo no se debe publicar tal como sale.
- **Solo lee:** todas las consultas van en una sola transacción `REPEATABLE READ` de solo lectura, así que la exportación es una foto de un mismo momento. Lo único que se escribe en la base es una línea en la auditoría, aparte, porque saca también lo que no es público.
- **Si se corta, puede continuar:** la foto anterior ya no existe, así que se toma una nueva. Se conserva lo ya exportado si la obra no cambió y su SHA-256 coincide; lo que cambió se vuelve a exportar y lo que ya no existe se quita.
- **Espacio y avance:** revisa el espacio en disco antes de empezar y muestra cuántas obras lleva.
- **Permisos:** el archivo queda solo para su dueño, con las mismas reglas de "Permisos de `ateneo.toml`".
- **Cifrado opcional:** con age, en la 0.2, junto con los respaldos cifrados. En la 0.1 avisa que el archivo va sin cifrar.
- **Pendiente del paso 11, exportación:** `ateneo export` completo, menos el cifrado.

## `ateneo update`

Decisión aprobada el 30 de diciembre de 2026.

El programa nuevo lo pone quien administra el servidor, con Docker, npm, cargo o el binario. En la 0.1, `ateneo update` no descarga nada: prepara la base para el programa que ya está puesto. Tampoco cambia la versión de PostgreSQL.

1. **Revisa** la versión instalada y la nueva, las migraciones pendientes, que el servidor esté detenido y que alcance el espacio en disco, también para el respaldo.
2. **Muestra el plan** y pide confirmación. Con `--check` termina aquí, sin cambiar nada.
3. **Hace un respaldo y lo verifica:** comprueba el SHA-256 de cada parte y que `pg_restore --list` pueda leer `db.dump`. Si algo falla, no sigue, y no hay opción para saltarse este paso.
4. **Aplica las migraciones** centrales y después las de los módulos activos.
5. **Muestra `ateneo status`** y anota la actualización en la auditoría.
6. **Explica cómo volver atrás:** poner el programa anterior, con su `ateneo.toml` si cambió, y restaurar el respaldo en una base vacía con `ateneo backup restore`. El programa anterior no funciona con la base nueva, porque encuentra migraciones que no conoce. Lo que se haya guardado después del respaldo se pierde.

- **Servidor detenido:** mientras funciona, el servidor mantiene un candado de PostgreSQL. `ateneo update` toma el mismo candado y no lo suelta hasta terminar, así que nunca trabajan los dos a la vez, aunque estén en equipos o contenedores distintos.
- **Si falla a la mitad:** dice en qué migración paró. Las anteriores quedan aplicadas, esa se deshace, y se puede corregir la causa y repetir, o volver atrás.
- **`ateneo.toml` no va en el respaldo** (ver "Clave de cifrado"), así que el plan recuerda guardarlo aparte.
- **En la 0.1:** una actualización ya se puede deshacer, porque existe `ateneo backup restore`. El límite que queda es que el respaldo va sin cifrar: el plan lo avisa y pide guardarlo en un lugar protegido. Los respaldos cifrados llegan en la 0.2.
- **Con Docker:** si hay migraciones pendientes, el contenedor nuevo no arranca, y `docker compose exec` no sirve. Los pasos usan `docker compose run --rm ateneo update`.
- **Pendiente del paso 7, candado del servidor:** el servidor lo toma al arrancar; si pierde esa conexión, lo vuelve a tomar o se detiene.
- **Pendiente del paso D, actualización:** `ateneo update` y `--check`, y que el servidor ya no aplique migraciones al arrancar (ver "Migraciones"). Ese día cambia también el texto de `status` que hoy dice que se aplicarán al iniciar el servidor, y `ateneo config`, que hoy aplica las migraciones al cambiar de base, deja de hacerlo si esa base ya tiene una instalación.

## `ateneo uninstall`

Decisión aprobada el 30 de diciembre de 2026.

- **Por defecto quita solo el servicio** y muestra lo que queda y dónde está: la base, la carpeta de datos, `respaldos/` y `ateneo.toml`.
- **Antes ofrece** exportar o hacer un respaldo.
- **Borrar datos exige tres cosas:** la opción `--delete-data`, escribir el dominio y un respaldo verificado de menos de 24 horas. Borra la carpeta de datos y `ateneo.toml`, nunca `respaldos/`. Antes avisa que sin `ateneo.toml` se pierden las verificaciones en dos pasos, también las del respaldo.
- **Nunca borra la base:** no ejecuta `DROP DATABASE`. Muestra el comando, con el nombre de la base y sin la contraseña, para que lo ejecute una persona.
- **Servidor detenido:** usa el mismo candado que `ateneo update`.
- **El programa** lo quita la herramienta con que se instaló. Con Docker, el servicio es el contenedor y Ateneo no puede quitarlo desde adentro, así que muestra los comandos.
- **Pendiente del paso D, desinstalación:** `ateneo uninstall` completo.

## Compatibilidad entre versiones

Decisión aprobada el 30 de diciembre de 2026. Actualizar nunca debe romper una instalación ni perder datos.

- **Versionado semántico.** Antes de la 1.0, una versión menor (de 0.1 a 0.2) puede traer cambios importantes, siempre anotados; una de parche (de 0.1.0 a 0.1.1), nunca.
- **Migraciones que no destruyen:**
  - primero se agrega lo nuevo y se pasan los datos, y solo en una versión posterior se quita lo viejo (expandir y contraer);
  - nunca se borran datos de usuarios ni se cambia una migración ya publicada.
- **Se puede saltar versiones:** al pasar de la 0.1 a la 0.4 se aplican en orden las de todas. Por eso, la migración que quita algo viejo comprueba antes que sus datos ya se pasaron y, si falta alguno, lo pasa ella: la tarea de la cola que debía hacerlo pudo no haber corrido.
- **`ateneo.toml`:** una opción que cambia de nombre se sigue leyendo, con aviso, durante al menos una versión menor. Una opción que Ateneo no conoce sigue siendo un error.
- **Promesas públicas:** OAI-PMH, las direcciones ARK y el formato de `ateneo export`. La API lleva su versión en la dirección (`/api/v1`); un cambio que rompa algo va en una versión nueva de la API.
- **`trait Module` con versión:** un número que sube con cada cambio incompatible. Los módulos de Ateneo se compilan con el programa y siempre coinciden; el número es para quien use `ateneo-core` desde crates.io.
- **`CHANGELOG.md`:** cada versión tiene una sección "Cambios importantes". Va dentro del programa, y `ateneo update --check` muestra las secciones entre la versión instalada y la nueva sin conectarse a internet.
- **Aviso antes de quitar:** una función, una opción o una versión de PostgreSQL se quita solo si la versión anterior ya lo avisó.
- **Prueba en el CI:** instala la versión anterior publicada, carga datos, actualiza con `ateneo update` y comprueba que todo sigue ahí. Con la 0.1 todavía no hay una versión anterior, así que empieza a comparar con la siguiente.
- **Pendiente del paso 7, API:** todas las rutas de la API nacen en `/api/v1`.
- **Pendiente del paso D, compatibilidad:** `CHANGELOG.md`, el número de `trait Module` y el trabajo `actualización` del CI.
- **Pendiente de S5, promesas públicas:** revisar las rutas, los formatos y la API antes de publicar la 0.1, porque desde ese día hay que mantenerlos.

## Instalación de pruebas

Decisión aprobada el 30 de diciembre de 2026. Sirve para probar una actualización o un cambio antes de llevarlo a producción.

- **Separada del todo:** en otro servidor, con su propia instalación, su base, su carpeta de datos y su `ateneo.toml`. Nunca comparte nada con producción.
- **Orden:** cada actualización va primero a pruebas y después a producción, con la misma versión.
- **Modo de prueba:** una franja roja "Modo de prueba" en el sitio y en el panel, `noindex` en todas las páginas, y los correos y los servicios externos apagados, aunque la base diga que están activados.
- **Se activa en `ateneo.toml`, no en la base:** así, al copiar la base de producción, el modo de prueba no se pierde.
- **Los datos solo van de producción a pruebas**, nunca al revés. La copia tiene los mismos datos personales y pide el mismo cuidado: acceso limitado, y borrarla cuando ya no haga falta.
- **Verificación en dos pasos:** como la clave de cifrado de pruebas es otra, las semillas copiadas no se pueden leer. Se entra con `ateneo admin reset`.
- **Pendiente del paso 7, modo de prueba:** la opción de `ateneo.toml`, la franja y `noindex` en el panel, y los servicios externos apagados. Los correos se suman cuando Ateneo los envíe.
- **Pendiente del paso 9, modo de prueba:** la franja y `noindex` en el sitio público.
- **Pendiente del manual:** cómo crear la instalación de pruebas y copiar los datos.

## Localhost y dominio

Decisión aprobada el 30 de diciembre de 2026. Ateneo funciona igual en `localhost` y en su dominio, sin configuración extra ni recompilar.

- **Un solo programa y un solo puerto:** el mismo binario sirve el sitio, el panel y la API.
- **Direcciones relativas:** el panel llama a la API sin escribir el dominio (`/api/v1/…`). Todo sale del mismo origen, así que no hace falta CORS y Ateneo no lo activa.
- **Para qué se usa el dominio:** solo para las direcciones completas: ARK, OAI-PMH, sitemap y, cuando existan, los correos. Nunca se toman del encabezado `Host`, porque lo escribe quien visita.
- **Cambiar el dominio:** `ateneo config set domain <dominio>` y reiniciar (ver "Cambiar de dominio").
- **Solo se aceptan visitas por el dominio configurado o por `localhost`** (también `127.0.0.1` y `[::1]`); las demás se rechazan. Es la protección contra un encabezado `Host` falso.
- **Dominios anteriores:** son la única excepción, y solo para redirigir. Se guardan en `ateneo.toml`. La redirección siempre va al dominio configurado en `ateneo.toml`, nunca a uno tomado del encabezado `Host`.
- **Un cambio en el panel llega a las dos direcciones a la vez,** porque el panel va dentro del binario.
- **Contraste con DSpace:** desde la versión 7, el servidor y la interfaz son dos programas, cada uno con su archivo (`local.cfg` y `config.prod.yml`) y con direcciones que deben coincidir. En Ateneo el dominio se escribe una sola vez.
- **Pendiente del paso 7, localhost y dominio:** la revisión del `Host` y una prueba del CI que abra el panel y la API por las dos direcciones. También hay que comprobar en cada navegador que la cookie `Secure` de la sesión funcione en `http://localhost`.
- **Pendiente de los pasos 9 y 10, localhost y dominio:** la misma prueba con el sitio público y con OAI-PMH.

### Cambiar de dominio

No hace falta recompilar ni reindexar, porque ni la base ni el índice guardan direcciones completas.

1. Apuntar el DNS del dominio nuevo al mismo servidor, sin borrar el del anterior.
2. Hacer que Caddy, o el proxy que se use, reciba los dos dominios, cada uno con su certificado SSL/TLS.
3. Ejecutar `ateneo config set domain <nuevo>`, que guarda el viejo como dominio anterior en `ateneo.toml`.
4. Reiniciar el servicio con la herramienta del sistema: systemd, el servicio de Windows o Docker. Ateneo no tiene un comando para reiniciarse.

- **Dominio anterior:** responde 301 a la misma página en el dominio nuevo. Si se vuelve a un dominio anterior, deja de estar en esa lista.
- **Dominio nuevo:** desde el reinicio salen con él el sitemap, las direcciones ARK, OAI-PMH y, cuando existan, los correos.
- **Sesiones:** `config set domain` las cierra todas, y cada persona vuelve a entrar en el dominio nuevo.
- **Identificador OAI-PMH:** se fija al instalar, con el dominio de ese momento, y nunca cambia con el dominio. Así los cosechadores no ven obras duplicadas. Se guarda en la base, para que vaya en el respaldo, e `init` avisa que es definitivo. Las obras importadas de DSpace conservan el suyo.
- **Recordatorios:** los muestra `ateneo config` al cambiar el dominio, y `ateneo status` mientras haya dominios anteriores:
  - no dejar vencer el dominio anterior;
  - usar "Cambio de dirección" en Google Search Console;
  - avisar a los cosechadores, como la RRAAE o LA Referencia, que cambió la dirección de OAI-PMH;
  - actualizar el registro del NAAN de ARK, si no es el de pruebas;
  - agregar las direcciones de regreso nuevas en Google y Microsoft, cuando exista ese inicio de sesión.
- **Pendiente del paso 7, cambio de dominio:** los dominios anteriores en `ateneo.toml`, la redirección 301, el cierre de las sesiones y los recordatorios en `config` y `status`.
- **Pendiente del paso 9, cambio de dominio:** el sitemap con el dominio nuevo y una prueba de que cada página pública redirige a la misma página.
- **Pendiente del paso 10, cambio de dominio:** el identificador OAI-PMH fijo, el aviso de `init` y una prueba de que no cambia con el dominio.
- **Pendiente de la 0.2, cambio de dominio:** el recordatorio de Google y Microsoft.
- **Pendiente del manual, cambio de dominio:** los pasos detallados, con ejemplos de DNS, Caddy, systemd, el servicio de Windows y Docker.

## Panel

- Vive en `panel/` (React, MUI y Vite, con pnpm).
- Vite lo compila a `crates/ateneo/dist/`, que rust-embed incluye en el binario. En modo debug, rust-embed lee los archivos del disco, así que basta con recompilar el panel.
- `dist/` queda fuera de git pero dentro del paquete de crates.io.
- Solo se usan `@mui/material` y la edición comunitaria de MUI X (`@mui/x-data-grid`, `@mui/x-date-pickers`), con licencia MIT. Nunca las ediciones Pro ni Premium; el CI falla si aparece algún paquete `@mui/x-*-pro`, `@mui/x-*-premium` o `@mui/x-license`.

## Dependencias principales

Versiones vigentes al 27 de noviembre de 2026.

### Rust

| Crate | Versión | Licencia | Uso |
|---|---|---|---|
| tokio | 1.54 | MIT | Ejecución asíncrona |
| axum | 0.8 | MIT | Servidor web |
| tower-http | 0.7 | MIT | Compresión, archivos estáticos, cabeceras |
| sqlx | 0.9 | MIT OR Apache-2.0 | PostgreSQL y migraciones |
| tantivy | 0.27 | MIT | Buscador |
| minijinja | 3.1 | Apache-2.0 | Plantillas del sitio público |
| rust-embed | 8.14 | MIT | Panel dentro del binario |
| cliclack | 0.5 | MIT | Preguntas en la consola |
| clap | 4.6 | MIT OR Apache-2.0 | Comandos de la consola |
| serde / serde_json | 1.0 | MIT OR Apache-2.0 | Serialización |
| toml | 1.2 | MIT OR Apache-2.0 | `ateneo.toml` |
| argon2 | 0.6 | MIT OR Apache-2.0 | Contraseñas y códigos de respaldo |
| hmac / sha1 | 0.13 / 0.11 | MIT OR Apache-2.0 | TOTP propio (RFC 6238) |
| aes-gcm | 0.11 | Apache-2.0 OR MIT | Cifrado de las semillas TOTP |
| subtle | 2.6 | BSD-3-Clause | Comparación de códigos en tiempo constante |
| rand | 0.10 | MIT OR Apache-2.0 | ARK, semillas y códigos de respaldo |
| getrandom | 0.4 | MIT OR Apache-2.0 | Tokens de sesión, directo del sistema operativo |
| base64ct | 1.8 | MIT OR Apache-2.0 | Tokens de sesión en Base64 URL, en tiempo constante |
| pdf-extract | 0.12 | MIT | Lectura de PDF y texto de cada página; incluye lopdf 0.42 |
| nix | 0.32 | MIT | Espacio libre y límite de memoria en Linux y macOS |
| quick-xml | 0.42 | MIT | OAI-PMH |
| zstd | 0.14 | BSD-3-Clause | Compresión del respaldo |
| tar | 0.4 | MIT OR Apache-2.0 | Archivo del respaldo |
| sha2 | 0.11 | MIT OR Apache-2.0 | Sumas de verificación (OCFL, respaldos, migraciones) |
| time | 0.3 | MIT OR Apache-2.0 | Fechas |
| uuid | 1.29 | Apache-2.0 OR MIT | Identificadores |
| tracing / tracing-subscriber | 0.1 / 0.3 | MIT | Registros |
| thiserror / anyhow | 2.0 / 1.0 | MIT OR Apache-2.0 | Errores |

### Panel

| Paquete | Versión | Licencia |
|---|---|---|
| react / react-dom | 19.3 | MIT |
| react-router | 8.5 | MIT |
| @mui/material | 9.6 | MIT |
| @mui/x-data-grid | 9.18 | MIT |
| @mui/x-date-pickers | 9.18 | MIT |
| @emotion/react / @emotion/styled | 11.14 | MIT |
| vite | 8.4 | MIT |
| @vitejs/plugin-react | 6.3 | MIT |
| typescript | 7.0 | Apache-2.0 |

## CI (GitHub Actions)

| Trabajo | Qué revisa |
|---|---|
| fmt y clippy | `cargo fmt --check` y `cargo clippy --locked -- -D warnings` |
| test | Pruebas contra PostgreSQL 15 a 18 (matriz), incluida la búsqueda de `pg_dump` |
| deny | `cargo-deny` con `EmbarkStudios/cargo-deny-action` |
| reglas del proyecto | Encabezado SPDX en cada archivo, firma DCO y Conventional Commits |
| panel | `pnpm install --frozen-lockfile`, `pnpm build` y que no haya paquetes MUI X Pro o Premium |
| paquete | `cargo publish --workspace --dry-run`, para detectar si falta `.sqlx/` o `dist/` |
| consola | En Linux, Windows y macOS: `init` en modo completo, sencillo, ASCII y automático (ver "Consola en distintos entornos") |
| fuzz | cargo-fuzz con nightly, solo en Linux: pasada corta en cada push y larga cada semana (ver "S3 · Fuzzing con cargo-fuzz") |
| zap | OWASP ZAP contra Ateneo en marcha: pasivo en cada push y activo cada semana (ver "S4 · OWASP ZAP") |
| ocfl | Desde el paso 5: ocfl-py revisa los objetos que escribe Ateneo (ver "Archivos y texto (paso 5)") |
| direcciones | Desde el paso 7: las páginas funcionan por `localhost` y por el dominio (ver "Localhost y dominio") |
| actualización | Desde el paso D: de la versión anterior publicada a la nueva con `ateneo update` (ver "Compatibilidad entre versiones") |

Lo que hace el paso A3, en `.github/workflows/ci.yml`:

- **fmt y clippy:** clippy en Linux, Windows y macOS, porque cada sistema compila código distinto (`cfg(windows)`); fmt solo en Linux.
- **test:** en Linux, contra PostgreSQL 15, 16, 17 y 18 como contenedores de servicio. En Windows y macOS no hay contenedores, así que se usa PostgreSQL 17: en Windows el que ya trae el equipo de GitHub (apagado por defecto) y en macOS el de Homebrew. La búsqueda de `pg_dump` se agrega con `backup now` (paso 11).
- **deny:** `deny.toml` tal como está arriba.
- **reglas del proyecto:** `scripts/check-spdx.sh` revisa el encabezado en los archivos de código (Rust, TOML, SQL, Fluent, YAML, scripts y, cuando existan, los del panel y las plantillas). Los Markdown, JSON, `Cargo.lock` y `LICENSE` quedan fuera. `scripts/check-commits.sh` revisa Conventional Commits y la firma DCO del autor solo en los commits nuevos de cada push o pull request. Los tres primeros commits del repositorio son anteriores a la regla y no se revisan.
- **panel, paquete y consola** se agregan cuando existan el panel (paso 7), `.sqlx/` y la detección de terminal (A5).
- **fuzz y zap** se agregan en los pasos S3 y S4 de la etapa de seguridad (ver "Seguridad (etapa S)").
- **En todos los trabajos:** cargo corre con `--locked`, para que el CI falle si `Cargo.lock` no coincide en vez de resolver otras versiones, y `actions/checkout` usa `persist-credentials: false`, porque ningún paso necesita el token de GitHub después de bajar el código. `cargo fuzz run` no acepta `--locked`, así que el trabajo de fuzz revisa antes `fuzz/Cargo.lock` con `cargo fetch --locked`.
- **Tiempo máximo por trabajo** (`timeout-minutes`), para que un trabajo colgado no siga hasta el límite de 6 horas de GitHub: 10 minutos para reglas del proyecto, 15 para deny, 30 para fmt y clippy, test en Linux y consola en Linux, y 45 para test y consola en Windows y macOS.
- **Dependabot:** revisa cargo, npm y GitHub Actions cada lunes, con `cooldown` de 7 días (`default-days: 7`): no propone versiones publicadas hace menos de 7 días. La espera no se aplica a las actualizaciones de seguridad.

### `deny.toml`

```toml
[licenses]
allow = [
  "AGPL-3.0-or-later", "GPL-3.0-or-later", "LGPL-2.1-or-later", "LGPL-3.0-or-later",
  "MIT", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause",
  "ISC", "Zlib", "0BSD", "BSL-1.0", "CC0-1.0", "Unlicense", "MPL-2.0",
  "Unicode-3.0", "CDLA-Permissive-2.0",
]
confidence-threshold = 0.93

[advisories]
yanked = "deny"
unmaintained = "all"

[bans]
multiple-versions = "warn"
wildcards = "deny"

[sources]
unknown-registry = "deny"
unknown-git = "deny"
```

Solo se permiten licencias compatibles con AGPL-3.0-or-later. Quedan fuera GPL-2.0-only, SSPL, BUSL y los crates sin licencia. Una licencia nueva (por ejemplo, OpenSSL) se agrega solo después de revisarla.

`unmaintained = "all"` hace fallar el CI si RustSec marca como abandonada cualquier dependencia, directa o indirecta. El valor por defecto de cargo-deny (`"workspace"`) solo revisa las directas. Si una dependencia indirecta queda marcada y todavía no hay reemplazo, se agrega su aviso a `ignore` con una nota en "Revisión de dependencias". El archivo `deny.toml` se crea con el CI (paso A3).

## Revisión de dependencias

- **Cuándo:** antes de publicar cada versión de Ateneo.
- **Qué se revisa:** las dependencias sin versiones nuevas en más de un año, directas o solo de pruebas. Para cada una:
  - si sigue funcionando con nuestras versiones de Rust y de los sistemas;
  - si su repositorio sigue activo;
  - si tiene avisos de RustSec;
  - si hay una alternativa mejor.
- **El criterio** es la regla de dependencias de `CONTRIBUTING.md`: con versiones en el último año, o estable, de un equipo reconocido, con repositorio activo y sin avisos abiertos. Las dependencias solo de pruebas pueden ser más flexibles.
- **El resultado** se anota en la tabla con la fecha. Una dependencia que deja de cumplir se reemplaza, o se pasa a código propio, antes de publicar.

| Fecha | Librería | Uso | Última versión | Repositorio | Avisos | Alternativa | Resultado |
|---|---|---|---|---|---|---|---|
| 2026-11-29 | anstyle-query | Detección de color (paso A5) | 1.1.5 (2025-11-13) | rust-cli/anstyle, del equipo de clap. Activo: el mismo repositorio publicó anstream 1.0.0 (2026-02-11) y colorchoice 1.0.5 (2026-03-13) | Ninguno en rustsec.org | Leer las variables con código propio (unas 20 líneas) | Cumple: estable, de un equipo reconocido y con repositorio activo. Se usa |
| 2026-11-29 | portable-pty | Pruebas de `init` en una terminal falsa (paso A5), solo de pruebas | 0.9.0 (2025-02-11) | wezterm/wezterm. Con cambios en 2026 (nixpkgs empaqueta versiones del 17 de enero y del 31 de marzo), aunque no publica el crate desde 2025 | Ninguno en rustsec.org; sus dependencias se confirman con cargo-deny en A3 | pty-process (Unix, 0.5.4 de 2026-10-19) más ConPTY propio con windows-sys | Cumple como dependencia de pruebas: no llega al binario, es la única que funciona igual en los tres sistemas y la probamos con `init` real. Se vuelve a revisar en la 0.2 |
| 2026-11-30 | nix | Leer la configuración de la terminal (eco y modo de línea) en las pruebas de Ctrl+C en Linux y macOS (paso A5), solo de pruebas y solo en Unix, sin funciones por defecto y solo con `term` | 0.28.0 (2024-02-24); la más nueva es 0.32.0 (2026-11-14), con 6 versiones en los últimos 12 meses | nix-rust/nix. Activo; más de 1000 millones de descargas | RUSTSEC-2021-0119 (`getgrouplist`) no afecta a 0.28: está corregido desde 0.23 | `stty -a` en la misma terminal, que falla en macOS porque el sistema revoca la terminal cuando termina el proceso jefe de sesión; o leer el texto de depuración de los indicadores, que es frágil | Cumple como dependencia de pruebas: es estable, de una organización reconocida y con versiones recientes. Se usa la 0.28 porque es la que trae portable-pty (`get_termios` devuelve sus tipos), así no se suma una segunda versión. Se vuelve a revisar junto con portable-pty en la 0.2 |
| 2026-11-29 | windows-sys | API de Windows (VT, consola, procesos y, desde A6, permisos de `ateneo.toml` en `ateneo-core`) | 0.61.2 (2025-10-06) | microsoft/windows-rs, de Microsoft | Ninguno | No hay: es la forma oficial de llamar a la API de Windows | Cumple: estable y de Microsoft. Ya es dependencia directa |
| 2026-12-01 | libfuzzer-sys | Objetivos de fuzzing del crate `fuzz/` (paso S3), fuera del workspace y del binario | 0.4.13 (2026-06-04), con 3 versiones en los últimos 12 meses | rust-fuzz/libfuzzer, de la organización rust-fuzz | Sin página en rustsec.org; cargo-deny lo revisa en el CI con `fuzz/Cargo.toml` | honggfuzz-rs o afl.rs, menos integrados con cargo-fuzz y el CI; proptest, que no explora a ciegas | Cumple: activa y de una organización reconocida. Su licencia es `(MIT OR Apache-2.0) AND NCSA`: la parte NCSA es el C++ de libFuzzer de LLVM, una licencia permisiva parecida a BSD y compatible con la GPL. Se permite NCSA solo para este crate (`[[licenses.exceptions]]` en `deny.toml`), no en la lista general, porque nunca llega al binario de Ateneo |
| 2026-12-01 | arbitrary | Llega con libfuzzer-sys (paso S3); no se usa directamente | 1.5.0 (2026-10-06) | rust-fuzz/arbitrary, de la organización rust-fuzz | Sin página en rustsec.org; cargo-deny lo revisa en el CI | No hay: libfuzzer-sys la exige | Cumple: activa, de una organización reconocida y con licencia `MIT OR Apache-2.0` |
| 2026-12-01 | jobserver | Llega con `cc` (función `parallel`, que pide libfuzzer-sys) para compilar libFuzzer (paso S3) | 0.1.35 (2026-07-06) | rust-lang/jobserver-rs, de la organización rust-lang | Sin página en rustsec.org; cargo-deny lo revisa en el CI | No hay: `cc` la exige con esa función | Cumple: activa, del equipo de Rust y con licencia `MIT OR Apache-2.0` |
| 2026-12-01 | cargo-fuzz | Herramienta que compila y corre los objetivos, solo en el CI (`cargo install --locked --version 0.13.2`) | 0.13.2 (2026-06-09) | rust-fuzz/cargo-fuzz, de la organización rust-fuzz | Sin página en rustsec.org | Llamar a `cargo rustc` con las opciones de sanitizador a mano | Cumple: herramienta de una organización reconocida, con licencia `MIT OR Apache-2.0`. No es dependencia de ningún crate y nunca se instala en los equipos de desarrollo |
| 2026-12-05 | argon2 | Contraseñas y códigos de respaldo (paso 3) | 0.6.0 (2026-08-27), con 7 versiones en los últimos 12 meses | RustCrypto/password-hashes, de la organización RustCrypto | Ninguno en rustsec.org | PBKDF2 o scrypt, peor valorados en el Apéndice C de ASVS | Cumple: activa, de una organización reconocida y con licencia `MIT OR Apache-2.0`. Trae password-hash 0.6.1, phc 0.6.1, blake2 0.11.0 y base64ct 1.8.3, también de RustCrypto, sin avisos en rustsec.org; ctutils, cmov y getrandom ya estaban en `Cargo.lock` |
| 2026-12-05 | hmac y sha1 | TOTP propio según RFC 6238 (paso 3) | 0.13.0 (2026-03-29) y 0.11.0 (2026-03-27) | RustCrypto/MACs y RustCrypto/hashes | Ninguno en rustsec.org | totp-rs (ver su fila) | Cumple: activas, de RustCrypto y con licencia `MIT OR Apache-2.0`. Ya estaban en `Cargo.lock` como dependencias indirectas; pasan a directas |
| 2026-12-05 | aes-gcm | Cifrado de las semillas TOTP (paso 3) | 0.11.1 (2026-08-21) | RustCrypto/AEADs | RUSTSEC-2023-0096 (texto expuesto en `decrypt_in_place_detached`), corregido desde 0.10.3 | ChaCha20-Poly1305, que no figura entre los cifrados aprobados del Apéndice C | Cumple: activa, de RustCrypto y con licencia `Apache-2.0 OR MIT` |
| 2026-12-05 | rand | Semillas y códigos de respaldo (paso 3); los tokens usan getrandom desde el 2026-12-07 | 0.10.4 (2026-11-15), con 15 versiones en los últimos 12 meses | rust-random/rand | RUSTSEC-2026-0097 (solo con la función `log` y un logger propio que use `rand::rng()`), corregido desde 0.10.1 | getrandom directamente, más el muestreo uniforme propio | Cumple: activa y de una organización reconocida. Ya estaba en `Cargo.lock`. Se usa sin la función `log` |
| 2026-12-05 | sha2 | Hash de los tokens de sesión y HMAC-SHA256 de los correos (paso 3) | 0.11.3 (2026-11-30) | RustCrypto/hashes | RUSTSEC-2021-0100, corregido desde 0.9.8 | No hay mejor | Cumple: activa y de RustCrypto. Ya estaba en `Cargo.lock`; pasa a directa |
| 2026-12-05 | uuid y time | Funciones `uuid` y `time` de sqlx para las tablas de cuentas y sesiones (paso 3) | 1.29.3 (2026-11-16) y 0.3.55 (2026-08-01) | uuid-rs/uuid y time-rs/time | uuid: ninguno; time: RUSTSEC-2026-0009 (formato RFC 2822), corregido desde 0.3.47 | chrono, para las fechas | Cumple: activas, muy usadas y con licencias `Apache-2.0 OR MIT` y `MIT OR Apache-2.0` |
| 2026-12-07 | getrandom y base64ct | Tokens de sesión (paso 3, commit 4): 32 bytes del sistema operativo, en Base64 URL | 0.4.3 y 1.8.3 | rust-random/getrandom y RustCrypto/formats | Ninguno en rustsec.org | rand, que usa un generador propio sembrado por el sistema; hexadecimal propio | Cumple: activas, de organizaciones reconocidas y con licencia `MIT OR Apache-2.0`. Ya estaban en `Cargo.lock` (getrandom por argon2 y password-hash; base64ct por argon2); pasan a directas sin agregar nada nuevo |
| 2026-12-07 | time-core, time-macros, deranged, num-conv y powerfmt | Llegan con la función `time` de sqlx (paso 3, commit 4); no se usan directamente | 0.1.9, 0.2.32, 0.5.9, 0.2.2 y 0.2.1 | time-rs/time y los crates del mismo autor de time | Ninguno en rustsec.org; cargo-deny lo revisa en el CI | No hay: time los exige | Cumple: del autor de time, con licencia `MIT OR Apache-2.0` |
| 2026-12-05 | totp-rs | Se evaluó para TOTP (paso 3) | 6.0.0 (2026-08-06) | constantoine/totp-rs, de una persona; activo (último cambio el 2026-10-30) | RUSTSEC-2022-0018, corregido desde 1.1.0 | TOTP propio con hmac y sha1 | No se usa: el TOTP es propio, de pocas líneas y probado con los vectores de RFC 6238. totp-rs queda solo como referencia |
| 2026-12-05 | subtle | Comparar los códigos TOTP y de respaldo en tiempo constante (paso 3) | 2.6.1 (2024-06-24) | dalek-cryptography/subtle, del equipo dalek-cryptography; sin cambios desde agosto de 2024 porque es pequeña y madura, no porque esté abandonada | Ninguno en rustsec.org | Una comparación propia, que el compilador puede optimizar hasta que deje de ser de tiempo constante | Cumple: estable, de un equipo reconocido y con licencia `BSD-3-Clause`. Ya estaba en `Cargo.lock` por RustCrypto; pasa a directa sin agregar nada nuevo |
| 2026-12-05 | Lista de contraseñas de SecLists (datos, no crate) | Contraseñas prohibidas (paso 3): las 10 908 de 15 o más caracteres de `xato-net-10-million-passwords-1000000.txt`, que quedan en 10 898 al quitar las repetidas en minúsculas | Repositorio con cambios el 2026-12-05 | danielmiessler/SecLists | No aplica | Top de NCSC (solo 331 de 15 o más caracteres) o Pwdb (5406) | Cumple: licencia MIT, aviso de copyright en `LICENSES/MIT.txt` y `ateneo-core` con `AGPL-3.0-or-later AND MIT` |
| 2026-12-30 | pdf-extract | Leer los PDF y sacar el texto de cada página (paso 5) | 0.12.1 (2026-09-16) | jrmuizel/pdf-extract, de una persona. Último cambio el 2026-09-16; 56 issues y 27 pull requests abiertos, varios por `panic` con PDF dañados | Ninguno propio. Trae `ttf-parser`, sin mantenimiento (RUSTSEC-2026-0192), por `lopdf` 0.42 | `lopdf` 0.48 solo, que parte palabras; código propio sobre `lopdf`; hayro, que hoy dibuja y no saca texto | Se usa con una excepción en `deny.toml` para ese aviso, siempre en un proceso aparte. Se revisa antes de publicar la 0.1 (ver "Por qué `pdf-extract`") |

## Seguridad (etapa S)

La seguridad no es un paso al final: la etapa S fija qué se revisa desde ahora, en cada paso desde el 3 y antes de publicar la 0.1. Se apoya en lo que dice `docs/planificacion.md` (OWASP Top 10 de 2025 y reporte de vulnerabilidades) y lo baja a controles que se pueden comprobar.

### Lo que ya existe

- **Licencias, avisos de seguridad y crates retirados:** cargo-deny en el CI (ver "CI" y "`deny.toml`").
- **Estado de cada dependencia:** "Revisión de dependencias", antes de cada versión, más la regla de dependencias de `CONTRIBUTING.md`.
- **Desbordamiento de enteros:** `overflow-checks = true` también en `[profile.release]`, en el `Cargo.toml` de la raíz y en el de `fuzz/`: una operación que se pase del tamaño del tipo detiene el proceso con un `panic`, en vez de dar la vuelta en silencio. Se aplica también a las dependencias. En `dev` y en las pruebas ya viene activo.
- **Panics en el código de `src`:** `unwrap_used`, `expect_used` e `indexing_slicing` están en `deny` en `[workspace.lints.clippy]` del `Cargo.toml` de la raíz. Así, el código de los crates no se detiene por un `unwrap`, un `expect` o un índice fuera de rango: usa `?`, `get` o funciones que no fallan. Las pruebas sí pueden usarlos: `clippy.toml` los permite en los módulos `#[cfg(test)]` y en las funciones `#[test]`, y cada crate de `tests/` empieza con `#![allow(...)]` para sus funciones de ayuda. La única excepción en `src` es el `expect` de `hmac_sha256` en `auth/keys.rs`, con `#[expect(clippy::expect_used, reason = "...")]`: HMAC acepta claves de cualquier largo, así que no puede fallar. `fuzz/` queda fuera, porque no es parte del workspace.
- **Conversiones de números:** `cast_possible_truncation`, `cast_possible_wrap`, `cast_sign_loss`, `cast_precision_loss` y `cast_lossless` están en `deny` en `[workspace.lints.clippy]`, también para las pruebas. Los cuatro primeros impiden que un `as` corte un número, le cambie el signo o le quite precisión en silencio; `cast_lossless` pide `From` en vez de `as` cuando la conversión no pierde nada. Se usa `From` si el número siempre cabe y `TryFrom` si puede no caber. Los códigos de error de Windows pasan de `u32` a `i32` con `cast_signed`, que conserva los mismos bits. Hoy no hay excepciones; si hace falta una, lleva `#[expect]` con su `reason`. `fuzz/` queda fuera, porque no es parte del workspace.
- **Lints `pedantic`:** el grupo `pedantic` de clippy está en `warn` en `[workspace.lints.clippy]`, con `priority = -1` para que las reglas propias del proyecto manden sobre el grupo. También vale para las pruebas. En el CI un aviso cuenta como error, por `-D warnings`. Cinco lints del grupo están en `allow`: `missing_errors_doc` y `missing_panics_doc`, porque piden comentarios y el código no lleva; `must_use_candidate`, porque pide `#[must_use]` en casi toda función pública; `assert_is_empty`, porque deja las pruebas menos claras; y `too_many_lines`, porque su límite de 100 líneas es arbitrario. Los casos en que el código está bien como está llevan `#[expect]` con su `reason`; el más delicado es el `match` de `reauthenticate` en `auth/sign_in/login.rs`, donde la última rama debe ir después de la que compara la cuenta. Una versión nueva de Rust puede agregar lints al grupo y hacer fallar el CI sin cambios en el código. `fuzz/` queda fuera, porque no es parte del workspace.

### S1 · Reporte de vulnerabilidades

- **`SECURITY.md`** en la raíz del repositorio, en un commit propio después de este plan.
- **Canal:** por ahora, solo el reporte privado de GitHub ("Report a vulnerability"), que activa el responsable del proyecto en Settings → Security. Más adelante se agregará un correo del proyecto.
- **Plazos y protección:** los de `docs/planificacion.md`: respuesta en 7 días, evaluación en 14 y corrección en hasta 90, con protección legal para quien reporte de buena fe.
- **Versiones con arreglos:** mientras Ateneo sea 0.x, solo la última versión publicada recibe arreglos de seguridad.

### S2 · OWASP ASVS nivel 2 en cada paso

- **Norma:** OWASP ASVS 5.0.0 (Application Security Verification Standard), publicada el 30 de mayo de 2025, nivel 2. Capítulos y números confirmados en asvs.owasp.org y en github.com/OWASP/ASVS (`5.0/en`).
- **Capítulos:** V1 Codificación y saneamiento (Encoding and Sanitization), V2 Validación y lógica de negocio (Validation and Business Logic), V3 Seguridad del frontend web (Web Frontend Security), V4 API y servicios web (API and Web Service), V5 Manejo de archivos (File Handling), V6 Autenticación (Authentication), V7 Sesiones (Session Management), V8 Autorización (Authorization), V9 Tokens autocontenidos (Self-contained Tokens), V10 OAuth y OIDC (OAuth and OIDC), V11 Criptografía (Cryptography), V12 Comunicaciones seguras (Secure Communication), V13 Configuración (Configuration), V14 Protección de datos (Data Protection), V15 Código y arquitectura seguros (Secure Coding and Architecture), V16 Registro de seguridad y manejo de errores (Security Logging and Error Handling) y V17 WebRTC.
- **Regla:** desde el paso 3, un paso no se marca "Hecho" en "Orden de construcción" si no cumple los controles de nivel 2 de sus capítulos.
- **Cómo se demuestra:** la sección de cada paso lleva una lista con cada control (por su número, por ejemplo 5.2.1), marcado como "cumple" o "no aplica", y con la prueba o el archivo que lo demuestra. Lo que no se pueda cumplir todavía se anota como decisión pendiente, con motivo, y se revisa en S5.

| Paso | Capítulos ASVS 5.0 | Controles |
|---|---|---|
| 3 `auth` | V6 Autenticación, V7 Sesiones, V8 Autorización, V11 Criptografía, V16 Registro | Argon2id y mínimo de 15 caracteres, lista de contraseñas prohibidas, TOTP con 10 códigos de respaldo, bloqueo por intentos fallidos, sesiones que caducan e invalidación al salir, roles permiso por permiso, auditoría de inicios de sesión. Lista completa en "Autenticación (paso 3)" |
| 4 `module` y `jobs` | V8, V13 Configuración, V16 | Módulos apagados por defecto, salvo Estadísticas y OCR, que vienen encendidos (ver "Valores por defecto" en `docs/planificacion.md`); cada módulo declara si viene encendido. Permiso para activarlo, sin datos sensibles en la cola ni en los registros. Lista completa en "Módulos y cola (paso 4)" |
| 5 `storage` y `text` | V5 Manejo de archivos, V14 Protección de datos, V1 Codificación y saneamiento | **5.1.1** (L2): documentar por cada punto de subida los tipos y extensiones permitidos y el tamaño máximo, también descomprimido. · **5.2.1** (L1): tamaño máximo, rechazado al recibir y sin guardar el archivo completo. · **5.2.2** (L1, y en L2 para todos los archivos): tipo real por el contenido (bytes mágicos y validación del PDF), no solo por la extensión. · **5.2.3** (L2): en archivos comprimidos, tamaño descomprimido y número de archivos revisados antes de descomprimir. · **5.3.1** (L1): nunca se ejecuta nada subido; los archivos quedan fuera de cualquier carpeta que se sirva o ejecute como código. · **5.3.2** (L1): nombres y rutas internos generados por Ateneo; el nombre original es solo un metadato; nunca se arma una ruta con datos del usuario, ni con `../` ni con rutas absolutas. · **V14**: un archivo embargado o privado no se puede leer por su ruta interna. · **V1**: el texto extraído de los PDF se trata como no confiable al indexarlo y al mostrarlo. · **5.4.3** (L2, antivirus antes de servir archivos de origen no confiable): ClamAV viene desactivado, su conexión llega en la 0.2 y el control queda como "no cumple por defecto" en S5. Lista completa en "Archivos y texto (paso 5)" |
| 6 `items` y `ark` | V2 Validación, V8 | Validación de metadatos y ARK, acceso a cada obra comprobado en el servidor (sin IDOR) |
| 7 API y panel | V3 Frontend web, V4 API, V5 (5.4.1 y 5.4.2), V7, V8, V12 Comunicaciones, V13 | CSP y cabeceras, cookies `Secure`, `HttpOnly` y `SameSite`, CSRF, límites de la API, TLS; en las descargas, nombre puesto por Ateneo en `Content-Disposition` y codificado según RFC 6266 |
| 8 `search` | V1, V2, V8 | Consultas sin inyección, límites de tamaño y de resultados, sin obras privadas o embargadas en los resultados |
| 9 Sitio público | V1, V3, V5 (5.4.1 y 5.4.2), V8 | Autoescape de minijinja, CSP, nada embargado a la vista; descargas con el nombre en `Content-Disposition` codificado según RFC 6266 |
| 10 OAI-PMH | V4, V2, V8, V1 | Tokens de reanudación validados, solo registros públicos, XML bien codificado |
| 11 `backup now`, `backup restore` y `export` | V14, V11, V13, V16 | Aviso de que va sin cifrar, permisos del archivo, registro en la auditoría; al restaurar, respaldo verificado y sesiones cerradas; en la exportación, ningún secreto y las obras privadas y embargadas marcadas |
| 12 `ateneo-mod-ai` | V13, V14 | Apagado por defecto, sin conexiones afuera sin configurar |

### S3 · Fuzzing con cargo-fuzz

- **Qué se prueba:** todo lo que lee datos de afuera. Cada objetivo se agrega en el paso que crea ese lector:
  - **Configuración** (primer objetivo, paso S3 antes del paso 3): `ateneo.toml`, el contenido de los archivos `*_FILE`, la URL de la base y los valores de `config set`.
  - **Archivos subidos** (paso 5): inventarios OCFL, detección del tipo real y respuesta del proceso que lee los PDF. `pdf-extract` queda fuera, porque sus `panic` harían fallar el CI sin ser errores nuestros; lo contiene el proceso aparte.
  - **Metadatos** (paso 6): formularios, importación y ARK.
  - **Búsquedas** (paso 8): el analizador de consultas.
  - **OAI-PMH** (paso 10): parámetros y tokens de reanudación.
- **Dónde corre:** solo en el CI, en un trabajo `fuzz` en Linux:
  - una pasada corta de cada objetivo en cada push;
  - una pasada larga programada cada semana;
  - el corpus se guarda en la caché del CI, y cada fallo se sube como artefacto con la entrada que lo provocó, y se convierte en una prueba normal al corregirlo.
- **Lo que hace `.github/workflows/fuzz.yml`:**
  - corre en cada push a `main`, en cada pull request, los domingos a las 03:00 UTC y a mano (`workflow_dispatch`), con permiso solo de lectura;
  - un trabajo por objetivo (`config_toml`, `config_set` y `database_url`) en `ubuntu-24.04`, con 45 minutos como máximo;
  - nightly con fecha fija (`nightly-2026-11-15`) y `cargo install cargo-fuzz --version 0.13.2 --locked`;
  - antes de instalar cargo-fuzz, `cargo fetch --locked --manifest-path fuzz/Cargo.toml` revisa que `fuzz/Cargo.lock` coincida con `fuzz/Cargo.toml`, porque `cargo fuzz run` no acepta `--locked`;
  - 60 segundos por objetivo en push, pull request y lanzamiento a mano, y 1800 en la pasada del domingo, con `fuzz/config.dict`, 10 segundos como máximo por entrada y 2048 MB de memoria;
  - el corpus de cada objetivo (`fuzz/corpus/<objetivo>`) se restaura de la caché del CI, la carpeta se crea si no existe para que la primera ejecución sin caché no falle, y se vuelve a guardar aunque el fuzzing falle; las regresiones de `crates/ateneo-core/tests/fuzz_regressions/<objetivo>` se agregan como corpus de solo lectura cuando la carpeta existe;
  - si aparece un fallo, `fuzz/artifacts/<objetivo>` se sube como artefacto y se guarda 30 días;
  - un trabajo aparte corre cargo-deny sobre `fuzz/Cargo.toml` con el mismo `deny.toml`, con 15 minutos como máximo;
  - todas las acciones van fijadas por SHA completo, con su versión en comentario, y `actions/checkout` no guarda el token (`persist-credentials: false`).
- **Pasada semanal y repositorios sin actividad:** GitHub desactiva los workflows programados cuando el repositorio pasa 60 días sin actividad. Si eso pasa, la pasada del domingo se vuelve a activar desde la pestaña Actions.
- **Nunca en el equipo de desarrollo:** nightly y cargo-fuzz solo se instalan en el CI, nunca en el equipo del responsable del proyecto. Los ejecutables de fuzzing se parecen a lo que buscan los antivirus, y las pasadas largas ocupan el equipo.
- **Dependencias:** los objetivos viven en su propio crate `fuzz/`, fuera del workspace y del binario. libfuzzer-sys, que trae cargo-fuzz, se justifica con la regla de dependencias de `CONTRIBUTING.md` en el paso S3 y se anota en "Revisión de dependencias".

### S4 · OWASP ZAP

- **Desde cuándo:** desde el paso 7, el primero con servidor HTTP, y se amplía con el sitio público (paso 9).
- **Cómo corre:** un trabajo `zap` del CI levanta Ateneo con PostgreSQL de servicio, instalado en modo automático con variables de prueba, y lo escanea:
  - escaneo pasivo (baseline) en cada push;
  - escaneo activo (full scan) programado cada semana, también con una sesión de prueba del panel.
- **Falsos positivos:** un archivo de reglas en el repositorio, con el motivo de cada alerta aceptada. Una alerta nueva de riesgo medio o alto hace fallar el trabajo.
- Las acciones de ZAP se fijan por SHA completo, como las demás.

### S5 · Antes de publicar la 0.1

- **Revisión ASVS completa:** se repasa toda la lista de nivel 2, también lo hecho antes de la etapa S (pasos 1 y 2, etapa A). Cada control queda como "cumple", "no aplica" o "no cumple", con su prueba o su motivo, en `docs/asvs-0.1.md`. Las decisiones pendientes de S2 se cierran aquí.
- **Auditoría externa:** decidir cuándo (por ejemplo, antes de la primera institución en producción o antes de la 1.0) y con quién (OSTIF, una empresa de seguridad o un grupo universitario), y cómo se financia.
- **Revisión legal de `SECURITY.md`:** un abogado revisa la sección "Protección para quien investiga de buena fe", en español y en inglés, antes de publicar la 0.1. Está basada en los términos de disclose.io (CC0-1.0) y es un compromiso legal del proyecto.

## Consola en distintos entornos

Cómo se ven y se comportan `init`, `config` y los comandos que vengan después según la terminal. Datos revisados el 29 de noviembre de 2026 en crates.io y en el código fuente de cada versión.

### Comparación de librerías

"Versiones en 12 meses" cuenta las publicadas en crates.io desde el 29 de noviembre de 2025. "Tamaño" es la cantidad de crates que trae en total, para todas las plataformas y con sus funciones por defecto, y entre paréntesis cuántos no están todavía en nuestro `Cargo.lock`. Todas las licencias de las tablas son compatibles con AGPL-3.0-or-later y están en `deny.toml`.

Criterio para elegir, el de la regla de dependencias de `CONTRIBUTING.md`: mantenida (con versiones en el último año, o estable, de un equipo reconocido, con repositorio activo y sin avisos de seguridad) y de uso amplio. Las dependencias solo de pruebas pueden ser más flexibles. Una librería poco conocida que resuelva algo que las demás no se usa solo como referencia de cómo lo hace.

#### Preguntas interactivas

| Librería | Qué hace | Licencia | Última versión | Versiones en 12 meses | Windows | NO_COLOR | En Cargo.lock | Tamaño |
|---|---|---|---|---|---|---|---|---|
| cliclack (actual) | Preguntas, spinners, notas y registro al estilo clack | MIT | 0.5.7 (2026-10-30) | 12 | Usa `console`: conhost con VT, Windows Terminal y ConPTY funcionan (probado). Sin `WT_SESSION` cae a símbolos de reserva, algunos no ASCII (`•`, `—`) | Sí, a través de `console` | Sí | 62 (0) |
| inquire | Preguntas con texto, selección, fecha y editor | MIT | 0.9.5 (2026-11-15) | 4 | Usa crossterm: VT o, si no hay, la API de consola | Solo con el estilo por defecto; un estilo propio lo ignora | No | 42 (23) |
| dialoguer | Preguntas sencillas, sin spinners | MIT | 0.12.0 (2025-08-23) | 0 | Usa `console`, igual que cliclack | Sí, a través de `console` | No | 19 (7) |
| demand | Preguntas y spinner al estilo charm | MIT | 2.4.3 (2026-11-23) | 15 | Usa `console` y termcolor; sus pruebas con PTY solo corren en Unix | Sí, a través de `console` | No | 17 (8) |
| promkit | Kit para armar preguntas propias | MIT | 0.17.0 (2026-09-14) | 10 | Usa crossterm; sin funciones por defecto, hay que activarlas | Sí, a través de crossterm | No | 1 sin funciones; crece con crossterm |
| requestty | Preguntas al estilo Inquirer.js | MIT | 0.7.0 (2026-09-27) | 2 | Usa crossterm | Sí, a través de crossterm | No | 76 (25) |
| asky / promptuity | Preguntas sencillas | MIT | 0.1.1 (2023) / 0.0.5 (2024) | 0 | Usan crossterm | — | No | Abandonadas, se descartan |

#### Detección de capacidades

| Librería | Qué hace | Licencia | Última versión | Versiones en 12 meses | Windows | NO_COLOR | En Cargo.lock | Tamaño |
|---|---|---|---|---|---|---|---|---|
| anstyle-query | Lee NO_COLOR, CLICOLOR, CLICOLOR_FORCE, TERM, COLORTERM y CI; activa VT en Windows | MIT OR Apache-2.0 | 1.1.5 (2025-11-13) | 0 (estable, del equipo de clap) | Activa VT, pero no devuelve el modo anterior para restaurarlo | Sí, solo si no está vacío, como pide no-color.org | No | 3 (1) |
| supports-color | Nivel de color por variables y si es CI | Apache-2.0 | 3.0.2 (2024-11-26) | 0 | Solo variables, no pregunta a la consola | Sí, además de FORCE_COLOR y CLICOLOR_FORCE | No | 2 (2) |
| supports-unicode | Adivina si hay Unicode | Apache-2.0 | 3.0.0 (2024-02-04) | 0 | En conhost responde que no, aunque conhost muestra Unicode; si la salida está redirigida responde que sí | No aplica | No | 1 (1) |
| supports-hyperlinks | Adivina si hay enlaces en la terminal | Apache-2.0 | 3.2.0 (2025-12-17) | 1 | Solo variables | No aplica | No | 1 (1) |
| colorchoice | Guarda la decisión de color global de anstream | MIT OR Apache-2.0 | 1.0.5 (2026-03-13) | 1 | No toca la consola | No la lee | No | 1 (1) |
| terminal_size | Ancho y alto de la terminal | MIT OR Apache-2.0 | 0.4.4 (2026-03-23) | 1 | Ventana visible (`srWindow`), correcto | No aplica | No | 8 (4) |
| termbg | Color de fondo de la terminal | MIT OR Apache-2.0 | 0.6.2 (2025-01-06) | 0 | Pregunta con secuencias que conhost no contesta; espera un tiempo de gracia | No aplica | No | 65 (29) |
| is-terminal | IsTerminal para Rust viejo | MIT | 0.4.17 (2025-10-23) | 0 | — | No aplica | No | Innecesaria: `std::io::IsTerminal` ya existe |

#### Manejo de terminal y colores

| Librería | Qué hace | Licencia | Última versión | Versiones en 12 meses | Windows | NO_COLOR | En Cargo.lock | Tamaño |
|---|---|---|---|---|---|---|---|---|
| console | Estilos, cursor, teclado y tamaño; base de cliclack | MIT | 0.16.6 (2026-09-10) | 4 | Mueve el cursor con la API de consola; activa VT; ancho desde la ventana visible | Sí, aunque esté vacío; CLICOLOR y CLICOLOR_FORCE sí; FORCE_COLOR no | Sí | 6 (0) |
| crossterm | Terminal completa: cursor, eventos, colores | MIT | 0.29.0 (2025-04-05) | 0 | VT o API de consola si VT falla | Sí | No | 37 (19) |
| anstream | Adapta o quita los códigos ANSI según la salida | MIT OR Apache-2.0 | 1.0.0 (2026-02-11) | 1 | Con anstyle-wincon traduce a la API de consola | Sí, con anstyle-query | No | 11 (8) |
| owo-colors | Colores sin asignar memoria | MIT | 4.4.2 (2026-11-28) | 4 | Solo genera ANSI | Solo con la función `supports-colors` | No | 1 (1) |
| termcolor / nu-ansi-term / colored / yansi | Colores | Unlicense OR MIT / MIT / MPL-2.0 / MIT OR Apache-2.0 | 1.4.1 / 0.50.3 / 3.1.1 / 1.0.1 | 0 a 1 | Varían | Varían | No | Duplicarían lo que ya hace `console` |

#### Pruebas de programas interactivos en el CI

| Librería | Qué hace | Licencia | Última versión | Versiones en 12 meses | Windows | En Cargo.lock | Tamaño |
|---|---|---|---|---|---|---|---|
| portable-pty | Abre una terminal falsa (PTY) y lanza el programa dentro | MIT | 0.9.0 (2025-02-11) | 0 (estable, parte de WezTerm, muy usada) | ConPTY; probado con `ateneo init` real en este equipo | No | 27 (14) |
| vt100 | Interpreta la salida y arma la pantalla como la vería una persona | MIT | 0.18.1 (2026-10-19) | 3 | Cualquier sistema; probado junto a portable-pty | No | 6 (3) |
| expectrl | Estilo expect: esperar texto y responder | MIT | 0.9.0 (2026-05-11) | 1 | ConPTY a través del crate conpty (última versión 2024-09) | No | 24 (8) |
| rexpect | Estilo expect | MIT OR Apache-2.0 | 0.7.2 (2026-11-26) | 5 | Solo Unix | No | 28 (10) |
| pty-process | PTY para tokio | MIT | 0.5.4 (2026-10-19) | 1 | Solo Unix | No | 8 (4) |
| conpty | ConPTY de bajo nivel | MIT | 0.7.0 (2024-09-23) | 0 | Solo Windows | No | 13 (2) |
| winpty-rs | winpty o ConPTY | MIT OR Apache-2.0 | 1.0.8 (2026-10-28) | 4 | Solo Windows | No | — |
| termwiz | Terminal completa de WezTerm | MIT | 0.23.3 (2025-03-20) | 0 | Sí | No | Demasiado grande para pruebas |
| assert_cmd / snapbox / trycmd | Ejecutar el binario con tuberías y comparar la salida | MIT OR Apache-2.0 | 2.2.2 / 1.2.2 / 1.2.1 | 5 a 8 | Sí, pero sin terminal | No | Para el modo automático basta `std::process::Command`, como ya hace `tests/cli.rs` |

#### Lo que se comprobó a mano

- En un conhost sin `WT_SESSION` (PowerShell 5.1 abierto desde el menú Inicio), cliclack ya muestra `T`, `|`, `o`, `*`, `•` y `—` en lugar de `┌`, `│`, `◇`, `◆`. `console` decide eso solo por `WT_SESSION`, no por lo que la consola puede mostrar. Rust escribe en la consola con `WriteConsoleW`, así que la página de códigos no influye y conhost sí muestra `┌ │ ◇ ◆` con fuentes TrueType.
- Al cancelar con Ctrl+C, cliclack escribe "Operation cancelled." en inglés antes de nuestro mensaje. Sale de `Theme::format_footer_with_message` y se corrige en nuestro tema.
- portable-pty + vt100 manejan el `ateneo init` real en ConPTY: se ve "Idioma del instalador", Enter lleva a "Dominio del repositorio" y Ctrl+C cancela. ConPTY pide la posición del cursor (`ESC[6n`) al arrancar, y la prueba debe contestar `ESC[1;1R` o no dibuja nada.

#### Recomendaciones

- **Seguir con cliclack.** No agrega crates, es la más activa de su grupo junto a demand y ya funciona en conhost, Windows Terminal y ConPTY. Sus dos fallas (símbolos según `WT_SESSION` y el mensaje en inglés) se corrigen con nuestro propio `Theme`, que permite cambiar todos los símbolos y textos. Cambiar a inquire o requestty sumaría crossterm (19 a 25 crates nuevos) sin resolver nada que no resolvamos ya. dialoguer no publica desde hace 15 meses y demand usa la misma base que cliclack, con Windows menos probado.
- **Detección: anstyle-query, más reglas propias.** No publica desde el 13 de noviembre de 2025, pero cumple el criterio: es estable, del equipo de clap (rust-cli), su repositorio publicó anstream y colorchoice en 2026 y no tiene avisos (ver "Revisión de dependencias"). Suma un solo crate, tiene cientos de millones de descargas y lee NO_COLOR y CLICOLOR_FORCE como dicen sus estándares (solo si no están vacíos). Si deja de cumplir, esas mismas reglas se escriben con código propio sobre `std::env`. FORCE_COLOR se lee aparte, son dos líneas. VT se sigue activando con nuestro código de `terminal.rs`, porque hay que restaurar el modo al salir y saber si falló. El ancho ya lo da `console` desde la ventana visible, así que terminal_size sobra. supports-unicode no sirve: responde lo contrario de lo que necesitamos en conhost y con salida redirigida. termbg es grande y no hace falta.
- **Pruebas en el CI: portable-pty + vt100, solo como dependencias de desarrollo.** Son las únicas que funcionan en los tres sistemas con un mismo código, y vt100 permite revisar la pantalla final, no solo bytes sueltos. Nada de esto entra en el binario.
  - vt100 cumple sin reservas: versiones en 2026 y más de 20 millones de descargas.
  - portable-pty no publica desde el 11 de febrero de 2025. Se acepta porque es solo de pruebas, es parte de WezTerm (repositorio con cambios en 2026), es muy usada (más de 30 millones de descargas) y no tiene avisos. Queda en "Revisión de dependencias".
  - Si deja de cumplir, la alternativa es pty-process en Linux y macOS (versión de octubre de 2026, solo depende de rustix) más un ConPTY propio en Windows con windows-sys (`CreatePseudoConsole`, que ya está en la función `Win32_System_Console` que usamos). portable-pty queda entonces como referencia de cómo manejar ConPTY.
  - Descartadas: expectrl, porque en Windows depende de conpty, que no publica desde 2024, y es de uso menos amplio; rexpect, porque solo sirve en Unix; winpty-rs, porque solo sirve en Windows, pesa más de 8 MB y es de uso menos amplio.

### Diseño de la detección

La decisión se toma una sola vez al arrancar, en `terminal.rs`, y luego se impone a las librerías: `console::set_colors_enabled_stderr`, los símbolos de nuestro tema y nuestro spinner. Así ninguna librería decide por su cuenta. La función que decide es pura: recibe variables, si cada salida es terminal, si VT se activó, el sistema y los procesos padre, y devuelve el modo. Esto permite probar en tablas los casos que el CI no puede reproducir (ISE, WinRM, consola heredada).

#### Orden

| # | Situación | Modo |
|---|---|---|
| 1 | stdin, stdout o stderr no son terminal (cliclack dibuja en stderr, por eso se revisan las tres) | Sin terminal (ver abajo) |
| 2 | NO_COLOR no vacío, TERM=dumb, CLICOLOR=0 o `--plain` | Sencillo: preguntas por línea, sin colores, sin spinners y con símbolos ASCII |
| 3 | Windows y no se pudo activar VT ("Usar consola heredada" o Windows anterior a 10 1511) | Sencillo |
| 4 | La terminal no muestra Unicode, o `--ascii` o ATENEO_ASCII=1 | Completo con colores y spinners, pero con símbolos ASCII |
| 5 | Lo demás: Windows Terminal, conhost moderno, VS Code, SSH, Linux, macOS | Completo |

Sin terminal:

| Caso | Cómo se reconoce | Qué hace |
|---|---|---|
| PowerShell ISE | Un proceso antecesor es `powershell_ise.exe` | Modo automático. Si falta alguna variable, el error empieza con "Abre PowerShell normal o Windows Terminal; ISE no es una consola real" |
| Enter-PSSession o WinRM | Un proceso antecesor es `wsmprovhost.exe` | Modo automático. Si falta alguna variable, el error empieza con "Las sesiones remotas de PowerShell no tienen consola; conéctate por SSH" |
| Git Bash con mintty | Existe `MSYSTEM` | Modo automático. Si falta alguna variable, el error empieza recomendando `winpty ateneo init` o abrir Git Bash dentro de Windows Terminal |
| Script, CI, Docker sin `-it` | Lo demás | Modo automático: solo variables ATENEO_* y archivos `*_FILE`; si falta algo, error con la lista de variables que faltan y la línea general "Con Docker usa `docker compose exec -it ateneo ateneo init`…" |

En los cuatro casos, si están todas las variables, `init` instala solo, sin dar error (ver "Decisiones"). En ISE, WinRM y Git Bash el error lleva el mensaje del caso y la lista de variables, pero no la línea general de Docker, que ahí no aplica.

El modo automático usa `ATENEO_SITE_LANGUAGE` y `ATENEO_TIMEZONE` (sus valores por defecto están en "Decisiones"), y en el paso 3 usará las del super admin, con la contraseña solo por `ATENEO_ADMIN_PASSWORD_FILE`. Una variable `ATENEO_*` vacía o con solo espacios cuenta como no puesta, porque Docker Compose pasa `VAR=` como variable vacía.

#### Cómo reconocer ISE y WinRM

- **Seguro: el nombre de los procesos antecesores.** Se usa `CreateToolhelp32Snapshot` de windows-sys (función `Win32_System_Diagnostics_ToolHelp`, ya es dependencia nuestra). Se suben hasta cinco niveles, porque con npm el padre directo es `node.exe`, y se compara sin distinguir mayúsculas. ISE y `wsmprovhost.exe` siguen vivos mientras corre `ateneo`, así que no hay riesgo de que otro proceso reuse su identificador.
- **No es seguro:**
  - Las variables de entorno: ni ISE ni WinRM ponen una propia, y `PSModulePath` existe en todas partes.
  - `GetConsoleWindow` solo: ISE crea una consola oculta, así que devuelve una ventana igual que una consola normal, y en servicios o Docker devuelve nulo.
  - El título de la ventana.
  - `$Host` y `$PSSenderInfo`, que solo existen dentro de PowerShell.
- **Por qué alcanza.** Esta revisión solo elige qué mensaje mostrar. La decisión de no preguntar ya la tomó IsTerminal, así que si falla solo se muestra el mensaje general del modo automático.
- **Verificado con el programa real en ISE** el 30 de noviembre de 2026: se reconoce y se muestra el mensaje correcto. Falta `Enter-PSSession localhost`; las pruebas de la función pura cubren el nombre, pero no el árbol real. Ver "Pendiente de verificar".

#### Unicode

- **Windows con consola:** Unicode sí, salvo que la fuente sea de mapa de bits ("Terminal"), lo que se sabe con `GetCurrentConsoleFontEx`. Si la llamada falla, se supone que sí. `WT_SESSION` no se mira: dentro de Windows Terminal la consola que hay detrás (ConPTY) también contesta `GetCurrentConsoleFontEx`, así que basta con la fuente, y una variable heredada no puede dar un resultado equivocado.
- **Unix:** Unicode sí si `LC_ALL`, `LC_CTYPE` o `LANG` terminan en UTF-8, y no con `TERM=linux`.
- Nunca se cambia la página de códigos (ni `chcp` ni `SetConsoleOutputCP`), porque el cambio sigue en la ventana después de salir.

#### Texto en PowerShell ISE

- **Problema:** ISE no lee la salida de los programas como UTF-8, sino con su `[Console]::OutputEncoding`, así que las tildes salían mal ("asÃ", "espaÃ±ol").
- **Qué página usa ISE:** la ANSI del sistema, no la de la consola. Medido en ISE el 30 de noviembre de 2026: `[Console]::OutputEncoding.CodePage` da 1252, `[Text.Encoding]::Default.CodePage` (ANSI) da 1252 y `cmd /c chcp` da 850. Por eso se convierte a la página de `GetACP` y no a la de `GetConsoleOutputCP`, que daría 850 y seguiría mostrando mal las letras.
- **Cómo se hace, solo cuando el motivo es ISE:** al arrancar, antes de leer los argumentos (así también cubre `--help` y los errores de clap, que no dependen de `--plain` ni `--ascii`), `terminal::open` busca ISE en el árbol de procesos y `terminal/windows.rs` apunta stdout y stderr a un pipe con `SetStdHandle`. Un hilo por salida lee el UTF-8, lo convierte con `WideCharToMultiByte` y lo escribe en el handle original. La biblioteca estándar pide el handle en cada escritura, así que pasa por ahí todo lo que escriben cliclack, `console`, `println!` y `eprintln!`. Al salir se vacía lo pendiente, se devuelven los handles originales y se espera a los hilos.
- **Detalles:** un carácter partido entre dos lecturas se guarda hasta completarlo. Si la conversión falla, se escribe el texto original en UTF-8 en lugar de perderlo. Lo que no existe en la página sale como `?`; en modo automático el tema ya usa solo símbolos ASCII. La página no se cambia nunca y no hace falta ninguna librería nueva, solo la función `Win32_Globalization` de windows-sys.
- **Salida redirigida en PowerShell 5.1 normal:** no se convierte. Con la salida redirigida, Ateneo no sabe quién la lee (`cmd > archivo`, Docker, el CI, un script, PowerShell 7 en UTF-8), y para todos ellos lo correcto es UTF-8. En ISE, en cambio, quien lee es siempre ISE. Para PowerShell 5.1 está la nota del manual.

#### Reglas

- **stdout no es terminal:** sin colores ni símbolos especiales en lo que se escriba ahí. Los textos en español llevan tildes de todos modos; para eso está la nota del manual.
- **CLICOLOR_FORCE o FORCE_COLOR:** activan los colores aunque la salida esté redirigida o sea CI. Nunca vuelven a encender los spinners ni pasan por encima de NO_COLOR o `--plain`.
- **Ancho:** siempre el de la ventana visible (`console::Term::size`, que usa `srWindow`) menos una columna, para todo el texto que Ateneo corta por su cuenta.
- **Spinners:** terminan borrando su línea y escribiendo el resultado con `cliclack::log` (ya está así). En modo sencillo no hay animación: se escribe una línea al empezar y otra al terminar.
- **Modo sencillo:** no usa las selecciones de cliclack, que mueven el cursor aunque haya TERM=dumb. Cada pregunta es una línea: las opciones van numeradas y se pide "Escribe el número de la opción".

#### Decisiones

Tomadas el 29 de noviembre de 2026.

- **`ATENEO_SITE_LANGUAGE`:** si falta, español.
- **`ATENEO_TIMEZONE`:** si falta, la zona del sistema si se detecta. Si no se detecta, UTC con un aviso en el registro, y `status` la muestra como pendiente. Para detectarla se usa iana-time-zone, que ya está en `Cargo.lock` como dependencia indirecta, se mantiene (versión de enero de 2026) y lee `/etc/localtime` en Linux, el sistema en macOS y la zona de Windows convertida a su nombre IANA. Al pasarla a dependencia directa se justifica según la regla de dependencias de `CONTRIBUTING.md`.
- **Modo sencillo:** siempre preguntas por línea, no solo con TERM=dumb.
- **ISE, WinRM y Git Bash con todas las variables:** `init` instala en modo automático en lugar de dar error. Quien pone todas las `ATENEO_*` quiere una instalación sin preguntas, y eso funciona sin terminal; el mensaje de cada caso solo hace falta cuando hay que preguntar algo.
- **Ctrl+C en las preguntas de texto del modo sencillo:** cierra el proceso sin el mensaje "Cancelado. No se cambió nada." (en Unix por la señal SIGINT; en Windows la consola lo cierra con el código `0xC000013A`). La terminal queda bien y no se escribe nada. Ctrl+D en una línea vacía (en Windows, Ctrl+Z y Enter) sí muestra el mensaje y sale con 130. Se decidió así porque estas preguntas leen con `read_line`, que conserva la edición de la terminal (flechas, Inicio, Fin e historial). Leer tecla por tecla daría el mensaje, pero se perdería esa edición, y eso cuesta más que el mensaje. En la contraseña, que no se muestra ni se edita, Ctrl+C y Ctrl+D sí muestran el mensaje y salen con 130.
- **Ctrl+C heredado en Windows:** tomada el 20 de diciembre de 2026. Si el proceso que lanza ateneo desactivó Ctrl+C (con `SetConsoleCtrlHandler(NULL, TRUE)` o al crearlo con `CREATE_NEW_PROCESS_GROUP`, como hacen algunas herramientas que lanzan comandos), ateneo lo hereda, y Ctrl+C no cierra las preguntas de texto del modo sencillo, que dependen del Ctrl+C de Windows. Por eso `init`, el menú de `config`, `config set` sin `--yes`, `admin create` y `admin reset` llaman a `SetConsoleCtrlHandler(NULL, FALSE)` cuando van a preguntar en una terminal, y Ctrl+C vuelve a funcionar como en una consola normal. Los demás comandos, `config set --yes` y los modos sin terminal no lo cambian, para respetar a quien lanza ateneo en segundo plano a propósito. Si la llamada falla, no se muestra nada y todo sigue como antes: la contraseña y las selecciones cancelan igual, porque leen la tecla directamente.
- **Texto del manual:** queda en esta sección hasta que exista el manual de instalación.

#### Pruebas

- **Tabla de la función pura:** cada fila del orden y cada caso sin terminal, incluidos ISE, WinRM, MSYSTEM, consola heredada, NO_COLOR vacío y CLICOLOR_FORCE con salida redirigida.
- **Trabajo "consola" del CI** (Linux, Windows y macOS), con portable-pty + vt100:
  - Completo: aparecen `┌` y `◇` y hay códigos de color.
  - Sencillo (`NO_COLOR=1` y `--plain`): no hay códigos de color (`ESC[…m`) ni spinners, y las selecciones se contestan escribiendo el número.
  - ASCII (`--ascii`): ningún símbolo del tema fuera de ASCII.
  - Automático: con `std::process::Command` y tuberías, funciona con todas las variables y falla con la lista correcta si falta alguna.
- **Ctrl+C en la contraseña del modo sencillo:** debe mostrar "Cancelado. No se cambió nada.", salir con el código 130 y no por la señal, y dejar el eco encendido. Se revisa en Linux y macOS leyendo la configuración desde el lado maestro de la terminal (`get_termios` de portable-pty, con los tipos de nix), y en Windows con `GetConsoleMode`, desde el mismo ejecutable de las pruebas. No se usa `stty -a` en la misma terminal, porque macOS la revoca cuando termina `ateneo`, que es el jefe de sesión, y cualquier programa nuevo falla con `Bad file descriptor`. Para eso la contraseña lee con `Term::read_key_raw`: con `read_key`, en Unix `console` se manda SIGINT y en Windows la consola cierra el proceso, sin el mensaje. Ctrl+D cancela igual; eso lo cubre una prueba de `prompt.rs`.
- **Ctrl+C en una pregunta de texto del modo sencillo:** debe dejar el eco encendido y no crear `ateneo.toml`. La prueba también fija cómo termina hoy (por la señal en Unix, con `0xC000013A` en Windows), según lo decidido en "Decisiones". En Windows también pasa cuando se lanza desde un proceso que ignora Ctrl+C (ver "Ctrl+C heredado en Windows"), pero el CI no prueba ese caso; está en "Pendiente de verificar".
- **PostgreSQL:** los runners de Windows y macOS no tienen contenedores de servicio. Ahí las pruebas con PTY llegan hasta antes de la base, y la instalación completa se prueba en Linux.
- **Cómo corren:** están en `crates/ateneo/tests/consola.rs`, marcadas con `#[ignore]`. Los trabajos `consola-linux` (con PostgreSQL 17) y `consola` (Windows y macOS, sin la instalación completa) las corren con `-- --ignored`.

#### Pendiente de verificar

- **PowerShell ISE: verificado** el 30 de noviembre de 2026 a mano. `ateneo init` reconoce ISE y muestra su mensaje. Hallazgo: las tildes salen mal ("asÃ", "espaÃ±ol", "ejecÃºtalo"), porque ISE lee la salida de los programas con una página de códigos y no como UTF-8. Se arregló convirtiendo la salida a la página ANSI solo en ISE (ver "Texto en PowerShell ISE"), y el arreglo se verificó a mano en ISE con `init` sin variables, la instalación automática completa y `--help`.
- **`Enter-PSSession`:** prueba manual con `Enter-PSSession localhost`. Necesita WinRM activado, y no se activa en el equipo de desarrollo, así que queda pendiente hasta tener un equipo de pruebas con WinRM.
- **Ctrl+C en Linux y macOS: verificado** en el run del CI de `9531199`, con todos los trabajos en verde. En el run anterior, las pruebas `ctrl_c_on_the_plain_password_leaves_echo_on` y `ctrl_c_on_a_plain_text_question_leaves_echo_on` fallaron en macOS con `Bad file descriptor`, al lanzar `stty -a` en la terminal ya revocada. Desde `9531199` leen la configuración desde el lado maestro.
- **`FORCE_COLOR=0` y `CLICOLOR_FORCE=0`:** hoy encienden los colores, porque solo se mira que la variable no esté vacía. Lo normal es que "0" no fuerce nada. Solo afecta al modo automático. Se corrige antes de publicar la 0.1.
- **Licencias al empaquetar:** el crate publicado y el paquete npm no llevan `LICENSES/MIT.txt`, que pide la licencia MIT del tema derivado de cliclack y, desde el paso 3, la de la lista de contraseñas de SecLists en `ateneo-core`. `npm/ateneo/package.json` y `README.md` dicen solo AGPL, y para seguir REUSE falta `LICENSES/AGPL-3.0-or-later.txt`. Se resuelve antes de publicar la 0.1, junto con la distribución (paso D).
- **Instalación completa en Windows y macOS en el CI:** el trabajo `consola` la salta, pero `test-windows` y `test-macos` ya levantan PostgreSQL 17 sin contenedores. Se puede repetir ese paso en `consola` para probar la instalación completa en los tres sistemas.
- **`ateneo.toml` en un disco sin permisos:** probar a mano `init` y `config set` con `ATENEO_CONFIG` en una memoria FAT32 o exFAT, y en una carpeta de red, para confirmar que dan el error `config-error-protect` y no dejan el archivo ni el `.tmp`. Las pruebas automáticas solo cubren NTFS.
- **Cuenta del servicio de Windows (paso D):** decidir con qué cuenta corre el servicio (LocalSystem, LocalService, NetworkService o una cuenta virtual `NT SERVICE\ateneo`). Con LocalSystem basta la entrada de SYSTEM; con las demás hay que ver si `ateneo.toml` necesita una entrada propia para esa cuenta y quién la agrega al instalar el servicio.
- **Falsos positivos de antivirus:** Kaspersky borró el ejecutable de pruebas de consola como `VHO:Trojan-Ransom.Win32.Convagent.gen` y bloqueó su ejecución hasta excluir `target\` también de "Prevención de intrusiones y Firewall". Puede pasar lo mismo con `ateneo.exe`, que cambia permisos de archivos y lanza procesos. Antes de publicar binarios hay que decidir si se firma el código en Windows (y cómo se guarda la clave) y cómo se reportan los falsos positivos a los antivirus principales.
- **Prueba de Ctrl+C heredado en Windows:** falta una prueba solo para Windows (por ejemplo `ctrl_c_works_when_the_parent_ignores_it`) que lance ateneo con Ctrl+C desactivado y compruebe que Ctrl+C lo cierra con `0xC000013A`. Hoy solo se comprueba a mano, corriendo las pruebas de consola desde un proceso que ignora Ctrl+C. La prueba necesita un proceso intermediario que ignore Ctrl+C sin cerrarse:
  - portable-pty 0.9 lanza los procesos con banderas fijas y no deja pasar `CREATE_NEW_PROCESS_GROUP`;
  - con `cmd /c start /b /wait`, `cmd` no devuelve el código de salida de ateneo y también recibe el Ctrl+C;
  - un intermediario que lance ateneo con `CREATE_NEW_PROCESS_GROUP` comparte la consola, recibe también el Ctrl+C y se cierra solo, así que la prueba pasaría aunque ateneo no tuviera el arreglo.

  Para que no se cierre, el intermediario tendría que llamar a `SetConsoleCtrlHandler(NULL, TRUE)` en su propio proceso, con otra excepción de `unsafe_code` en las pruebas. Esa llamada no afecta a las demás pruebas, porque corre en un proceso aparte.

#### Texto para el manual de instalación

Queda aquí hasta que exista el manual.

- Ejecuta `ateneo init` en PowerShell normal o en Windows Terminal. No funciona en PowerShell ISE ni dentro de `Enter-PSSession`; para un servidor remoto, conéctate por SSH.
- En Git Bash usa `winpty ateneo init` o abre Git Bash dentro de Windows Terminal.
- Si rediriges la salida en PowerShell 5.1 (por ejemplo `ateneo status > estado.txt` o `ateneo status | Out-File estado.txt`) y las tildes salen mal, ejecuta antes `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new()`. Este cambio dura hasta cerrar la ventana; Ateneo nunca lo hace por su cuenta.
- `ateneo.toml` guarda la contraseña de la base. Si otros usuarios del equipo pueden leerlo, `ateneo status` lo avisa y muestra el comando exacto para tu equipo, con tu usuario y las cuentas que hay que quitar; cópialo tal cual. En Windows tiene esta forma, y funciona en PowerShell y en cmd:

  ```
  icacls "C:\ruta\ateneo.toml" /inheritance:r /remove:g "*S-1-5-32-545" /grant:r "EQUIPO\usuario:F" "*S-1-5-18:F" "*S-1-5-32-544:F"
  ```

  `/inheritance:r` quita los permisos heredados de la carpeta, `/remove:g` quita a cada cuenta que podía leerlo (por su SID, para que no dependa del idioma de Windows; en el ejemplo, Usuarios) y `/grant:r` deja control total a tu usuario, SYSTEM (`S-1-5-18`) y Administradores (`S-1-5-32-544`). En Linux y macOS el comando es `chmod 600 "/ruta/ateneo.toml"`. Ateneo no cambia los permisos por su cuenta desde `status`; `init` y `config set` sí dejan el archivo protegido al escribirlo.
- Guarda `ateneo.toml` en un disco NTFS. En FAT32, exFAT o algunas carpetas de red no se pueden poner permisos, y Ateneo no escribe ahí la contraseña.

#### Cuándo se programa

- **En el paso A5, después del CI (A3) y antes del paso 3.** El paso 3 suma preguntas nuevas (`admin create`, contraseña con confirmación) que conviene que nazcan con los modos y con el modo automático.
- **Archivos que se tocan:**
  - `Cargo.toml` y `crates/ateneo/Cargo.toml`: anstyle-query; portable-pty y vt100 como dependencias de desarrollo, y nix (solo Unix, solo `term`) para leer la configuración de la terminal en las pruebas; función ToolHelp de windows-sys.
  - `crates/ateneo/src/terminal.rs`, que pasa a `terminal/`:
    - `mod.rs`: modo y función pura.
    - `windows.rs`: VT, procesos antecesores y fuente.
    - `theme.rs`: símbolos Unicode y ASCII, y el mensaje de cancelación en español.
  - `crates/ateneo/src/prompt.rs`: spinner según el modo y preguntas por línea del modo sencillo.
  - `crates/ateneo/src/cli.rs` y `main.rs`: `--plain` y `--ascii`.
  - `crates/ateneo/src/init.rs`: modo automático.
  - `crates/ateneo/src/config_cmd.rs`: los mismos mensajes sin terminal.
  - `crates/ateneo-core/src/config/mod.rs`: `ATENEO_SITE_LANGUAGE` y `ATENEO_TIMEZONE` con sus valores por defecto.
  - `crates/ateneo/src/status.rs`: zona horaria pendiente si quedó en UTC por no detectarse.
  - `crates/ateneo/locales/es/consola.ftl`.
  - `crates/ateneo/tests/consola.rs` (nuevo) y `tests/cli.rs`.
  - `.github/workflows/ci.yml`: trabajos `consola-linux` y `consola`.

## Permisos de `ateneo.toml`

`ateneo.toml` puede guardar la contraseña de la base, así que solo deben leerlo quien administra Ateneo y el sistema.

- **Al escribir en Windows** (`crates/ateneo-core/src/config/acl.rs`): `create_new` y `replace` abren el archivo (o el `.tmp`) sin compartirlo (`share_mode(0)`), para que nadie más lo abra mientras tanto, y antes de escribir nada le ponen con `SetSecurityInfo` una ACL protegida, que no hereda de la carpeta, con tres entradas de control total: el usuario actual, SYSTEM y Administradores, como hace OpenSSH en Windows. SYSTEM y Administradores quedan para que un futuro servicio o un respaldo puedan leerlo. Al renombrar el `.tmp` dentro del mismo disco, el archivo conserva su ACL, y un `ateneo.toml` anterior a A6 queda protegido con el siguiente `config set`.
- **Discos sin permisos:** si el disco no guarda permisos (`GetVolumeInformationByHandleW` sin `FILE_PERSISTENT_ACLS`, como FAT32, exFAT o algunas carpetas de red) o la ACL no se puede poner, no se escribe nada: se borra el archivo o el `.tmp` y se muestra `config-error-protect`. Ateneo no guarda la contraseña sin proteger.
- **Al escribir en Linux y macOS:** el archivo se crea con `0600`, como desde el paso 2.
- **Aviso en `status`:** antes de conectar a la base, `config::file_access` revisa el archivo, si existe.
  - En Windows lee la ACL y cuenta como lectores las entradas que permiten leer (`FILE_READ_DATA`, `GENERIC_READ` o `GENERIC_ALL`) a cualquier cuenta que no sea el usuario actual, SYSTEM o Administradores. Una ACL nula cuenta como legible por todos. Las entradas que niegan, o que solo permiten escribir, no cuentan.
  - En Linux y macOS cuenta cualquier permiso del grupo o de otros (`mode & 0o077`).
  - El aviso nombra a quién puede leerlo y termina con el comando exacto para arreglarlo: en Windows, `icacls` con `/inheritance:r`, `/remove:g` con el SID de cada lector y `/grant:r` con el nombre real del usuario entre comillas (no `$env:USERNAME`, que falla en PowerShell por los dos puntos), SYSTEM y Administradores por SID; en Linux y macOS, `chmod 600`. El comando funciona en PowerShell y en cmd. `status` nunca cambia los permisos.
- **Dependencias:** ninguna nueva. `ateneo-core` usa windows-sys solo en Windows, con las funciones `Win32_Security`, `Win32_Security_Authorization`, `Win32_Storage_FileSystem`, `Win32_System_SystemServices` y `Win32_System_Threading`. Se descartó llamar a `icacls.exe` desde Ateneo (su salida depende del idioma y abre otro proceso) y los crates de ACL poco mantenidos.
- **Pruebas:**
  - En Windows, `create_new` y `replace` dejan exactamente las tres entradas, sin herencia; `replace` vuelve privado un archivo que heredaba permisos; un archivo con lectura para Usuarios se informa con su nombre y su SID; y la clasificación de entradas tiene su prueba pura.
  - En Linux y macOS, `0600` es privado y `0644` no.
  - De punta a punta en los tres sistemas (`tests/cli/status.rs`): sin aviso con un archivo privado; con aviso, antes de la conexión, al abrirlo; y después de ejecutar el comando del aviso, sin aviso otra vez.

## Autenticación (paso 3)

Plan aprobado el 5 de diciembre de 2026.

### Alcance

Todavía no hay servidor web: Axum, el panel y las cookies llegan en el paso 7. Este paso construye en `crates/ateneo-core/src/auth/` toda la lógica, con sus pruebas, más los comandos de consola. Las pantallas usan esa lógica en el paso 7.

| Entra en el paso 3 | Queda para después |
|---|---|
| Cuentas del personal con correo y contraseña: Argon2id, 15 caracteres como mínimo, lista de contraseñas prohibidas y palabras del contexto | Formulario de inicio de sesión, cookies, CSRF y botón de salir (paso 7) |
| Inicio de sesión en el núcleo: contraseña, luego TOTP o código de respaldo, límite de intentos y registro | Pantalla para activar la verificación en dos pasos con el código QR dibujado (paso 7). El núcleo ya entrega la clave manual y el enlace `otpauth://` |
| Sesiones: crear, comprobar, renovar, caducar, cerrar una o todas, y límite por cuenta | Pantallas "Usuarios y roles", "Mis sesiones" y "Seguridad" (paso 7) |
| Verificación en dos pasos con TOTP propio y 10 códigos de respaldo | Inicio de sesión con Google y Microsoft, `user_identities` en uso y cuentas de lector (0.2) |
| Roles predefinidos y personalizados, catálogo de permisos, delegación y super admin con todos los permisos | Revisión externa de contraseñas filtradas (Have I Been Pwned), apagada por defecto, después de la 0.1 |
| `ateneo admin create`, `ateneo admin reset`, las preguntas del super admin en `init` y el resumen de cuentas en `status` | Bloqueo de IP por descargas masivas con `blocked_ips` (pasos 7 y 9) |

### Consola

Los comandos usan los modos de "Consola en distintos entornos": completo, sencillo, ASCII y automático. Ctrl+C en cualquier pregunta muestra "Cancelado. No se cambió nada." y sale con 130. `admin create` y `admin reset` necesitan una instalación hecha; si falta, dicen "Primero ejecuta `ateneo init`".

- **`ateneo init`:** después de la base, pregunta el nombre completo, el correo y la contraseña del super admin (oculta y con confirmación), como en el mockup de `docs/planificacion.md`, y sigue con el idioma, la zona horaria y "¿Todo correcto?". Nada se escribe hasta confirmar. La instalación y la cuenta se guardan en la misma transacción, y el sitio queda "recién instalado" (`fresh`). En modo automático:
  - con `ATENEO_ADMIN_NAME`, `ATENEO_ADMIN_EMAIL` y `ATENEO_ADMIN_PASSWORD_FILE`, crea la cuenta;
  - sin ninguna de las tres, instala sin cuenta, deja el sitio en `install_incomplete` y termina con "Siguiente paso: `ateneo admin create`";
  - con solo alguna, da error con la lista de las que faltan.
  - El archivo se lee y la contraseña se revisa antes de conectarse a la base, así que una contraseña rechazada no escribe nada.
  - Con terminal, si la contraseña no cumple la política, dice el motivo y la vuelve a pedir; si la confirmación no coincide, pide las dos otra vez. El resumen muestra el nombre y el correo, nunca la contraseña.
  - Si el correo ya tiene una cuenta en esa base, no guarda nada, tampoco `ateneo.toml`, y sugiere `admin reset`.
  - Con cuenta, termina con "Listo: Ateneo quedó instalado con tu cuenta de super administrador. Por seguridad, activa la verificación en dos pasos en los próximos 7 días."
- **`ateneo admin create`:** usa las mismas preguntas y validaciones de `init`, con un resumen "¿Crear este super administrador?". La respuesta por defecto es "no": crea una cuenta con todos los permisos en un sitio que puede estar funcionando, así que pide un sí explícito, como `config`. Si la respuesta es no, dice "No se creó la cuenta." y sale con 130.
  - Sin `ateneo.toml` usa el mensaje de `config`: "No existe <ruta>. Ejecuta primero `ateneo init`." Con el archivo, pero sin instalación en la base (sin `site.state`), dice "Primero ejecuta `ateneo init`."
  - Si el correo ya existe, sin distinguir mayúsculas, sugiere `admin reset` y no crea nada.
  - Si ya hay otros super admins activos, lo dice ("Ya hay 2 super administradores activos; esta será una cuenta de emergencia") y sigue. Cuenta con `admin::active_super_admins`, la misma consulta que usa la auditoría.
  - En la 0.1 no hay correo ni notificaciones, así que la cuenta nueva solo queda en la auditoría; el aviso a los demás super admins llega con las notificaciones, en una versión posterior.
  - Si el sitio estaba en `install_incomplete`, pasa a `fresh`; una cuenta de emergencia no cambia un sitio que ya está en otro estado.
  - Queda en la auditoría como `admin.create`, con actor consola. Solo guarda el id de la cuenta y cuántos super admins activos había; el correo y el nombre no, porque `audit_log` no se puede borrar.
  - En modo automático usa las tres `ATENEO_ADMIN_*`; si falta alguna, muestra la lista y los mensajes de ISE, WinRM y Git Bash. Lee el archivo y revisa la contraseña con el dominio de `ateneo.toml` antes de conectarse, y no pide `--yes`.
- **`ateneo admin reset [correo] [--yes]`:** solo para super admins; a las demás cuentas las restablece un super admin desde el panel (paso 7).
  - Sin `ateneo.toml` usa el mensaje de `config`, y sin instalación en la base dice "Primero ejecuta `ateneo init`", como `admin create`.
  - El correo llega como argumento o en `ATENEO_ADMIN_EMAIL`. Si están los dos y son correos distintos, da error antes de conectarse; si solo cambian las mayúsculas o los espacios al borde, cuentan como el mismo.
  - Sin correo y con terminal, muestra la lista de super admins activos para elegir, con su nombre, su correo, si tienen verificación en dos pasos y cuántas sesiones abiertas tienen. Si no hay ninguno, sugiere `ateneo admin create`.
  - Una cuenta que no es super admin, una desactivada (no se reactiva) o un correo sin cuenta se rechazan con su mensaje, sin cambiar nada.
  - Pide la nueva contraseña y su confirmación, con el nombre y el correo de la cuenta como contexto de la política; si no cumple, dice el motivo y la vuelve a pedir.
  - Antes de confirmar muestra qué va a pasar: "Se cambiará la contraseña de Ana Pérez (ana@…)", "Se desactivará la verificación en dos pasos y sus códigos de respaldo" (o "No tiene verificación en dos pasos") y "Se cerrarán sus N sesiones abiertas" (o "No tiene sesiones abiertas"). Todo pasa en una transacción, junto con borrar los intentos fallidos de esa cuenta.
  - "¿Restablecer esta cuenta?" tiene "no" por defecto; si la respuesta es no, dice "No se cambió la cuenta." y sale con 130. `--yes` salta la pregunta, con terminal o sin ella. Termina con "Listo: se restableció la cuenta <correo>." y el recordatorio de los 7 días.
  - Como el super admin queda sin verificación en dos pasos, sus días de gracia vuelven a empezar (ver "Verificación en dos pasos obligatoria").
  - En modo automático pide el correo (como argumento o en `ATENEO_ADMIN_EMAIL`), `ATENEO_ADMIN_PASSWORD_FILE` y `--yes`, como `config set`; si falta algo, muestra la lista y los mensajes de ISE, WinRM y Git Bash. Lee el archivo antes de conectarse, y revisa la contraseña con la política cuando ya conoce el nombre de la cuenta, antes de escribir nada.
  - Queda en la auditoría como `admin.reset`, con actor consola, destino `user/<id>` y solo `closed_sessions`, `two_factor_removed` y `cleared_attempts` en los detalles.
  - **Nunca crea ni escribe la clave de cifrado.** Si `ateneo.toml` tiene la clave, solo la lee para calcular el HMAC de los correos de la cuenta y borrar sus intentos fallidos. Si no la tiene, restablece la cuenta igual, sin borrar esos intentos (`cleared_attempts` queda en `null`), y lo avisa en pantalla dos veces: antes de confirmar ("no se borrarán") y al final ("No se borraron"). Una clave nueva dejaría ilegibles las verificaciones en dos pasos de las demás cuentas. Si la clave está pero no sirve (Base64 inválido o largo incorrecto), se detiene con el error de configuración, sin mostrar la clave y antes de tocar la cuenta.
- **El reset en el núcleo** (`auth::admin`, commit 8a):
  - `super_admins` lista los super admins activos, con su correo principal, si tienen verificación en dos pasos y cuántas sesiones abiertas tienen; `find` busca un correo sin distinguir mayúsculas y responde `SuperAdmin`, `NotSuperAdmin`, `Disabled` o `Missing`.
  - `prepare_password` revisa la contraseña con `policy::check`, con el nombre y el correo de la cuenta como contexto, y solo después calcula el hash. `NewPassword` no implementa `Debug`.
  - `reset_super_admin` toma el candado de los roles, bloquea la fila de la cuenta y vuelve a revisar que sea un super admin activo; si no, responde `NotSuperAdmin`, `Disabled` o `Missing` sin escribir nada. En la misma transacción cambia la contraseña, borra la semilla TOTP (confirmada o pendiente), los códigos de respaldo y los tokens del segundo paso, cierra como vencidas las sesiones sin uso y las demás con el motivo `reset`, borra los intentos fallidos si recibió la clave (los correctos se quedan, así que los lugares conocidos siguen contando) y vuelve a empezar los 7 días de gracia con `mfa::restart_grace`, aunque la gracia siguiera corriendo o ya hubiera pasado.
- **En el núcleo** (`auth::admin`, commit 7a):
  - `prepare` revisa el nombre (sin espacios al borde, de 1 a 200 caracteres y sin caracteres de control), el correo (sin espacios al borde, hasta 254 caracteres, una sola `@` y sin espacios ni caracteres de control; se guarda tal como se escribió) y la contraseña con `policy::check`, con el dominio, el nombre y el correo como contexto. Solo después calcula el hash.
  - Ni la cuenta preparada ni los datos de entrada implementan `Debug`, así que la contraseña y su hash no se pueden imprimir por error.
  - `create_super_admin` toma el mismo candado de los roles, crea la cuenta del personal con su correo principal (sin verificar, porque la consola no envía correos), le da el rol de super admin y empieza sus 7 días de gracia. Sin instalación responde `NotInstalled`, y con un correo repetido, sin distinguir mayúsculas, responde `EmailTaken` sin escribir nada.
  - `install::save` recibe la cuenta opcional y guarda la instalación y la cuenta en la misma transacción; si el correo está repetido, no guarda nada.
- **La contraseña sin terminal** solo se lee de `ATENEO_ADMIN_PASSWORD_FILE`, nunca de una variable ni de la línea de comandos.
  - Del archivo solo se quita un salto de línea final (`\n` o `\r\n`); los espacios se conservan.
  - Se leen como máximo 4 KiB, sin leer el archivo entero: si pesa más, es un error, porque una contraseña tiene como máximo 256 caracteres. Un archivo vacío, que no existe o que no es texto UTF-8 también da error.
  - Los errores dicen la variable y la ruta, nunca el contenido del archivo.
  - Si `ATENEO_ADMIN_PASSWORD` tiene valor, `init` y `admin create` se detienen antes de hacer nada, con o sin terminal, y explican cómo usar el archivo. El mensaje no muestra el valor.
  - **Por qué nunca en una variable de entorno:** otros procesos del mismo usuario pueden leerla (en Linux, en `/proc/<pid>/environ`); aparece en `docker inspect` y en `docker compose config`; la heredan los procesos hijos; y puede quedar en los registros del CI, en el historial de la shell (`export …`) o en los informes de fallos.
  - **Recomendación:** un archivo con permisos `600` o un secreto de Docker (`/run/secrets/…`), borrado después de instalar. Ateneo no exige ni revisa los permisos del archivo, porque los secretos de Docker suelen montarse con `444`.
- **`ateneo status`:** después de la zona horaria muestra las cuentas que deben tener verificación en dos pasos, con `mfa::required_accounts` (commit 9), sin escribir nada en la base:
  - los super admins activos, cada uno con su nombre, su correo y si tiene la verificación activa, cuántos días de gracia le quedan o si ya los pasó. Si no hay ninguno, lo avisa con "Ejecuta `ateneo admin create`";
  - las demás cuentas activas con permisos sensibles, por nombre, solo si están en gracia o ya la pasaron, hasta 10 y después "y N más". Las que ya la tienen activa solo entran en el conteo;
  - el conteo, por ejemplo "1 de 3 cuentas la tienen, 1 en días de gracia y 1 con los días de gracia vencidos", con `mfa::summary`, el mismo que usará el Inicio del panel;
  - si alguna pasó sus días de gracia, un aviso de que solo puede activarla o salir.
  - Una cuenta sin fecha de gracia (un rol dado por SQL directo) se muestra con 7 días, como la calcula `mfa::state`; la fecha se guarda en su primer acceso.

### Contraseñas

- **Largo:** de 15 a 256 caracteres, contados como caracteres Unicode y no como bytes. El tope evita que una contraseña enorme se use para cargar el servidor; ASVS pide permitir al menos 64.
- **Sin cambios:** la contraseña se verifica tal como llega, sin recortar, sin cambiar mayúsculas y sin normalizar. No hay reglas de composición ni caducidad.
- **Argon2id** con m = 47104 KiB (46 MiB), t = 1 y p = 1, como pide el Apéndice C de ASVS 5.0. El hash guarda sus parámetros (formato PHC); si los parámetros cambian, la contraseña se vuelve a calcular la próxima vez que la persona entra. Se calculan como mucho 4 hashes a la vez, para no agotar la memoria.
- **Lista prohibida:** las contraseñas de 15 caracteres o más del top 1 000 000 de xato-net, de SecLists (`Passwords/Common-Credentials/xato-net-10-million-passwords-1000000.txt`, licencia MIT). Salen de filtraciones reales, así que cubren a la vez "las más comunes" y "las filtradas". Se comparan sin distinguir mayúsculas. El archivo original tiene 10 908 de ese largo, pero la lista queda en 10 898, porque al pasarlas a minúsculas se quitan las repetidas. Quedan en `crates/ateneo-core/data/common-passwords.txt`, de unos 200 KB; como es un archivo de datos sin comentarios, su licencia va al lado, en `common-passwords.txt.license`. La genera `scripts/update-common-passwords.sh`, que descarga el archivo de un commit fijo de SecLists, se detiene si su SHA-256 no coincide con el valor fijo del script y se detiene también si alguna contraseña que queda no es ASCII imprimible. El aviso de copyright de SecLists ("Copyright (c) 2018 Daniel Miessler") se suma a `LICENSES/MIT.txt`, y `ateneo-core` pasa a `license = "AGPL-3.0-or-later AND MIT"`, como `crates/ateneo` con el tema de cliclack.
- **Palabras del contexto:** "ateneo", "repositorio", "institucional", el dominio y cada una de sus partes, el nombre y las siglas de la institución (cuando existan, en el paso 7), y el nombre y la parte del correo antes de la @ de la persona. Se rechaza la contraseña que contiene alguna de ellas, sin distinguir mayúsculas. Las siglas de la institución de 3 letras o más cuentan siempre (por ejemplo, UCE o EPN); las de 1 o 2 letras no cuentan, porque se repiten demasiado dentro de palabras normales (por ejemplo, "ug" en "sugar"). Las demás palabras de menos de 4 letras tampoco cuentan.
- **Mensajes:** al rechazar una contraseña se explica por qué ("es muy común", "contiene tu nombre" o "contiene el nombre de Ateneo o de tu institución") y se vuelve a preguntar.

### Inicio de sesión e intentos fallidos

- **Una sola forma de entrar en la 0.1:** correo y contraseña, y después TOTP o un código de respaldo. Solo `auth::login` crea sesiones. La consola no inicia sesiones; `admin create` y `admin reset` exigen acceso de administrador al servidor.
- **Mensaje único:** "Correo o contraseña incorrectos" si el correo no existe, si la cuenta no tiene contraseña (`password_hash` vacío, como tendrán los lectores que entran con Google o Microsoft en la 0.2), si es una cuenta de lector, si está desactivada o si la contraseña es mala. En todos esos casos se calcula exactamente un Argon2id (uno falso si no hay hash), para que el tiempo de respuesta no lo delate. El motivo real solo queda en `login_attempts`.
- **Con verificación en dos pasos:** si la contraseña está bien y la cuenta tiene TOTP confirmado, `login` responde que falta el segundo paso y no crea sesión. El segundo paso llega en el commit 5.
- **Límites:** la cuenta se identifica por el HMAC del correo, exista o no, así que un correo inventado se limita igual que uno real. La IP es la dirección exacta en IPv4 y el bloque `/64` en IPv6, porque una conexión suele tener un `/64` entero. Las esperas cuentan desde el último fallo.
  - **Racha por cuenta e IP:** desde el 5.º fallo seguido hay que esperar, y la espera se duplica: 1, 2, 4, 8 y después siempre 15 minutos. La racha solo se reinicia al entrar bien desde esa cuenta e IP, o tras 24 horas seguidas sin fallos. Así, un atacante desde una IP tiene 4 intentos libres y después queda en 4 por hora, mientras siga.
  - **Por cuenta, desde cualquier IP:** 20 fallos en 1 hora dan 15 minutos de espera. Después del primer bloque de 20, quedan como mucho 4 intentos por hora para esa cuenta, sin importar cuántas IPs se usen.
  - **Por IP, sumando todas las cuentas:** 30 fallos en 15 minutos dan 15 minutos de espera. Entrar bien no borra este contador.
  - **Lugares conocidos:** un par cuenta + IP (o `/64`) con un inicio de sesión completo en los últimos 30 días no pasa por los dos límites anteriores, solo por su racha. Completo quiere decir que no cuenta haber escrito bien la contraseña si faltaba el segundo paso.
  - Los intentos rechazados por espera no cuentan como fallos, así que insistir no alarga la espera.
  - Los códigos TOTP y de respaldo cuentan en el mismo contador (commit 5). `admin reset` y un super admin (paso 7) también pueden borrar el contador.
  - **Sin carreras:** con un candado de PostgreSQL por correo, se revisan los límites y se anota el intento como `pending`, que ya cuenta como fallo. Después corre Argon2id, sin tener ocupada una conexión, y al final se anota el resultado.
- **Sin bloqueos maliciosos:** una cuenta nunca queda bloqueada para siempre; la espera más larga es de 15 minutos. Quien falla a propósito desde otra red no deja afuera a la persona en su red de siempre, porque los límites por cuenta y por IP no se aplican a los lugares conocidos. El costo: si la cuenta está bajo ataque, quien entra por primera vez desde una red nueva tiene que esperar. En una universidad, donde todo el campus suele salir por una sola IP, los lugares conocidos evitan que 30 fallos de cualquiera dejen afuera al campus entero.
- **Registro de intentos para ASVS (16.3.1):** `login_attempts` es el registro de los intentos de autenticación, con su motivo (`unknown_email`, `no_password`, `not_staff`, `disabled`, `bad_password`, `bad_code`, `second_factor`, `throttled`). Se usa para los límites y se borra a los 90 días. De cada espera solo se anota el primer intento rechazado; los siguientes responden igual sin escribir en la base, para que nadie la llene a la velocidad de la red.
- **En `audit_log`, que no se puede borrar,** solo van los inicios de sesión correctos, las salidas, las sesiones cerradas por la sexta y el comienzo de cada espera (ver "Registro"). Los fallos no, para que un atacante no la haga crecer sin límite.
- **El correo en `login_attempts`** no se guarda en claro ni como SHA-256 simple: los correos se adivinan fácil, y con una copia de la base bastaría calcular el SHA-256 de los correos de la institución para saber quién intentó entrar. Se guarda como HMAC-SHA256 del correo en minúsculas, con una clave secreta de la instalación (ver "Clave de cifrado"). Sigue midiendo 32 bytes, y sirve igual para contar los intentos de una misma cuenta.

### Verificación en dos pasos

- **TOTP propio** según RFC 6238, con `hmac` y `sha1` de RustCrypto: intervalos de 30 segundos y 6 dígitos. Se acepta un intervalo antes y uno después, para tolerar relojes desfasados.
- **Un solo uso:** se guarda el último intervalo usado (`last_used_step`), y se rechaza un código del mismo intervalo o de uno anterior.
- **HMAC-SHA-1, por compatibilidad:** el Apéndice C de ASVS 5.0 marca HMAC-SHA-1 como "legado" (L): no se recomienda en diseños nuevos, pero se acepta por compatibilidad. Varias apps de autenticación muy usadas ignoran el algoritmo del enlace `otpauth://` y calculan siempre con SHA-1, así que con SHA-256 la verificación no funcionaría para muchas personas. El riesgo es bajo: HMAC-SHA-1 no depende de que SHA-1 resista colisiones, y cada código vive 30 segundos. Queda en el inventario criptográfico como excepción justificada.
- **Semilla:** 160 bits del generador aleatorio del sistema operativo. Se muestra en Base32 como clave manual, y en el enlace `otpauth://` para el QR del paso 7. La codificación Base32 es propia, de unas 20 líneas, y se compara con los vectores de RFC 4648.
- **Activación:** la semilla queda pendiente hasta que la persona escribe un código correcto (`confirmed_at`). Recién entonces se activa y se muestran los 10 códigos de respaldo, una sola vez.
- **Códigos de respaldo:** 10 códigos con el formato `L-0000-0000`, por ejemplo `C-4821-9073`. La letra, de la A a la J, es el número del código y no es secreta; los 8 dígitos sí (unos 26,6 bits cada uno). Se guardan con Argon2id y una sal de 128 bits, sirven una sola vez, y generar otros anula los anteriores. Al revisar uno, se busca solo la fila de esa letra y se calcula un solo Argon2id; si la fila ya se usó o no existe, se calcula el hash falso, para que el tiempo sea el mismo.
- **Segundo paso del inicio de sesión:** si la contraseña está bien y la cuenta tiene TOTP, `login` entrega un token de 256 bits y guarda solo su SHA-256 en `login_challenges`. El token vale 5 minutos, solo para esa cuenta y desde la misma IP o `/64` (sin IP, solo sin IP), admite 5 códigos equivocados y se borra al completar el ingreso o al quinto fallo. El segundo paso distingue TOTP y código de respaldo por el formato, y sus intentos cuentan en los mismos límites que la contraseña, con el mismo candado.
- **Cambios en la verificación:** activarla, confirmarla, desactivarla y generar códigos nuevos exigen haber escrito la contraseña hace 5 minutos o menos. Desactivarla exige además un código TOTP o de respaldo válido, y borra la semilla, los códigos de respaldo y los tokens del segundo paso.
- **Secretos en memoria:** la clave de `[encryption]`, las semillas, los códigos de respaldo, los tokens de sesión y del segundo paso y las contraseñas de las personas viven en tipos que se borran con `zeroize` al soltarlos, muestran `[REDACTED]` en `Debug` y no se pueden serializar.
- **Contraseñas en memoria:** `auth::password::Password` no tiene `Display`, `Clone` ni `Deref`, y no se compara con `==`: el texto solo se obtiene con `expose()`. `login`, `reauthenticate`, `prepare` y `prepare_password` la exigen, así que no se puede pasar un correo en su lugar. Las copias que hacen la política, la lista de contraseñas comunes y Argon2id también se borran. El borrado es lo mejor posible, no una garantía: no alcanza las copias internas de cliclack, console y el sistema operativo. La contraseña de la base queda fuera, porque es parte de la URL de conexión que se guarda en `ateneo.toml`.
- **Comparación en tiempo constante:** los códigos se comparan con `ConstantTimeEq` de `subtle`, del equipo dalek-cryptography. No se usa una comparación propia, porque las optimizaciones del compilador pueden hacer que deje de tardar siempre lo mismo.

### Verificación en dos pasos obligatoria

- **Quién debe tenerla:** el super admin y toda cuenta con alguno de estos permisos: `users.manage`, `roles.manage`, `security.manage`, `settings.manage`, `backups.manage` o, desde el paso 4, `modules.manage`. Para las demás cuentas es opcional y recomendada.
- **Días de gracia: 7.** Empiezan a contar cuando la cuenta pasa a necesitarla: al crearse un super admin, al recibir un rol con alguno de esos permisos, cuando un rol que ya tiene recibe uno de ellos, o después de `admin reset`. La fecha queda en `users.mfa_required_since`, que se vuelve a calcular cuando cambian sus roles o los permisos de sus roles.
  - Durante la gracia, la persona entra normalmente y ve el aviso "Activa la verificación en dos pasos. Te quedan N días".
  - Cuando se terminan, la sesión solo permite activarla y salir. Todo lo demás responde "Primero activa la verificación en dos pasos".
  - Si la cuenta deja de necesitarla, la fecha se borra, y la verificación sigue activa si la persona la había activado.
- **Cómo se calcula** (`auth::mfa`, commit 6b):
  - si la cuenta la necesita se decide siempre con sus roles actuales; la fecha solo marca desde cuándo corre la gracia;
  - dar o quitar un rol, y cambiar los permisos de un rol, vuelve a calcular la fecha en la misma transacción; un segundo rol sensible no la reinicia;
  - si una cuenta la necesita y no tiene fecha (por ejemplo, un rol dado por SQL directo), el primer acceso guarda ese momento como fecha, así que la gracia siempre corre;
  - una fecha en el futuro (reloj del servidor adelantado y luego corregido) vuelve al momento actual en el siguiente acceso, y los días restantes nunca pasan de 7;
  - solo cuenta un TOTP confirmado: una semilla pendiente de `begin` no la cumple.
- **Bloqueo:** pasada la gracia sin TOTP confirmado, toda comprobación de permisos responde `TwoFactorRequired` y queda en la auditoría como `authz.denied` con el motivo `two_factor_required`. Activar la verificación (`begin` y `confirm`) y salir no piden permisos, así que siguen funcionando. Si una cuenta que la necesita la desactiva después de su gracia, queda bloqueada al instante; solo `admin reset` vuelve a empezar la gracia.
- **Por qué 7 días:** alcanza para que alguien que recibe un rol nuevo instale una app de autenticación sin quedar afuera. Es corto para que una cuenta con permisos de administración no pase mucho tiempo sin segundo factor. `status` y la página de estado muestran quién está en gracia y quién ya la pasó.
- **Cómo cumple 6.3.3:** el control pide autenticación multifactor para entrar, y permite relajarlo "con una justificación documentada y un conjunto completo de controles que compensen". Ateneo lo cumple así:
  - las cuentas que pueden cambiar usuarios, roles, seguridad, configuración o respaldos no pueden trabajar sin segundo factor pasados los 7 días;
  - las demás cuentas (depositantes, revisores, editores de metadatos) no pueden tocar nada de eso. Para ellas la excepción se compensa con 15 caracteres como mínimo, la lista prohibida y las palabras del contexto, los límites de intentos, sesiones que caducan, la auditoría de cada inicio de sesión y el aviso en el estado del sistema;
  - los 7 días de gracia son la otra excepción, con el mismo motivo y los mismos controles.

  En `docs/asvs-0.1.md` (S5), 6.3.3 queda como "cumple con excepción documentada", con este texto.

### Clave de cifrado

- **Para qué:** las semillas TOTP se guardan cifradas con AES-256-GCM. Así, un volcado de la base, o un respaldo de `backup now`, que va sin cifrar, no permite saltarse la verificación en dos pasos.
- **Dónde:** `init` crea una clave aleatoria de 256 bits y la guarda en `ateneo.toml`, en `[encryption]`, con `key_id` y `key` (en Base64). El archivo ya tiene los permisos de A6. Si una instalación anterior no tiene clave, la crea el primer comando que la necesita. `config set` no la cambia. La clave no entra en `Config`, que se copia y se compara; se lee aparte con `config::encryption_key`, y `status` la lee sin crearla.
- **Cómo:** cada semilla se cifra con un nonce aleatorio de 96 bits. El id de la cuenta va como dato asociado, para que una semilla copiada a otra cuenta no sirva. Cada fila guarda el `key_id` con que se cifró, para poder cambiar de clave más adelante; el comando para rotarla queda pendiente para S5.
- **Si se pierde `ateneo.toml`, se pierden todas las verificaciones en dos pasos.** La base sigue bien, pero ninguna semilla se puede leer. En ese caso, `status` avisa que hay semillas guardadas con una clave que ya no está. Los super admins se recuperan con `admin reset` y las demás cuentas las restablece un super admin desde el panel; cada persona vuelve a activar su verificación.
- **Respaldos:** `ateneo.toml` debe estar en los respaldos, pero guardado aparte del respaldo de la base. Si los dos van juntos, quien obtenga el respaldo tiene a la vez las semillas y la clave. `backup now` (paso 11) nunca incluye `ateneo.toml`. Esto va también al manual de instalación.
- **Clave para los correos de `login_attempts`:** se deriva de la misma clave, como HMAC-SHA256 de la clave de `[encryption]` con la etiqueta fija `ateneo/login-email/v1`. Así no hay una segunda clave que guardar, y la clave de las semillas nunca se usa directamente para otra cosa. Si la clave cambia o se pierde, los intentos anteriores dejan de coincidir con los nuevos: las rachas y los lugares conocidos vuelven a empezar, y nadie queda bloqueado por eso.
- **En qué commit:** el commit 4 trae el tipo de la clave, la derivación y el HMAC del correo, y `login` recibe la clave derivada. El commit 5 trae `[encryption]` en `ateneo.toml`: que `init` la cree, que la cree el primer comando que la necesite, que `config set` no la cambie y el aviso de clave perdida en `status`. Va junto con AES-256-GCM porque las semillas son su primer uso real; en el paso 3 nadie llama a `login` de verdad, porque no hay servidor hasta el paso 7.

### Sesiones

- **Token:** 256 bits tomados con `getrandom` directamente del generador del sistema operativo (`ProcessPrng` en Windows, `getrandom()` en Linux), y entregados como 43 caracteres en Base64 URL. En la base solo se guarda su SHA-256 (`token_hash`), nunca el token. La sesión se comprueba siempre en el servidor, buscándola en `sessions` solo entre las abiertas, y el hash se compara otra vez con `ConstantTimeEq` de `subtle`.
- **Tiempos (D5):**

  | Cuentas | Sin uso | Máximo | Por qué | Desde |
  |---|---|---|---|---|
  | Con permisos sensibles: super admin y quienes tengan `users.manage`, `roles.manage`, `security.manage`, `settings.manage`, `backups.manage` o, desde el paso 4, `modules.manage` (las mismas del 2FA obligatorio) | 15 minutos | 12 horas | Nivel AAL3 de NIST SP 800-63B-4: 15 minutos sin uso y 12 horas como máximo | Commit 6b |
  | Todas las demás | 30 minutos | 12 horas | Rango de OWASP (Session Management Cheat Sheet) para aplicaciones de menor riesgo, de 15 a 30 minutos. NIST AAL2 permite hasta 1 hora | Commit 4 |

  El tiempo sin uso se decide en cada comprobación con los roles actuales, así que recibir un rol sensible a mitad de una sesión aplica los 15 minutos desde la siguiente petición. La sesión se cierra al pasar el tiempo sin uso, o a las 12 horas aunque se use. `last_seen_at` se escribe como mucho una vez por minuto, para no escribir en la base en cada visita; por eso la sesión puede cerrarse hasta un minuto antes del tiempo exacto, nunca después.
- **Aviso antes de cerrar (paso 7):** 1 minuto antes de cerrar por inactividad, el panel muestra un aviso con la opción de seguir. Mientras la persona escribe en un formulario, la página avisa al servidor que sigue activa, para no perder lo que está escribiendo.
- **Sesiones a la vez:** 5 por cuenta. Al abrir la sexta se cierra la más antigua, y queda anotado. Las funciones que crean, reemplazan o cierran todas las sesiones reciben una transacción, y crear bloquea la fila de la cuenta, así que dos inicios a la vez no pueden pasar el límite.
- **Token nuevo** al entrar y al volver a autenticarse; el anterior se cierra.
- **Volver a autenticarse:** para cambiar el correo, la contraseña o la verificación en dos pasos, o para ver y cerrar las propias sesiones, hace falta haber escrito la contraseña hace 5 minutos o menos (`authenticated_at`).
- **Cierres:**
  - salir cierra la sesión;
  - desactivar una cuenta cierra todas sus sesiones en la misma transacción;
  - al cambiar la contraseña o la verificación en dos pasos se ofrece cerrar las demás;
  - `admin reset` las cierra todas;
  - quien tiene `security.manage` puede cerrar las sesiones de una persona o de todas (paso 7).
- **Borrado:** las sesiones cerradas o vencidas se borran a los 90 días, igual que `login_attempts`, porque guardan la IP y el navegador. Los 90 días cuentan desde que la sesión dejó de servir: el primero entre `revoked_at`, `expires_at` y `last_seen_at` más el tiempo sin uso (30 minutos, tomado de la misma constante del código). Hasta el paso 7 las borra el inicio de sesión al crear una sesión nueva. El paso 4 agrega una tarea periódica de la cola que hace lo mismo, y queda sola desde el paso 7, cuando hay un servidor que la ejecuta.

### Roles y permisos

- **Catálogo en el código:** cada paso agrega sus permisos. El paso 3 trae:

  | Permiso | Nombre en el panel |
  |---|---|
  | `system.status.view` | Ver estado del sistema |
  | `users.manage` | Administrar usuarios |
  | `roles.manage` | Administrar roles |
  | `security.manage` | Administrar la seguridad |
  | `settings.manage` | Cambiar la configuración del sistema |
  | `backups.manage` | Administrar los respaldos |
  | `audit.view` | Ver el registro de auditoría |
  | `items.deposit` | Depositar obras |
  | `items.edit_metadata` | Editar metadatos |
  | `items.review` | Revisar obras |
  | `items.publish` | Publicar obras |
  | `stats.view` | Ver estadísticas |
  | `appearance.manage` | Cambiar la apariencia |
  | `modules.manage` | Activar y configurar módulos |

- **Roles predefinidos**, sembrados por la migración, que no se pueden borrar:
  - **super admin:** todos los permisos, siempre, aunque el catálogo crezca;
  - **administrador:** todos menos `roles.manage`, `security.manage` y `backups.manage`;
  - **depositante:** `items.deposit`;
  - **revisor:** `items.review` e `items.publish`;
  - **editor de metadatos:** `items.edit_metadata`.

  Los roles personalizados se arman permiso por permiso. Los predefinidos tienen sus permisos fijos en la 0.1: no se editan, y sirven como base para armar un rol propio.
- **Qué permiso pide cada operación** (`auth::roles`):

  | Operación | Permiso |
  |---|---|
  | Crear, editar y borrar roles personalizados | `roles.manage` |
  | Dar y quitar roles | `users.manage` |
  | Desactivar y volver a activar cuentas | `users.manage` |

  Así, el rol "administrador" puede dar roles, pero no diseñarlos.
- **Reglas:**
  - cada operación del núcleo recibe a quien la hace y comprueba el permiso en el servidor; el panel solo esconde menús;
  - nadie da un permiso que no tiene: los permisos de un rol que se crea o se da deben estar entre los de quien lo hace;
  - editar, quitar o borrar un rol exige también tener todos sus permisos, para que nadie le quite poderes a alguien que tiene más;
  - solo un super admin da el rol de super admin o modifica a otro super admin;
  - nunca se puede quitar el rol ni desactivar al último super admin activo;
  - las operaciones sobre roles y cuentas toman un candado de PostgreSQL propio (`pg_advisory_xact_lock` con un espacio distinto del de los inicios de sesión), así que dos cambios simultáneos no pueden dejar el sistema sin super admin;
  - desactivar una cuenta cierra todas sus sesiones y borra sus tokens del segundo paso en la misma transacción;
  - un rol en uso no se puede borrar, y los lectores no reciben roles;
  - un permiso desconocido en la base (por ejemplo, de una versión más nueva) no da nada;
  - si la comprobación falla (por ejemplo, porque la base no responde), se niega;
  - cada negación queda en la auditoría como `authz.denied`, con la operación, el permiso y el motivo (`missing_permission`, `grants_more` o `super_admin_only`).
- **Por campo:** el hash de la contraseña y la semilla TOTP nunca salen del núcleo. Datos, correo, roles y estado de una cuenta se cambian con funciones separadas, cada una con su permiso.

### Tablas

| Migración | Tablas |
|---|---|
| `0002_accounts.sql` | `users` (id UUID con `gen_random_uuid()`, `kind` staff o reader, `display_name`, `status` active o disabled, `password_hash`, `password_changed_at`, `mfa_required_since`, fechas). `user_emails` (correo único sin distinguir mayúsculas, con índice sobre `lower(email)`; `is_primary`, `verified_at`). `user_identities` (`provider` y `subject` con clave única, sin uso hasta la 0.2) |
| `0003_two_factor.sql` | `user_totp` (`user_id`, semilla cifrada, nonce, `key_id`, `confirmed_at`, `last_used_step`). `user_recovery_codes` (`code_hash`, `used_at`) |
| `0004_roles.sql` | `roles` (`key` única, `name`, `is_builtin`). `role_permissions` (`role_id`, `permission`). `role_assignments` (`user_id`, `role_id`, `assigned_by`, `assigned_at`). Siembra los cinco roles predefinidos |
| `0005_sessions.sql` | `sessions` (`token_hash` único, `user_id`, `created_at`, `authenticated_at`, `last_seen_at`, `expires_at`, `mfa`, `ip`, `user_agent` recortado a 256 caracteres, `revoked_at`, `revoke_reason`). `login_attempts` (`occurred_at`, `email_hash` con HMAC-SHA256, `user_id`, `ip`, `success`, `factor`, `reason`, con índices por correo y por IP). Disparador en `audit_log` que rechaza UPDATE y DELETE |
| `0006_login_challenges.sql` | `login_challenges` (`token_hash` de 32 bytes como clave, `user_id`, `network` como `cidr`, vacío si no hubo IP, `created_at`, `expires_at`, `failures` de 0 a 4) |
| `0007_recovery_code_slots.sql` | Columna `slot` (0 a 9) en `user_recovery_codes`, única por cuenta |

### Inventario criptográfico

| Uso | Algoritmo | Clave o sal | Dónde vive |
|---|---|---|---|
| Contraseñas | Argon2id, m = 46 MiB, t = 1, p = 1 | Sal aleatoria de 128 bits por hash | `users.password_hash` (PHC) |
| Códigos de respaldo | Argon2id, mismos parámetros | Sal de 128 bits por código | `user_recovery_codes.code_hash` |
| Semillas TOTP | AES-256-GCM, nonce de 96 bits, id de la cuenta como dato asociado | Clave de 256 bits | Clave en `ateneo.toml`; texto cifrado en `user_totp` |
| Códigos TOTP | HMAC-SHA-1 (RFC 6238); "legado", justificado arriba | Semilla de 160 bits | Se calcula al verificar |
| Tokens de sesión | SHA-256 del token de 256 bits (de `getrandom`) | — | `sessions.token_hash` |
| Tokens del segundo paso | SHA-256 del token de 256 bits (de `getrandom`) | — | `login_challenges.token_hash` |
| Correos en `login_attempts` | HMAC-SHA256 del correo en minúsculas | Clave de 256 bits derivada de la de `[encryption]` con HMAC-SHA256 y la etiqueta `ateneo/login-email/v1` | Se calcula al registrar el intento; el resultado queda en `login_attempts.email_hash` |
| Aleatoriedad | Generador del sistema operativo (CSPRNG) | — | — |

No se usa MD5 para nada, y no se derivan claves de contraseñas.

### Registro

- **Dónde queda:** solo en la base (`audit_log` y `login_attempts`), con fechas en UTC (`timestamptz`). Nada se envía afuera.
  - `audit_log` se conserva mientras exista la instalación.
  - `login_attempts` y las sesiones cerradas o vencidas se borran a los 90 días, porque guardan la IP.
  - Los lee quien tiene `audit.view` (paso 7).
- **Eventos:**
  - `auth.login.success`, con el factor, la sesión y si fue para volver a autenticarse;
  - `auth.logout` y `auth.session.closed_oldest`;
  - `auth.throttled` una sola vez cuando empieza una espera: el 5.º fallo de una racha, el 20.º de una cuenta en la hora o el 30.º de una IP en los 15 minutos. Las de racha y de cuenta solo se anotan si la cuenta existe, para que inventar correos no llene `audit_log`;
  - los fallos no van a `audit_log`: quedan en `login_attempts`, que se borra a los 90 días;
  - `auth.2fa.enable`, `auth.2fa.disable` (con el factor que lo confirmó), `auth.recovery_code.used` (con la letra y cuántos quedan) y `auth.recovery_codes.regenerate`;
  - `auth.password.change`;
  - `admin.create` y `admin.reset`;
  - `user.create`, `user.disable` y `user.enable`;
  - `role.create`, `role.update` (con los permisos agregados y quitados), `role.delete`, `role.assign` y `role.unassign`;
  - `authz.denied`.
- **Nunca se guardan** contraseñas, códigos, semillas ni tokens. En `login_attempts` el correo se guarda como HMAC-SHA256 con la clave de la instalación, nunca en claro. Los nombres con caracteres de control se rechazan al crearlos, y la consola escapa lo que muestra.
- **Sin cambios:** un disparador rechaza UPDATE y DELETE en `audit_log`. Límite: el dueño de la base puede quitar el disparador; eso se anota en `docs/asvs-0.1.md`.
- **Pendiente para S5 (16.4.3):** enviar los registros a un sistema aparte. En la 0.1 quedan en la base y en la salida estándar, que Docker o journald pueden reenviar si quien administra el servidor lo configura.

### Controles ASVS 5.0.0

Los textos salen de github.com/OWASP/ASVS, etiqueta `v5.0.0`, carpeta `5.0/en`. Aquí van todos los controles de nivel 1 y 2 de V6, V7, V8, V11 y V16.

Estados:
- **Cumple:** queda hecho en este paso.
- **Cumple (P7):** el núcleo lo deja listo en este paso y la pantalla llega en el paso 7, donde se vuelve a marcar.
- **Excepción:** cumple con una excepción documentada.
- **Paso 7:** todavía no se cumple; llega con el servidor.
- **No aplica**, o **Pendiente S5**.

| N.º | Nv | Estado | Cómo |
|---|---|---|---|
| 6.1.1 | 1 | Cumple | "Inicio de sesión e intentos fallidos" |
| 6.1.2 | 2 | Cumple | Palabras del contexto en "Contraseñas" |
| 6.1.3 | 2 | Cumple | Una sola forma de entrar en la 0.1, documentada |
| 6.2.1 | 1 | Cumple | 15 caracteres como mínimo |
| 6.2.2 | 1 | Cumple (P7) | `auth::change_password` |
| 6.2.3 | 1 | Cumple (P7) | `change_password` pide la actual y la nueva |
| 6.2.4 | 1 | Cumple | Lista de 10 898 contraseñas de 15 o más caracteres |
| 6.2.5 | 1 | Cumple | Sin reglas de composición |
| 6.2.6 | 1 | Cumple (P7) | Campo `type=password`; en la consola, nunca se muestra |
| 6.2.7 | 1 | Cumple (P7) | La consola acepta texto pegado; el formulario, en el paso 7 |
| 6.2.8 | 1 | Cumple | Sin recortar ni normalizar |
| 6.2.9 | 2 | Cumple | Hasta 256 caracteres |
| 6.2.10 | 2 | Cumple | Sin caducidad |
| 6.2.11 | 2 | Cumple | Revisión de palabras del contexto |
| 6.2.12 | 2 | Cumple | La lista sale de filtraciones reales |
| 6.3.1 | 1 | Cumple | Racha por cuenta e IP, límite por cuenta desde cualquier IP y por IP, con lugares conocidos |
| 6.3.2 | 1 | Cumple | Sin cuentas por defecto |
| 6.3.3 | 2 | Excepción | "Verificación en dos pasos obligatoria" |
| 6.3.4 | 2 | Cumple | Solo `auth::login` crea sesiones; una prueba lo revisa |
| 6.4.1 | 1 | No aplica | No se generan contraseñas iniciales; las invitaciones del paso 7 se revisan ahí |
| 6.4.2 | 1 | Cumple | Sin pistas ni preguntas secretas |
| 6.4.3 | 2 | Excepción | No hay recuperación por correo. `admin reset` quita la verificación en dos pasos a propósito, porque exige acceso de administrador al servidor, que prueba más que el segundo factor |
| 6.4.4 | 2 | Cumple | Recuperación con códigos de respaldo, o un super admin o la consola, que exigen más que la activación |
| 6.5.1 | 2 | Cumple | `last_used_step` y códigos de respaldo marcados como usados |
| 6.5.2 | 2 | Cumple | Códigos de respaldo con Argon2id y sal de 128 bits |
| 6.5.3 | 2 | Cumple | Generador del sistema operativo |
| 6.5.4 | 2 | Cumple | 8 dígitos, unos 26,6 bits |
| 6.5.5 | 2 | Cumple | Intervalos de 30 segundos |
| 6.6.1–6.6.3 | 2 | No aplica | Sin SMS, correo ni códigos fuera de banda |
| 6.8.1 | 2 | No aplica | Sin proveedores externos en la 0.1; `user_identities` nace con clave única `(provider, subject)` |
| 6.8.2–6.8.4 | 2 | No aplica | Sin proveedores externos en la 0.1 |
| 7.1.1 | 2 | Cumple | 30 minutos sin uso (15 con permisos sensibles) y 12 horas, comparados con NIST SP 800-63B-4 (AAL3) y OWASP |
| 7.1.2 | 2 | Cumple | 5 sesiones; se cierra la más antigua |
| 7.1.3 | 2 | No aplica | Sin sesiones federadas en la 0.1 |
| 7.2.1 | 1 | Cumple | Comprobación en `sessions` |
| 7.2.2 | 1 | Cumple | Tokens de referencia nuevos en cada sesión |
| 7.2.3 | 1 | Cumple | 256 bits |
| 7.2.4 | 1 | Cumple | Token nuevo al entrar y al volver a autenticarse |
| 7.3.1 | 2 | Cumple | 30 minutos sin uso; 15 para las cuentas con permisos sensibles desde el commit 6b |
| 7.3.2 | 2 | Cumple | 12 horas como máximo |
| 7.4.1 | 1 | Cumple | `revoked_at` |
| 7.4.2 | 1 | Cumple | Desactivar cierra todas las sesiones |
| 7.4.3 | 2 | Cumple (P7) | Opción de cerrar las demás sesiones |
| 7.4.4 | 2 | Cumple (P7) | Botón de salir en cada página |
| 7.4.5 | 2 | Cumple (P7) | Cerrar las sesiones de una persona o de todas |
| 7.5.1 | 2 | Cumple (P7) | Contraseña escrita hace 5 minutos o menos |
| 7.5.2 | 2 | Cumple (P7) | Ver y cerrar las propias sesiones |
| 7.6.1 | 2 | No aplica | Sin proveedores externos en la 0.1 |
| 7.6.2 | 2 | Cumple | Solo una acción de la persona crea una sesión |
| 8.1.1 | 1 | Cumple | Catálogo y reglas en "Roles y permisos" |
| 8.1.2 | 2 | Cumple | Reglas por campo en "Roles y permisos" |
| 8.2.1 | 1 | Cumple | Cada operación comprueba su permiso |
| 8.2.2 | 1 | Cumple | Reglas sobre a quién se modifica; para las obras, paso 6 |
| 8.2.3 | 2 | Cumple | Funciones separadas por grupo de campos |
| 8.3.1 | 1 | Cumple | Todo se comprueba en el núcleo |
| 8.4.1 | 2 | No aplica | Una instalación es una institución |
| 11.1.1 | 2 | Cumple | "Clave de cifrado" |
| 11.1.2 | 2 | Cumple | "Inventario criptográfico" |
| 11.2.1 | 2 | Cumple | RustCrypto (argon2, aes-gcm, hmac, sha1, sha2) y subtle para comparar en tiempo constante. TOTP y Base32 son código propio, pero solo arman algoritmos estándar y se prueban con los vectores de los RFC |
| 11.2.2 | 2 | Excepción | Parámetros en formato PHC y `key_id` en cada semilla; el comando para rotar la clave queda pendiente para S5 |
| 11.2.3 | 2 | Cumple | AES-256, SHA-256, tokens de 256 bits y semillas de 160 bits |
| 11.3.1 | 1 | Cumple | Solo GCM |
| 11.3.2 | 1 | Cumple | AES-256-GCM |
| 11.3.3 | 2 | Cumple | GCM, con el id de la cuenta como dato asociado |
| 11.4.1 | 2 | Excepción | SHA-256; HMAC-SHA-1 solo en TOTP, como "legado" justificado |
| 11.4.2 | 2 | Cumple | Argon2id con los parámetros del Apéndice C |
| 11.4.3 | 2 | Cumple | SHA-256 para los tokens |
| 11.4.4 | 2 | No aplica | No se derivan claves de contraseñas |
| 11.5.1 | 2 | Cumple | 256 bits del sistema operativo; los UUID son solo identificadores |
| 11.6.1 | 2 | No aplica | Sin criptografía de clave pública en este paso |
| 16.1.1 | 2 | Cumple | "Registro" |
| 16.2.1 | 2 | Cumple | Fecha, IP, actor, acción, objetivo y detalles |
| 16.2.2 | 2 | Cumple | `timestamptz` en UTC |
| 16.2.3 | 2 | Cumple | Solo la base |
| 16.2.4 | 2 | Cumple | Columnas fijas y detalles en JSON |
| 16.2.5 | 2 | Cumple | Sin secretos; los correos de `login_attempts` como HMAC-SHA256 con una clave de la instalación, para que una copia de la base no revele quién intentó entrar |
| 16.3.1 | 2 | Cumple | Cada intento en `login_attempts`, con el motivo y el factor; de cada espera, el primer rechazo. En `audit_log`, los aciertos y el comienzo de cada espera |
| 16.3.2 | 2 | Cumple | `authz.denied` |
| 16.3.3 | 2 | Cumple | `auth.throttled` |
| 16.3.4 | 2 | Paso 7 | Si la base falla al entrar, no se crea la sesión; si falla al comprobar un permiso, se niega (`a_closed_database_denies`, en `roles.rs`). El error no se anota todavía (ver "registro de errores" en "Cola") |
| 16.4.1 | 2 | Cumple | Consultas con parámetros, nombres sin caracteres de control y salida escapada |
| 16.4.2 | 2 | Excepción | Disparador "solo agregar"; el dueño de la base puede quitarlo |
| 16.4.3 | 2 | Pendiente S5 | Envío a un sistema aparte |
| 16.5.1 | 2 | Cumple | Mensaje único y tiempo parejo, también para cuentas sin contraseña |
| 16.5.2 | 2 | Cumple | Sin base no entra nadie |
| 16.5.3 | 2 | Cumple | Si un permiso no se puede comprobar, se niega |

### Dependencias

Revisadas el 5 de diciembre de 2026 (ver "Revisión de dependencias"):
- **Nuevas:** argon2, aes-gcm, hmac, sha1, sha2 y subtle; desde el commit 4 también getrandom y base64ct, que ya estaban en `Cargo.lock`. subtle se adelanta al commit 4, para comparar el hash del token. En el commit 5 entra zeroize, que ya estaba en `Cargo.lock`, para borrar los secretos de la memoria.
- **Funciones nuevas de sqlx:** `uuid` y `time`.
- **Descartadas:** rand, porque getrandom ya da la semilla, los nonces, los tokens y los códigos; y totp-rs, que se usa solo como referencia, porque el TOTP es propio.

### Pruebas

- **Contraseñas:**
  - 14 caracteres se rechazan; 15, 64 y 256 se aceptan; 257 se rechazan;
  - "ñ" y los emojis cuentan como un carácter;
  - no se normaliza nada;
  - una contraseña de la lista se rechaza aunque cambien las mayúsculas, y también una que tenga "ateneo", el dominio, el nombre o la parte del correo;
  - una sigla de 3 letras (por ejemplo, "UCE") se rechaza; las de 1 o 2 letras no cuentan;
  - la lista tiene 10 898 contraseñas, todas en minúsculas, sin repetidas y de 15 a 256 caracteres ASCII;
  - se acepta cualquier composición.
- **Argon2id:** el hash empieza con `$argon2id$v=19$m=47104,t=1,p=1`; se vuelve a calcular si cambian los parámetros; un correo inexistente y una cuenta sin contraseña dan el mismo error que una contraseña mala, y también pasan por Argon2id.
- **Correo en `login_attempts`:** mide 32 bytes; el mismo correo con otras mayúsculas da el mismo valor; con otra clave da otro valor; no coincide con el SHA-256 simple del correo.
- **TOTP:**
  - los 10 vectores de HOTP de RFC 4226, apéndice D (6 dígitos), con el valor truncado y el código;
  - los 6 vectores de RFC 6238, apéndice B, en SHA-1 con 8 dígitos, y también en SHA-256, para probar que la función recibe el algoritmo y los dígitos aunque Ateneo use SHA-1 y 6;
  - un código no sirve dos veces, tampoco el que se usó para activarla;
  - funciona el margen de un intervalo y falla con dos;
  - Base32 da los vectores de RFC 4648;
  - la semilla tiene 160 bits y el enlace `otpauth://` tiene el formato esperado.
- **Cifrado:** ida y vuelta, un byte cambiado da error, una semilla movida a otra cuenta da error, otra clave da error, y una clave perdida da el aviso en `status`.
- **Códigos de respaldo:** 10 con el formato `L-0000-0000` y las letras de la A a la J, guardados con Argon2id, de un solo uso, y generar otros anula los anteriores. Cada intento calcula exactamente un Argon2id con el código correcto, con la letra equivocada, con la letra de uno usado, con la de una fila que no existe y con un número equivocado.
- **Segundo paso:**
  - el token vence a los 5 minutos, solo vale desde su red (sin IP, solo sin IP) y se borra al entrar;
  - el quinto fallo borra el token, y 10 códigos equivocados en paralelo no pasan y lo dejan borrado;
  - el mismo código TOTP o de respaldo en dos peticiones simultáneas abre una sola sesión;
  - una cuenta desactivada o sin TOTP invalida el token, y la purga borra los vencidos.
- **Cambios en la verificación:** sin contraseña reciente responden que hay que volver a autenticarse y no cambian nada; desactivar sin un código válido falla y cuenta como intento; ningún secreto aparece en `audit_log`.
- **Secretos en `Debug`:** la clave, las semillas, los códigos, los tokens y las contraseñas muestran `[REDACTED]`.
- **Verificación obligatoria** (`tests/mfa_required.rs`):
  - dar un rol con `users.manage` o el de super admin pone `mfa_required_since`, y un rol sin permisos sensibles no;
  - agregar `users.manage` a un rol la pone a todos los que lo tienen, y un segundo rol sensible no la reinicia;
  - durante la gracia se entra, con 7 días restantes el primer día y 1 el último;
  - a los 7 días, comprobar permisos y cambiar roles responden `TwoFactorRequired`, queda `two_factor_required` en la auditoría y salir funciona;
  - `begin` sin `confirm` no desbloquea, y confirmar sí;
  - desactivarla después de la gracia bloquea al instante;
  - perder el permiso (quitar el rol o cambiar sus permisos) borra la fecha, y el TOTP sigue activo;
  - una cuenta sin permisos sensibles nunca se bloquea;
  - un rol sensible dado por SQL directo, sin fecha, empieza la gracia en el primer acceso y bloquea a los 7 días de ese acceso;
  - una fecha 30 días en el futuro vuelve al momento actual, con 7 días restantes;
  - `admin reset` la vuelve a empezar (commit 8);
  - `required_accounts` da a cada cuenta su estado (activa, en gracia con sus días, vencida, y 7 días sin fecha y sin escribirla), incluye una cuenta sin correo principal y deja afuera a las que no tienen permisos sensibles y a las desactivadas; `summary` cuenta cada estado (commit 9).
- **Sesiones (con reloj simulado):**
  - en la base solo hay hashes;
  - sigue a los 29 minutos sin uso y vence a los 31, y vence a las 12 horas aunque se use;
  - con permisos sensibles (super admin, o un rol con `security.manage`), sigue a los 14 minutos sin uso y vence a los 16 (commit 6b); un rol sensible dado a mitad de la sesión aplica los 15 minutos, y una sesión nueva cierra como vencidas las sensibles sin uso;
  - salir funciona y desactivar cierra todo;
  - la sexta sesión cierra la más antigua;
  - volver a autenticarse cambia el token;
  - la opción de cerrar las demás funciona;
  - las sesiones cerradas o vencidas hace más de 90 días se borran, y las abiertas y las recientes no.
- **Intentos fallidos:**
  - desde el 5.º fallo aparece la espera y se duplica hasta 15 minutos;
  - 15 minutos y 23 horas sin fallos no reinician la racha, pero 24 horas sí;
  - entrar bien reinicia la racha, y `admin reset` borra el contador;
  - otra IP no se ve afectada, y dos IPv6 del mismo `/64` comparten la racha;
  - un correo inexistente se limita igual que uno real;
  - 20 fallos de una cuenta desde IPs distintas dan 15 minutos, y 30 de una IP con distintos correos también;
  - un lugar conocido entra aunque la cuenta esté bajo ataque; deja de serlo a los 31 días, y una contraseña buena sin el segundo paso no lo vuelve conocido;
  - insistir no alarga la espera, y 50 rechazos dejan una sola fila en `audit_log` y una en `login_attempts`;
  - 50 fallos con correos inventados no agregan nada a `audit_log`;
  - 10 intentos en paralelo no pasan el límite;
  - cada caso de fallo calcula exactamente un Argon2id.
- **Roles** (`tests/roles.rs`):
  - el catálogo coincide con el formato de la base, y los permisos sembrados están todos en el catálogo;
  - el super admin puede todo, un rol personalizado solo hace lo suyo y una cuenta sin roles no puede nada;
  - nadie da permisos que no tiene: al crear, editar y dar un rol, y tampoco quita ni borra un rol con permisos que no tiene;
  - solo un super admin da ese rol, se lo quita a otro, le da otro rol o lo desactiva;
  - al último super admin activo no se le puede quitar el rol ni desactivar, tampoco si el otro super admin está desactivado, y 10 quitas en paralelo entre dos super admins dejan exactamente uno;
  - los roles predefinidos no se editan ni se borran, y un rol en uso no se borra;
  - los nombres vacíos, con caracteres de control o de más de 100 caracteres se rechazan, y un nombre repetido sin distinguir mayúsculas también;
  - un lector no recibe roles;
  - desactivar cierra todas las sesiones;
  - con la base caída, se niega;
  - cada cambio deja su fila en la auditoría, sin el token.
- **Super admin desde la consola** (`tests/admin.rs` y `tests/install.rs`):
  - crea la cuenta activa del personal, el correo principal sin verificar, el rol sin `assigned_by`, la fecha de la gracia y `admin.create` con actor consola;
  - la primera cuenta deja `fresh`, la siguiente cuenta a los super admins activos (no a los desactivados) y una cuenta de emergencia no cambia un sitio publicado;
  - un correo repetido con otras mayúsculas no escribe nada, y dos creaciones en paralelo con el mismo correo crean una sola cuenta;
  - sin instalación no se crea nada;
  - la cuenta nueva puede entrar con `auth::login`;
  - `audit_log` no tiene la contraseña, el hash, el correo ni el nombre;
  - los nombres y correos inválidos se rechazan, y la contraseña corta, larga, común o con el nombre, el correo, el dominio o "repositorio" también;
  - `install::save` con cuenta deja `fresh` y las dos filas de auditoría, y con un correo repetido no guarda nada de la instalación;
  - el reset cambia la contraseña (la anterior ya no entra y la nueva sí), borra la semilla, los códigos y los tokens, cierra las sesiones con `reset`, borra los intentos fallidos y deja los correctos, y anota `admin.reset` sin la contraseña, el hash, el correo ni el nombre;
  - sin clave, el reset hace lo mismo pero deja los intentos fallidos, con `cleared_attempts` en `null`;
  - una cuenta con la gracia vencida vuelve a tener 7 días después del reset;
  - una cuenta desactivada, una que no es super admin y una que no existe no se restablecen ni dejan rastro en la auditoría, y la lista solo tiene super admins activos;
  - la contraseña nueva pasa por la misma política, con el nombre y el dominio como contexto.
- **Auditoría:** cada operación deja su fila; ningún secreto aparece en `details`; UPDATE y DELETE en `audit_log` fallan.
- **Consola automática** (`tests/cli/`, un módulo por comando):
  - `init` con las tres variables crea la cuenta y deja `fresh`;
  - `init` sin ninguna instala sin cuenta;
  - `init` con solo alguna da error con la lista;
  - `init` con una contraseña corta, común, con el nombre o con el dominio falla antes de conectarse y sin `ateneo.toml`;
  - el archivo con `\r\n` guarda la contraseña sin el salto de línea, y un archivo que no existe, vacío o de más de 4 KiB da error con la ruta y sin el contenido;
  - `ATENEO_ADMIN_PASSWORD` se rechaza sin mostrar su valor;
  - `init` con un correo que ya tiene cuenta no escribe `ateneo.toml`;
  - la contraseña nunca aparece en la salida;
  - `admin create` funciona con las variables, deja `admin.create` en la auditoría y cuenta a los demás super admins activos; falla antes de conectarse si una contraseña es corta, común o tiene el nombre o el dominio, y no crea nada si el correo está repetido;
  - `admin create` sin `ateneo.toml` o sin instalación remite a `ateneo init`, con variables faltantes muestra la lista, y rechaza `ATENEO_ADMIN_PASSWORD` sin mostrar su valor;
  - `ateneo admin` muestra la ayuda con `create` y `reset`;
  - `admin reset` sin `--yes` falla antes de conectarse, y con `--yes` cambia la contraseña, quita la verificación y cierra las sesiones;
  - `admin reset` sin `ateneo.toml` o sin instalación remite a `ateneo init`, con variables faltantes muestra la lista, rechaza `ATENEO_ADMIN_PASSWORD` sin mostrar su valor y da error si el argumento y `ATENEO_ADMIN_EMAIL` son correos distintos;
  - una cuenta que no es super admin, una desactivada y un correo sin cuenta se rechazan sin cambiar nada, y una contraseña corta o con el nombre se rechaza sin cambiar nada;
  - con la clave en `ateneo.toml` borra los intentos fallidos; sin la clave los deja, avisa antes y después, y `ateneo.toml` queda igual, sin clave; con una clave inválida se detiene sin mostrarla;
  - en los dos casos `ateneo.toml` queda idéntico byte a byte;
  - `status` sin super admins avisa con "Ejecuta `ateneo admin create`"; con super admins los lista en orden con su estado, después las demás cuentas pendientes, el conteo "1 de 3" y el aviso de gracia vencida.
- **Consola con terminal falsa** (`tests/consola.rs`):
  - `init` y `admin create` en modo completo muestran las preguntas y nunca la contraseña; una contraseña corta y una confirmación distinta se vuelven a pedir;
  - `admin create` avisa si ya hay otro super admin, crea la cuenta solo con un sí explícito, y en modo sencillo muestra "(s/n) [n]" y no crea nada con "n";
  - `admin reset` en modo completo muestra la lista de super admins, vuelve a pedir una contraseña corta, muestra el resumen y el aviso de la clave, y con "y" restablece solo la cuenta elegida; en modo sencillo muestra "(s/n) [n]" y con "n" no cambia nada y sale con 130;
  - en modo sencillo la confirmación va con s/n y las listas con números;
  - en ASCII solo hay ASCII;
  - Ctrl+C en la contraseña da el mensaje y el código 130; en la del super admin, además, no crea tablas ni `ateneo.toml`.
  - Las pruebas que necesitan PostgreSQL llevan `with_postgres` en el nombre, y los trabajos de consola sin PostgreSQL (Windows y macOS) las saltan con `--skip with_postgres`. La prueba `postgres_tests_carry_the_mark` revisa en los dos sentidos que cada `#[sqlx::test]` lleve la marca y que solo ellas la lleven.

### Commits

1. `docs(architecture): plan step 3 authentication`, con esta sección.
2. `feat(auth): add the accounts, two-factor, roles and sessions schema`
3. `feat(auth): add the password policy and Argon2id hashing`, con la lista de SecLists y su aviso MIT.
4. `feat(auth): add sessions, login and attempt limits`, con el tipo de la clave y su derivación.
5. `feat(auth): add TOTP two-step verification and recovery codes`, con la clave de cifrado.
6. En dos commits:
   - 6a. `feat(auth): add roles, permissions and delegation`
   - 6b. `feat(auth): require two-step verification for sensitive roles`, con los 15 minutos sin uso para las cuentas con permisos sensibles.
7. En tres commits:
   - 7a. `feat(auth): add super admin creation to the core`, con `auth::admin` y la cuenta opcional en `install::save`.
   - 7b. `feat(cli): add the super admin questions in init`, con las preguntas compartidas y `ATENEO_ADMIN_PASSWORD_FILE`.
   - 7c. `feat(cli): add admin create`, con `admin::active_super_admins` en el núcleo.
8. En dos commits:
   - 8a. `feat(auth): add super admin reset to the core`, con `mfa::restart_grace`.
   - 8b. `feat(cli): add admin reset`
9. `feat(status): show super admins and two-step verification`
10. `docs(architecture): mark step 3 as done`, después del CI en verde.

## Módulos y cola (paso 4)

Plan aprobado el 27 de diciembre de 2026. Hecho el 30 de diciembre de 2026.

### Alcance del paso 4

Todavía no hay un proceso que quede corriendo (el servidor llega en el paso 7) ni módulos reales (el primero es `ateneo-mod-ai`, en el paso 12). Este paso construye `jobs/` y `module/` en `ateneo-core`, con pruebas que usan trabajadores y módulos de ejemplo. Lo único visible es la cola y los módulos en `ateneo status`.

### Cola

- **Tareas a la vez:** 2, fijo en el código. Cada una corre en su propio hilo, para que una tarea que ocupa el procesador no frene a la otra ni la renovación.
- **Conexiones:** la cola usa un grupo propio de hasta 3 conexiones a PostgreSQL, aparte de `database.max_connections`: una escucha los avisos y dos hacen lo demás. Con el valor por defecto, Ateneo abre hasta 13.
- **Intentos:** 5, con esperas de 1, 5, 30 y 120 minutos. Tomar una tarea cuenta como un intento, así que una tarea que tumba el proceso también llega a su límite. Un `panic` cuenta como fallo y no detiene a los demás trabajadores.
- **Trabajador caído:** el trabajador renueva `locked_at` cada minuto. Tras 5 minutos sin renovarlo, la revisión devuelve la tarea a la cola, o la da por fallida si ya usó todos sus intentos. Un trabajador solo cambia una tarea si `locked_by` sigue siendo suyo y el intento es el mismo; si la perdió, la deja, aunque él mismo la haya vuelto a tomar.
- **Tareas repetibles:** una tarea puede correr dos veces si el proceso se cae justo al terminar, así que cada una debe poder repetirse sin daño.
- **Cierre ordenado:** al cerrar, los trabajadores dejan de tomar tareas y esperan hasta 30 segundos a las que están en marcha. Las que no terminan se cancelan y vuelven a la cola sin gastar el intento, porque cerrar Ateneo no es un fallo de la tarea. Si una no responde a la cancelación en 5 segundos, el programa termina igual. Cada consulta de los trabajadores tiene un límite de 5 segundos, para que una base que no responde tampoco impida cerrar.
- **Tiempo de parada:** en el peor caso, el cierre tarda hasta unos 65 segundos. Quien instale Ateneo debe dar al menos 70 segundos de tiempo de parada; si no, el sistema puede cortar el programa antes de que las tareas vuelvan a la cola. Docker da 10 segundos por defecto, así que hay que subirlo; systemd da 90, que alcanza. Se configura en el paso D.
- **Tareas periódicas:** hay dos, una vez al día. `auth.purge` borra las sesiones y los intentos de inicio de sesión de más de 90 días, y los pasos de verificación (`login_challenges`) ya vencidos. `jobs.purge` borra las tareas viejas. Se programan con `unique_key`, así que nunca hay dos iguales pendientes, aunque haya varios procesos.
- **Cuándo corren:** al arrancar y en cada revisión, los trabajadores ponen en la cola la tarea periódica que falte, para 24 horas después de que terminó la última, bien o mal. Si nunca corrió, o si ya pasó más de un día, corre enseguida. Tras varios días apagado, corre una sola vez.
- **Borrado por partes:** las tareas periódicas borran de 1000 en 1000 filas, cada parte en su propia transacción. Las filas que otro proceso tiene bloqueadas se saltan y quedan para la vez siguiente. Repetir el borrado no hace daño.
- **Hora de la cola:** la del programa, siempre en UTC. PostgreSQL solo la guarda y la compara, así que su zona horaria no influye.
- **Límite de `unique_key`:** mientras una tarea con `unique_key` no termina, otra igual se descarta. Por eso, una tarea que deba repetirse si los datos cambian durante su ejecución no debe usar esa clave.
- **Conservación:** las completadas se borran a los 7 días y las fallidas a los 90, contados desde que terminaron. Las que esperan o están en marcha no se borran nunca.
- **Datos sensibles:** `payload` lleva solo identificadores, y `last_error` un código fijo, nunca el texto del error. Si una tarea devuelve algo que parece un texto, se guarda `invalid_error`. Ninguno guarda contraseñas, tokens, correos ni IP. `last_error` se conserva aunque un intento posterior termine bien.
- **Pendiente del paso 7, tareas periódicas:** hasta que haya un servidor, nadie las ejecuta. El servidor debe iniciar los trabajadores con `Workers::maintenance` y cerrarlos con `Running::stop`, y en ese mismo cambio se quita el borrado que hoy hace el inicio de sesión.
- **Pendiente del paso 7, mensajes de `panic`:** Rust escribe el mensaje de un `panic` en la salida de errores del programa. Ese mensaje no se guarda en `jobs`, pero hay que evitar que llegue a los registros con datos personales. Vale también para la revisión de salud de los módulos.
- **Pendiente del paso 7, registro de errores:** el fallo de una tarea queda en `jobs`, pero nada anota los demás errores inesperados: un fallo de la base al iniciar sesión, al comprobar un permiso o mientras trabaja la cola, y un `internal_error` o una migración que falla al activar un módulo, que solo ve quien lo pidió. El servidor debe escribirlos en su registro con códigos fijos, sin datos personales.
- **Pendiente del paso 7, salud de los módulos:** cada revisión abre un hilo por módulo, y el de una revisión trabada no se puede cortar. Cuando el servidor revise la salud de forma periódica, no debe lanzar otra revisión de un módulo mientras la anterior siga en curso; ese módulo queda como `timeout`. Así un módulo trabado no acumula hilos.

### Módulos

- **Id:** solo letras minúsculas, hasta 20. Sin guion bajo, para que `mod_<id>_` nunca se confunda con el de otro módulo. No cambia nunca: es la clave de sus tablas, su estado y sus migraciones. El registro lo lee una sola vez; que no cambie entre versiones se cuida al revisar el código, porque para Ateneo un id nuevo es otro módulo, que entra apagado.
- **Registro:** una lista fija en el binario. Se rechaza al arrancar si algo está mal, con un código fijo y el id del módulo (sin el id, si es el id lo que no vale): `invalid_id`, `duplicate_id`, `missing_text`, `invalid_settings`, `invalid_connection`, `invalid_migrations`, `missing_dependency`, `dependency_cycle`, `default_not_allowed`, `default_connects_outside` o `default_needs_disabled`. Los módulos quedan ordenados: cada uno después de los que necesita.
- **Explicación:** `info` la pide completa y en español: para qué sirve, qué datos usa o envía, qué recursos consume, qué credenciales necesita y qué pasa al desactivarlo. A dónde se conecta sale de sus conexiones, y de qué depende, de `depends_on`, para no escribirlo dos veces.
- **Conexiones externas:** cada una lleva el nombre del servicio y su destino: un servidor fijo, sin comodines, o el ajuste donde la institución lo escribe. Declararlas no impide que el código se conecte a otro lado; eso se cuida al revisar cada módulo.
- **Ajustes:** `settings_schema` es una lista fija: interruptor, número, texto, opción o secreto, cada uno con su clave, su nombre y su ayuda. Un secreto no puede tener valor por defecto ni ser el destino de una conexión. Todo lo que muestre o registre ajustes pasa por `module::visible`, que cambia los secretos por `[REDACTED]` y quita lo que no está declarado. En este paso no se guarda ningún ajuste: llega en el paso 7, con el panel, y los secretos se guardarán cifrados.
- **Salud:** cada módulo responde bien, aviso o falla, los dos últimos con un código fijo; si devuelve algo que parece un texto, se cambia por `invalid_code`. Todos se revisan a la vez, cada uno en su propio hilo, con un límite de 5 segundos para el conjunto. El que no responde queda como `timeout` y el que tiene un `panic`, como `panic`, sin afectar a los demás. Una revisión que ocupa el procesador sin parar no se puede cortar: su hilo sigue hasta que termine.
- **Encendido por defecto:** cada módulo lo declara en `info`, y solo cuenta en una instalación nueva. En una que ya existe, todo módulo que llega con una actualización entra apagado, para que actualizar nunca encienda nada, por ejemplo el OCR, que usa mucho procesador (ver `modules`). Vienen encendidos solo Estadísticas y OCR: el núcleo tiene la lista fija de los ids que pueden (`stats` y `ocr`) y rechaza cualquier otro. El registro también rechaza un módulo encendido por defecto que se conecte afuera o que dependa de uno apagado por defecto.
- **Activar:** pide `modules.manage`. Si falta activar una dependencia, no se activa y dice cuál. Si el módulo se conecta afuera, el núcleo exige la confirmación, no solo el panel. Después aplica sus migraciones; si una falla, el módulo queda apagado.
- **Desactivar:** pide `modules.manage`. Si otro módulo activo lo necesita, no se desactiva y dice cuáles lo usan. Sus tablas y datos se quedan. Las tareas en marcha terminan; las que esperan se quedan en la cola, sin gastar intentos, hasta que se vuelva a activar.
- **Dos personas a la vez:** un candado de PostgreSQL deja guardar un cambio a la vez. No se mantiene durante las migraciones, que pueden tardar minutos: al terminar, Ateneo vuelve a comprobar la sesión, el permiso y las dependencias antes de guardar. Si algo cambió, el módulo queda apagado; las tablas ya creadas se quedan y no estorban.
- **Dependencia nueva en una actualización:** si un módulo activo pasa a necesitar uno que está apagado, deja de contar como activo y espera. Al activar lo que le falta, se aplican también sus migraciones y vuelve a funcionar.
- **Errores al activar o desactivar:** `invalid_session`, `missing_permission`, `two_factor_required`, `unknown_module`, `missing_dependencies`, `needed_by`, `confirmation_required`, los de las migraciones e `internal_error`. Solo llevan ids de módulos y números de migración.
- **Sin comando de consola:** los módulos se activan desde el panel, en el paso 7. La consola queda para lo que podría dejar a todos sin acceso.
- **Pendiente del paso 7, módulos:** al arrancar, el servidor debe guardar los módulos nuevos con `Registry::store_new`, aplicar las migraciones de los activos y no ejecutar las tareas de un módulo que espera una dependencia. Hoy la cola solo deja esperando las de un módulo apagado. Si cambió la suma de una migración ya aplicada, el arranque se detiene; falta decidir qué hace con los demás errores de migración. Desde el paso D ya no las aplica al arrancar (ver "Migraciones").
- **Pendiente del paso 7, pantalla de módulos:** el interruptor de cada módulo con su explicación al lado, la confirmación antes de activar uno que se conecta afuera, y guardar los ajustes, con los secretos cifrados.
- **Pendiente antes del primer módulo que se conecte afuera:** si una actualización agrega una conexión externa a un módulo ya activo, hay que volver a pedir la confirmación. Hoy solo se guarda que se confirmó, no qué conexiones, así que también hay que guardar cuáles.
- **`modules.manage` es un permiso sensible:** activar un módulo puede abrir conexiones externas. Quien lo tenga necesita la verificación en dos pasos, con los mismos 7 días de gracia, y su sesión se cierra a los 15 minutos sin uso.

### Migraciones de los módulos

- **Cuándo:** al activar un módulo y al arrancar, solo las de los módulos activos. Las dos usan la misma función, `Registry::migrate`: `Registry::enable` ya la llama al activar, y el servidor la llamará al arrancar, en el paso 7. Desde el paso D, en lugar del servidor, la llama `ateneo update`.
- **Números:** 1, 2, 3…, sin saltos ni repetidos; si no, el registro rechaza el módulo con `invalid_migrations`. Así nunca aparece una migración nueva antes de una ya aplicada.
- **Orden:** primero las de los módulos de los que depende. Si una dependencia no está activa, no se aplica ninguna (`dependency_disabled`).
- **Revisión previa:** antes de aplicar nada, se comparan las sumas de todas las ya aplicadas. Si una cambió (`changed_migration`), o la base tiene una que este programa no conoce (`unknown_migration`, por ejemplo al volver a una versión anterior), no se aplica ninguna. Los saltos CRLF se pasan a LF antes de sumar y de ejecutar.
- **Todo o nada:** cada migración va en su transacción junto con su fila en `module_migrations`. PostgreSQL rechaza un `COMMIT` o `ROLLBACK` dentro del SQL, porque se ejecuta desde un bloque `DO`. Si una falla (`migration_failed`), las anteriores quedan aplicadas y la próxima vez se sigue desde la que falló.
- **Qué va en una migración:** solo cambios de estructura, como crear tablas, columnas o índices. Como cada migración corre dentro de una transacción y de un bloque `DO`, no puede usar comandos que PostgreSQL no permite ahí, como `CREATE INDEX CONCURRENTLY` o `VACUUM`. Llenar o recalcular muchos datos va como una tarea de la cola, no en una migración, para no chocar con el límite de 5 minutos.
- **Solo lo suyo:** un módulo puede leer las tablas centrales, pero no cambiar su estructura ni sus datos, ni los de otro módulo (`foreign_change`). Tampoco puede crear una clave foránea hacia ellas, porque agrega disparadores a la tabla central y puede impedir que se borren sus filas; si un módulo real la necesita, se decide entonces.
- **Límite de esta revisión:** protege de errores, no de un módulo malicioso, porque el SQL corre con el mismo usuario de PostgreSQL. No detecta que avance una secuencia central, ni ve los cambios de datos si el servidor tiene `track_counts` apagado. Eso se cuida al revisar el código y se acepta porque los módulos vienen dentro del programa.
- **Varios procesos:** un candado de PostgreSQL deja migrar a uno solo; los demás esperan y después encuentran todo aplicado.
- **Límites de tiempo:** 1 minuto para esperar a otro proceso y 10 segundos para una tabla ocupada (`busy`), y 5 minutos por migración (`timeout`). Si el servidor de PostgreSQL deja de responder, Ateneo corta 10 segundos después de cada límite.
- **Sin vuelta atrás:** no hay migraciones para deshacer, y desactivar un módulo no borra sus tablas ni su historial.
- **Errores:** código fijo, id del módulo y número de la migración, sin el SQL ni el texto de PostgreSQL. El servidor de PostgreSQL sí puede escribir el SQL que falla en su propio registro.

### La cola y los módulos en `ateneo status`

`Registry::overview` arma el informe en el núcleo y `ateneo status` solo lo escribe, para que el panel use el mismo en el paso 7.

- **Cola:** cuántas tareas hay listas, programadas para después, en pausa, en marcha, trabadas, terminadas y fallidas, sin contar ninguna dos veces. Dice desde cuándo espera la lista más antigua, desde cuándo no da señales la trabada más antigua y, por cada tipo de tarea, cuántas fallaron y cuándo fue la última, hasta 10 tipos. Las horas van en UTC.
- **En pausa:** las que esperan de un módulo apagado, que espera una dependencia o que ya no existe.
- **Trabadas:** en marcha y con 5 minutos o más sin renovar `locked_at`, el mismo límite con que los trabajadores las recuperan.
- **Módulos:** cada uno dice si está apagado, si espera una dependencia y cuál, o si está encendido, con su salud. Solo se revisa la salud de los que funcionan. Un id que está en `modules` y no en el programa se muestra aparte.
- **Datos personales:** el informe no lee `payload`, `unique_key` ni `last_error`. Muestra solo tipos de tarea, ids y nombres de módulos, números, horas y códigos fijos.
- **Solo lee:** `ateneo status` se conecta con `db::connect_read_only`, que pide a PostgreSQL rechazar cualquier escritura, también la de un módulo en su revisión de salud. Protege de errores, no de un módulo malicioso, que podría quitar esa opción. No guarda módulos nuevos, no aplica migraciones, no recupera tareas y no escribe en `audit_log`.
- **Límites de tiempo:** 5 segundos para conectarse, para cada consulta y para la salud de todos los módulos juntos. Un módulo que no responde queda como `timeout` y no detiene lo demás. PostgreSQL también corta la consulta a los 5 segundos, para que no siga corriendo sola.
- **Errores al leer:** `missing_table`, `timeout` o `database_error`, sin el texto de PostgreSQL, tampoco con `--verbose`. Con migraciones pendientes, una tabla que falta es normal y el informe dice que se creará al aplicarlas.
- **Código de salida:** 0 si el informe se pudo hacer, aunque tenga avisos: tareas fallidas o trabadas, un módulo con aviso o que espera una dependencia, o migraciones pendientes. 1 si algo no funciona en este momento: la base no responde, no se pudo leer la cola o los módulos, o falla un módulo encendido. Una tarea fallida se conserva 90 días; si diera error, el comando fallaría todo ese tiempo por algo que ya pasó.
- **Símbolos:** `✔`, `✖` y `·` solo en el modo completo. En ASCII, sencillo y sin terminal, `+`, `x` y `-`, en todo `ateneo status`.
- **Sin JSON:** nadie lo usa todavía, y publicar un formato obliga a mantenerlo. El panel usa el informe del núcleo, no la salida del comando.
- **Quién lo ve:** quien pueda ejecutar comandos en el servidor y leer `ateneo.toml`, que ya guarda la contraseña de la base. Por eso no pide sesión ni deja registro.
- **Pendiente del paso 7, informe:** en el panel, este informe pide el permiso "Ver estado del sistema" (`system.status.view`). `Registry::overview` no lo comprueba, porque la consola no tiene sesión: debe hacerlo el servidor antes de llamarla. Mientras no haya un servidor nadie ejecuta las tareas, así que una lista desde hace días no es un fallo y no da aviso.

### Registro de auditoría

- `module.enable` y `module.disable`, con el id del módulo y, si se conecta afuera, que se confirmó.
- `authz.denied` cuando falta `modules.manage` o la verificación en dos pasos, sin el id que se pidió.
- Un intento que no cambia nada no se registra: si ya estaba así, si falta una dependencia o la confirmación, o si falla una migración.
- Las tareas no van a `audit_log`: su resultado queda en `jobs`.

### Controles ASVS 5.0.0 del paso 4

Los textos salen de la misma fuente que los del paso 3. Aquí van todos los controles de nivel 1 y 2 de V13, y los de V8 y V16 que este paso amplía; los demás siguen como en "Controles ASVS 5.0.0". La columna "Estado" es la del cierre del paso, el 30 de diciembre de 2026, y "Cómo" dice qué prueba o archivo lo demuestra. Las pruebas están en `crates/ateneo-core/tests/`, salvo que se diga otra cosa.

Estados: los de "Controles ASVS 5.0.0" y, además, **Paso D**, para lo que llega con los paquetes.

| N.º | Nv | Estado | Cómo |
|---|---|---|---|
| 8.1.1 | 1 | Cumple | Reglas de activar y desactivar en "Módulos" |
| 8.2.1 | 1 | Cumple | Activar y desactivar comprueban `modules.manage`: `the_permission_is_checked_in_the_core` y `two_step_verification_and_a_live_session_are_required`, en `module_state.rs` |
| 8.3.1 | 1 | Cumple | El permiso, las dependencias y la confirmación se comprueban en el núcleo (`src/module/state.rs`): la primera prueba de 8.2.1, `every_missing_dependency_is_named` y `a_module_that_connects_outside_needs_a_confirmation`, en `module_state.rs` |
| 13.1.1 | 2 | Cumple | El núcleo solo se conecta a PostgreSQL. Cada módulo declara sus conexiones en `info`: `connections_say_where_they_go`, en `modules.rs` |
| 13.2.1 | 2 | Pendiente S5 | PostgreSQL pide autenticación, pero la contraseña de `ateneo.toml` es fija |
| 13.2.2 | 2 | Pendiente S5 | Explicar en el manual una cuenta de PostgreSQL propia y sin superusuario |
| 13.2.3 | 2 | Cumple | El programa no trae ninguna contraseña de la base: `init` la pide (`crates/ateneo/src/init/server.rs`) y `ateneo.example.toml` solo lleva un texto de ejemplo que hay que cambiar. `compose.dev.yml` sí trae una, pero es solo para desarrollo y escucha en `127.0.0.1` |
| 13.2.4 | 2 | Cumple | Las conexiones declaradas en `info` son la lista permitida, y hoy está vacía: el programa no trae ningún módulo (`crates/ateneo/src/modules.rs`). Se vuelve a marcar con el primer módulo que se conecte afuera |
| 13.2.5 | 2 | Paso 7 | Llega con el servidor web |
| 13.3.1 | 2 | Pendiente S5 | Los secretos están en `ateneo.toml`, fuera del código y con permisos restringidos, sin un gestor de secretos |
| 13.3.2 | 2 | Cumple | Permisos de `ateneo.toml` (paso A6): `create_new_and_replace_are_private`, en `config_file.rs`, y `replace_makes_an_inherited_file_private`, en `src/config/acl.rs`. `trait Module` (`src/module/mod.rs`) no entrega la clave de cifrado a los módulos |
| 13.4.1 | 1 | Paso D | Los paquetes no llevan `.git` |
| 13.4.2 | 2 | Paso 7 | Llega con el servidor web |
| 13.4.3 | 2 | Paso 7 | Llega con el servidor web |
| 13.4.4 | 2 | Paso 7 | Llega con el servidor web |
| 13.4.5 | 2 | Paso 7 | `/health` sin detalles, en "Quién lo ve" |
| 16.1.1 | 2 | Cumple | "Registro de auditoría" y, en "Cola", "Conservación" |
| 16.2.5 | 2 | Cumple | `last_error` solo guarda códigos fijos: `errors_and_panics_are_saved_and_the_workers_continue`, en `workers.rs`. El informe no muestra `payload` ni `last_error`: `the_payload_and_the_last_error_are_never_reported`, en `overview.rs`. Que `payload` lleve solo identificadores se cuida al revisar cada tarea; las dos que hay no llevan datos |
| 16.3.2 | 2 | Cumple | `authz.denied`: las dos pruebas de 8.2.1 |
| 16.3.3 | 2 | Cumple | `module.enable` y `module.disable`: `enabling_creates_the_tables_and_is_audited` y `disabling_keeps_the_data_and_names_who_needs_it`, en `module_state.rs` |
| 16.3.4 | 2 | Paso 7 | Cada fallo de una tarea ya queda en `jobs`, también un `panic`: `errors_and_panics_are_saved_and_the_workers_continue`, en `workers.rs`. Los demás errores inesperados no se anotan todavía (ver "registro de errores" en "Cola") |
| 16.5.2 | 2 | Cumple | Si la base se corta, los trabajadores esperan y vuelven a conectarse: `the_workers_reconnect_after_losing_the_database`, `the_workers_listen_again_after_a_long_outage` y `a_result_is_saved_when_the_database_returns`, en `workers.rs` |
| 16.5.3 | 2 | Cumple | Si falla una migración o la comprobación del permiso, el módulo no se activa: `a_failed_migration_leaves_the_module_off`, `everything_is_checked_again_after_the_migrations` y `refusals_only_show_fixed_codes`, en `module_state.rs` |

### Dependencias del paso 4

Ninguna nueva, y ninguna función nueva de las que ya hay:

- `PgListener` de sqlx, para `LISTEN`;
- `JoinSet`, `Notify`, `oneshot` y `watch` de tokio, para los trabajadores y el cierre;
- `sha2`, para el `checksum` de las migraciones;
- `Pin<Box<dyn Future>>` de la biblioteca estándar, para las funciones async de `trait Module`.

tracing queda para el paso 7, cuando haya un proceso que escriba registros.

### Commits del paso 4

1. `docs(architecture): plan step 4 modules and jobs`, con esta sección.
2. `feat(auth): make modules.manage a sensitive permission`
3. `feat(jobs): add the job queue`
4. `feat(jobs): add the workers`
5. `feat(jobs): add the periodic tasks`
6. `feat(module): add the module trait and registry`
7. `feat(module): run the migrations of each module`
8. `feat(module): enable and disable modules`
9. `feat(status): report the queue and the modules`
10. `docs(architecture): mark step 4 as done`, con el CI de los anteriores en verde.

Entre el 9 y el 10 van dos arreglos en commits propios:

- `test(module): close the connections of the frozen server test`, para una prueba del commit 7 que pasaba, pero dejaba abierta una conexión y su base temporal sin borrar;
- `fix(config): remove the default password from the example file`, para cumplir el control 13.2.3.

## Archivos y texto (paso 5)

Plan aprobado el 30 de diciembre de 2026.

### Alcance del paso 5

Este paso guarda los archivos de cada obra en OCFL, rechaza lo que no es un PDF o es muy grande, saca el texto de cada página y revisa que nada se dañe ni se pierda. Lo visible es `ateneo verify` y los archivos en `ateneo status`. Las obras y los permisos llegan en el paso 6, y la subida, la descarga y el servidor que ejecuta la cola, en el 7.

### Reglas de diseño

- **OCFL en su propio módulo:** no depende de la base de datos, de la cola ni de nada más de Ateneo, para poder sacarlo algún día como un crate aparte. Las sumas, los inventarios y la escritura de versiones solo reciben rutas y datos. Lo que une los objetos con la base va en otra capa, `storage`.
- **PDF detrás de una interfaz propia:** todo lo que lee un PDF pasa por una interfaz pequeña de Ateneo, dentro del módulo `text`: comprobar que es un PDF, contar páginas, detectar contraseña y contenido activo, y sacar el texto. `pdf-extract`, y `lopdf`, que viene con él, quedan detrás de ella y no se usan en ningún otro lugar. Ni sus tipos ni sus errores salen de ahí, para poder cambiarlos por una librería propia sin tocar el resto.
- **Lectura de PDF siempre en otro proceso,** porque un PDF malicioso puede detener el programa que lo lee.

### Cómo se guardan

- **Norma:** OCFL 1.1, con SHA-512 y la extensión `0004-hashed-n-tuple-storage-layout` con sus valores por defecto. El código es propio, con `serde_json` y `sha2`; rocfl queda solo como referencia, porque no publica versiones desde 2022.
- **Un objeto por obra,** con id `urn:uuid:<id>`, que no lleva el dominio. En el paso 6, `items.id` es ese mismo id.
- **Ruta:** `objetos/abc/def/012/<64 caracteres>/v1/content/<32 caracteres>.pdf`, unos 135 caracteres como máximo dentro de la carpeta de datos.
- **Nombres:** los pone Ateneo. El original se guarda solo en la base y nunca forma parte de una ruta.
- **Quitar un archivo** crea una versión nueva, y el anterior sigue en el historial.
- **Permisos:** la carpeta de datos es solo de la cuenta de Ateneo, con las mismas reglas de "Permisos de `ateneo.toml`". Está fuera de cualquier carpeta que se publique.
- **Carpeta de datos:** `objetos/` es la raíz OCFL, con `0=ocfl_1.1`, `ocfl_layout.json` y la configuración de la extensión 0004. `temporal/` y `escritura.lock` van al lado, porque la norma no admite otras carpetas dentro de la raíz (sección 4.1).
- **Crear la carpeta:** Ateneo la crea solo si no existe o está vacía, como un volumen nuevo de Docker, y la base no tiene objetos. Si los tiene, es un error crítico: puede faltar montar el disco. Si tiene contenido ajeno, no se toca. Los permisos se ponen solo en lo que crea Ateneo.

### Inventarios

Ateneo escribe OCFL 1.1 válido, pero solo lee lo que él mismo escribe. Un objeto válido de otro programa puede ser rechazado; si algún día se importan, habrá que ampliar la lectura.

- **Nombres:** 32 caracteres hexadecimales al azar, un punto y una extensión de 1 a 10 caracteres, solo minúsculas sin tilde ni eñe (`a` a `z`) y números. La ruta de contenido es `vN/content/<nombre>`, y la ruta lógica es ese mismo nombre.
- **Nunca el nombre original:** tampoco en la ruta lógica. El original va solo en la base.
- **`message`:** siempre uno de estos textos, según el cambio: `Create the object`, `Add files`, `Remove files` o `Add and remove files`. Nunca lleva títulos ni datos de la obra, porque el inventario es permanente.
- **`user`:** siempre `Ateneo` y la dirección del proyecto, nunca una persona. Quién hizo el cambio queda en la base.
- **Lo que se acepta al leer nunca se quita:** una versión nueva de Ateneo puede agregar direcciones de `user` o textos de `message`, pero sigue aceptando todos los anteriores. Si no, los inventarios ya guardados quedarían ilegibles. Al escribir se usa siempre la dirección actual.
- **Un archivo quitado no vuelve:** cada versión solo tiene archivos de la anterior o agregados en ella. Si se sube otra vez el mismo contenido, se guarda con otro nombre.
- **`created`:** en UTC y con segundos, como `2026-12-31T14:13:20Z`.
- **Se rechaza,** aunque la norma lo admita: `sha256`, sumas en mayúscula, versiones como `v0001`, otro `contentDirectory` y `fixity`, que Ateneo no comprueba. También las claves desconocidas, que la norma prohíbe, y las repetidas.
- **Límites:** 4 MiB por inventario, 1 KiB por archivo `.sha512`, y 1000 versiones y 1000 archivos por objeto, contando el historial. Son los mismos al leer y al escribir.
- **Orden al leer:** tamaño, suma, JSON y reglas. Los errores son códigos fijos, sin rutas ni datos.
- **Pendiente antes de cambiar la dirección del proyecto:** antes de agregar otra a `KNOWN_ADDRESSES`, guardar la dirección de cada versión, para conservarla al reescribir el inventario. Hoy todas las versiones se escriben con la actual, y la norma recomienda no cambiar la de las anteriores (sección 3.7, aviso W011).

### Cómo se escribe sin dejar nada a medias

1. El archivo llega por partes a `temporal/`, contando los bytes y calculando la suma. Si pasa del límite, se corta y se borra.
2. Se comprueba que sea un PDF.
3. Se bloquea la fila del objeto en la base y después se toma `escritura.lock`. Recién entonces se leen los archivos vigentes según la base.
4. Si la escritura anterior quedó a medias, se termina.
5. La versión se arma completa en `temporal/`, que debe estar en el mismo disco que `objetos/`, y se fuerza su escritura. Su número y su inventario solo son seguros con los dos bloqueos.
6. La versión se mueve a su lugar con un solo cambio de nombre. La primera vez se mueve el objeto entero, con las carpetas que le falten, para no dejar ninguna vacía.
7. Si la obra ya tenía archivos, se reemplaza después el inventario principal.
8. Se vuelve a leer lo escrito y se compara la suma. La base se confirma al final.

- **`escritura.lock`:** si se corta la conexión con la base o se cancela la petición, PostgreSQL suelta la fila, pero el disco puede seguir trabajando. Este bloqueo evita que otro escritor entre antes. Es uno para todo el almacén, se espera hasta 30 segundos y el sistema lo suelta si el proceso muere.
- **El estado actual es el de la base:** la versión nueva conserva solo los archivos que la base tiene como vigentes. Lo que dejó una subida que no se confirmó, en una o en varias versiones seguidas, sale del estado. Si no, al reconstruir o exportar sin la base aparecería un archivo que nunca se aceptó. Sigue en el historial y no se borra.
- **Archivo quitado en el disco, pero no en la base:** quitarlo otra vez no crea otra versión; se guarda aquella en que salió. Mientras tanto no se puede agregar nada a esa obra (`removed_file`), porque un archivo quitado no vuelve.
- **Disco atrasado respecto de la base, u objeto dañado:** no se escribe nada. Solo se termina una escritura si el inventario principal es idéntico al de una versión anterior y el contenido nuevo tiene sus sumas correctas.
- **Forzar la escritura en Windows:** archivos y carpetas, con `FlushFileBuffers`. Microsoft no garantiza la secuencia completa ante un corte de luz, así que un cambio perdido se detecta en la escritura siguiente.
- **Enlaces:** nunca se siguen enlaces simbólicos ni junctions dentro de la carpeta de datos. La propia carpeta sí puede ser un enlace.
- **Archivo ocupado en Windows:** el antivirus puede tenerlo abierto. Se reintenta con espera creciente, hasta 10 segundos en total al recibir el contenido y otros 10 al escribir la versión, y después se da un error claro.
- **Corte antes del punto 6:** queda basura en `temporal/`, que se borra a las 24 horas.
- **Corte entre el 6 y el 7:** la versión ya está completa, y la siguiente escritura termina el inventario.
- **Corte antes de confirmar la base:** queda un archivo sobrante. Se avisa y nunca se borra solo, porque puede ser válido si se restauró una base más antigua.

### Qué se acepta

- **Tipo:** solo PDF en la 0.1.
- **Tamaño:** 200 MB por defecto, ajustable de 1 a 1024 MB. También se rechaza si dejaría menos de 1 GB libre en el disco.
- **Tipo real:** extensión `.pdf`, firma `%PDF-` al principio, y que se pueda abrir y tenga páginas. Lo comprueba el proceso aparte, con los mismos límites que el texto, de a un archivo a la vez.
- **Se rechaza** si no se puede comprobar que es un PDF, o si pide contraseña para abrirse. Si solo restringe imprimir o copiar, se acepta.
- **Contenido activo** (JavaScript, abrir programas o archivos adjuntos): se acepta y queda marcado para quien revisa.
- **Que falle el texto no rechaza el archivo** (ver "Texto de cada página").

### Texto de cada página

- **Tarea `text.extract`,** una a la vez: la cola no toma otra mientras haya una en marcha, para servidores pequeños.
- **Proceso aparte:** el mismo programa, sin la contraseña de la base ni otras variables de entorno. Recibe solo rutas internas. Escribe el resultado en un archivo de `temporal/`, no en su salida, porque `pdf-extract` puede escribir ahí sus propios mensajes.
- **Límites:** 2 minutos, 10 000 páginas, 1 MB de texto por página y 50 MB en total.
- **Memoria:** 1 GB por defecto. Se cambia en `ateneo.toml` con `text.memory_mb`, de 256 a 8192, con `ateneo config set` o con `ATENEO_TEXT_MEMORY_MB`. En Linux se aplica con `RLIMIT_AS` y en Windows con un Job Object. En macOS no hay un límite de memoria confiable: solo protege el tiempo.
- **Un solo hilo:** el proceso lector no inicia tokio ni otros hilos, porque en Linux el límite cuenta también la memoria que cada hilo reserva sin usarla. El commit 5 prueba que arranque con 256 MB; si no arranca, se sube el mínimo.
- **Página por página:** se usa `output_doc_page`, porque la función normal de `pdf-extract` se detiene sin avisar en la primera página que falla. Si una página falla, también con un `panic`, se cuenta y se sigue con las demás.
- **Estado de cada archivo,** en `text_status`:
  - `pending`: espera su turno;
  - `done`: se leyó; `failed_pages` dice cuántas páginas fallaron;
  - `empty`: ninguna página tiene texto, probablemente porque es un escaneo;
  - `failed`: no se pudo leer. El archivo queda aceptado, sin texto y con un código fijo en `text_error`.
- **Códigos:** `memory_limit`, `time_limit`, `text_limit`, `page_limit`, `reader_crashed` y `unreadable_pages`, cuando fallan todas las páginas. Estos fallos no se reintentan, porque darían lo mismo. Solo se reintentan los de la base o el disco.
- **Limpieza antes de guardar:** el código cambia `\r\n` y `\r` por `\n`, y quita NUL y los demás caracteres de control, salvo la tabulación y el salto de línea. La base rechaza lo que no esté limpio.
- **Todo o nada:** las páginas se guardan en una sola transacción. Repetir la tarea reemplaza el texto anterior.

### Por qué `pdf-extract`

El 30 de diciembre de 2026 se midieron `lopdf` 0.48 y `pdf-extract` 0.12.1 con 10 PDF públicos, 5 de ellos sobre Ecuador o de allí, y `pdftotext` 4.06 como referencia:

| Promedio | `lopdf` | `pdf-extract` |
|---|---|---|
| Palabras encontradas | 97,0 % | 98,9 % |
| Palabras correctas | 96,3 % | 99,2 % |
| Parejas de palabras en orden | 93,7 % | 96,8 % |

- **La diferencia que decide:** `lopdf` parte palabras comunes, como "r esiduos", y el buscador no las encontraría. `pdf-extract` pega palabras en algunas tablas.
- **Memoria:** un PDF con un millón de objetos pidió 811 MB, y uno de 200 MB de imágenes, 401 MB. Por eso el límite no baja de 1 GB por defecto.
- **Lo que falta en `pdf-extract`:** no limita la descompresión y puede detenerse con un PDF dañado. Su proyecto tiene abierto un caso real de 8 MB que pide 2,3 GB (issue 167). Lo contienen los límites del proceso aparte.
- **Pendiente antes de publicar la 0.1, lector de PDF:** `pdf-extract` 0.12.1 depende de `lopdf` 0.42, que incluye `ttf-parser`, sin mantenimiento (RUSTSEC-2026-0192). No es una vulnerabilidad, y `lopdf` solo la usa para agregar fuentes a un PDF, algo que Ateneo no hace. El commit que agrega `pdf-extract` lleva la excepción en `deny.toml`, solo para ese aviso y con su motivo; `unmaintained = "all"` no se cambia. El cargo-deny del fuzz necesita la misma excepción, porque `fuzz/` depende de `ateneo-core` y así también compila `pdf-extract`, aunque ningún objetivo lo use. Los dos trabajos leen el mismo `deny.toml`, así que se escribe una sola vez. Se quita con la primera versión que use un `lopdf` más nuevo. Si en S5 no existe, se decide entre mantener la excepción o armar el texto con código propio sobre `lopdf`.

### Revisión periódica

- **Tarea `storage.verify`,** una vez al día. Comprueba que cada archivo exista y tenga su tamaño, y borra lo que lleve más de 24 horas en `temporal/`.
- **Sumas:** las recalcula durante 1 hora como máximo, empezando por los objetos revisados hace más tiempo. La meta es revisar todo cada 30 días.
- **Problemas:** se guardan en `storage_objects` con un código fijo: `missing_object`, `missing_file`, `changed_file`, `invalid_inventory`, `unfinished_version` o `unreadable`.

### `ateneo verify`

- **Qué revisa:** todo, en el momento: la estructura OCFL, los inventarios, las sumas y las diferencias con la base. Con `--quick`, solo existencia y tamaño.
- **Nunca repara ni borra.** Dice qué objeto y qué archivo fallan, y que se recuperan desde un respaldo.
- **Guarda el resultado** para `ateneo status`, y se puede usar con el servidor en marcha.
- **Código de salida:** 0 si todo está bien o solo hay sobrantes; 1 si algo falta, está dañado o no se pudo leer.

### Los archivos en `ateneo status`

- Carpeta de datos, espacio libre, cuántos archivos hay y cuánto ocupan.
- Última revisión, problemas encontrados y aviso si algo lleva más de 30 días sin revisar.
- Texto: cuántos archivos esperan, cuántos no tienen texto y cuántos fallaron, por código.
- Aviso si queda menos del 10 % del disco o menos de 5 GB, y error si queda menos de 1 GB.
- Aviso de rutas largas en Windows si la ruta de la carpeta de datos pasa de 120 caracteres.
- Nunca muestra nombres de archivos.

### Antivirus

- **ClamAV viene desactivado,** y su conexión se construye en la 0.2, como opción del panel. El control 5.4.3 queda como "no cumple por defecto" en S5.
- **Por qué no es una excepción activada, como el OCR:** pide 3 GB de memoria como mínimo y 5 GB de disco, y descarga sus firmas de internet cada día.
- **Al construirla:** ClamAV revisa por defecto solo hasta 100 MB y no avisa de lo que se salta, así que hay que ajustar sus límites a los de Ateneo.

### Niveles de protección

| Dato | Nivel | Regla |
|---|---|---|
| Archivos y su texto | El de la obra: pública, embargada u oculta | Nunca se leen por su ruta interna. El texto se trata como no confiable |
| Nombre original | Puede tener datos personales | Solo en la base; nunca en rutas, registros ni en `status` |
| Sumas, tamaños y códigos | Interno | Se muestran en la consola y, con permiso, en el panel |

### Controles ASVS 5.0.0 del paso 5

Los textos salen de la misma fuente que los del paso 3. Van todos los de nivel 1 y 2 de V5, y los de otros capítulos que este paso toca. La columna "Meta" es la del plan; al cerrar el paso, cada "Cumple" lleva su prueba.

| N.º | Nv | Meta | Cómo |
|---|---|---|---|
| 1.2.1 | 1 | Pasos 7 y 9 | Escapar el texto al mostrarlo |
| 1.2.4 | 1 | Cumple | Consultas con parámetros |
| 1.2.5 | 1 | Cumple | El proceso aparte no usa una consola del sistema ni recibe nombres del usuario |
| 1.3.3 | 2 | Cumple | Texto sin caracteres de control y con largo máximo |
| 1.5.2 | 2 | Cumple | Inventarios con formato estricto y tamaño máximo |
| 2.2.1 y 2.2.2 | 1 | Cumple | La validación está en el núcleo |
| 2.3.3 | 2 | Cumple | La base se confirma al final |
| 5.1.1 | 2 | Cumple | "Qué se acepta" y "Antivirus" |
| 5.2.1 | 1 | Cumple | Corte al recibir y límites al leer; el límite HTTP llega en el paso 7 |
| 5.2.2 | 1 | Cumple | Extensión, firma y apertura real |
| 5.2.3 | 2 | No aplica | No se aceptan archivos comprimidos. Lo comprimido dentro de un PDF lo contienen los límites del proceso |
| 5.3.1 | 1 | Cumple | Nada se ejecuta ni está en una carpeta pública |
| 5.3.2 | 1 | Cumple | Rutas creadas por Ateneo |
| 5.4.1 y 5.4.2 | 2 | Pasos 7 y 9 | Nombre del archivo en la descarga |
| 5.4.3 | 2 | No cumple por defecto | "Antivirus" |
| 14.1.1 y 14.1.2 | 2 | Cumple | "Niveles de protección" |
| 14.2.2 y 14.3.2 | 2 | Paso 7 | Sin caché de archivos privados |
| 14.2.4 | 2 | Paso 6 | Permisos y sumas ahora; el acceso según la obra, con `items` |
| 15.1.3 y 15.2.2 | 2 | Cumple | Leer un PDF está documentado como pesado, con límites y de a uno |
| 16.2.5 | 2 | Cumple | Solo códigos fijos, sin nombres ni texto |
| 16.3.4 | 2 | Paso 7 | Registro de errores inesperados |
| 16.5.2 y 16.5.3 | 2 | Cumple | Si falla el disco, la base o la comprobación, el archivo no se acepta |

### Dependencias del paso 5

- **Nueva:** `pdf-extract` 0.12.1 (MIT). `lopdf` 0.42 viene con ella y se usa desde ahí (`pub use lopdf::*`), sin agregarla como dependencia directa, para no tener dos versiones.
- **`nix`,** que ya se usa en las pruebas, pasa a `ateneo-core` en Linux y macOS, para el espacio libre y el límite de memoria.
- **`windows-sys`:** la función de Job Objects, para lo mismo en Windows.
- **Solo en el CI:** ocfl-py (MIT), con versión fija y hash verificado (`pip install --require-hashes`). Revisa los objetos con un programa ajeno, porque un error nuestro al escribir y al revisar pasaría sin verse.

### Commits del paso 5

1. `docs(architecture): plan step 5 storage and text`, con esta sección.
2. `feat(storage): add the files and page text schema`
3. `feat(storage): read and write OCFL inventories`
4. `feat(storage): write versions atomically`
5. `feat(text): read PDF files in a separate process`
6. `feat(storage): accept uploads with limits`
7. `feat(text): extract the text of each page`
8. `feat(storage): check the files every day`
9. `feat(cli): add verify`
10. `feat(status): report the files`
11. `test(fuzz): cover inventories and file checks`
12. `ci: validate the OCFL objects with ocfl-py`
13. `docs(architecture): mark step 5 as done`, con el CI de los anteriores en verde.

- **Pendiente del commit 6, archivo quitado solo en el disco:** cuando `write` dé `removed_file`, terminar el borrado en la base, con `removed_in` igual a la versión del disco y en la misma transacción, para que se arregle solo.
- **Pendiente del commit 6, disco y tokio:** `Storage::draft()`, `Draft::add` y soltar un `Draft` tocan el disco, así que quien los use debe hacerlo dentro de `spawn_blocking`.
- **Pendiente del commit 7, PDF escaneado:** probar uno sin texto, para el estado `empty`. La medición no incluyó ninguno.

### Pendientes de otros pasos

- **Pendiente del paso 6, archivos:** unir `items` con los objetos, permisos y auditoría al agregar o quitar, acceso según el estado de la obra, metadatos dentro de OCFL para reconstruir sin la base, y borrado definitivo.
- **Pendiente del paso 7, archivos:** subida y descarga, ajuste del tamaño máximo, límite de subidas por persona, ejecutar las tareas y mostrar a quien revisa el aviso de contenido activo.
- **Pendiente de los pasos 7 y 9, PDF con contenido activo:** se descargan protegidos, con `Content-Disposition` y cabeceras que impidan ejecutarlos en el sitio.
- **Pendiente del paso 8, texto:** crear la tarea `search.index` al terminar cada archivo, y la de los que ya tengan texto.
- **Pendiente del paso 9, archivos:** nada oculto ni embargado llega al sitio público.
- **Pendiente del paso 11, archivos:** que la base y los archivos del respaldo sean del mismo momento, y ejecutar la revisión completa al restaurar.
- **Pendiente de la 0.2, archivos:** ClamAV y otros tipos de archivo.
- **Pendiente, miniaturas de la ficha de la obra:** `pdf-extract` no dibuja páginas. El candidato es hayro (Rust puro, sin `unsafe`, Apache-2.0), probablemente en la 0.2 con el visor PDF, cuando esté más maduro.

## Riesgos por plataforma

Problemas conocidos de cada sistema que pueden romper la instalación o el uso. Cada uno se resuelve dentro del orden de construcción, sin una etapa aparte.

### Alto

| Riesgo | Qué pasa | Plataforma | Solución | Paso |
|---|---|---|---|---|
| PostgreSQL 14 | Ubuntu 22.04 trae PostgreSQL 14, y Ateneo pide 15 o más | Ubuntu 22.04 | Se mantiene el mínimo en 15. `init` detecta la versión y explica cómo instalar una nueva desde el repositorio oficial de PostgreSQL (PGDG) | A4 y manual |
| Error "peer" | Con `localhost` o sin host, libpq puede usar el socket Unix, y PostgreSQL rechaza al usuario con `Peer authentication failed` si no coincide con el usuario del sistema | Linux | `init` reconoce el error, explica qué significa y sugiere usar `127.0.0.1` para conectarse por TCP con contraseña | A4 |
| Política de ejecución | PowerShell no deja correr `ateneo.ps1`, el lanzador que npm crea al instalar con `npm install -g` | Windows | El manual explica `Set-ExecutionPolicy RemoteSigned -Scope CurrentUser`. En Windows se recomienda el binario o Docker en lugar de npm | Manual |
| Rutas largas | Las rutas de más de 260 caracteres fallan en los programas que no las admiten. La biblioteca estándar de Rust ya agrega `\\?\` a las rutas largas, pero otras herramientas no lo hacen | Windows | Manifiesto `longPathAware` en el binario (sirve solo si `LongPathsEnabled` está activo en el registro), rutas OCFL cortas y aviso en `status` si la carpeta de datos deja poco margen | storage y distribución |
| Nombres reservados | Windows no acepta archivos llamados `CON`, `PRN`, `AUX`, `NUL`, `COM1` a `COM9` o `LPT1` a `LPT9` (con cualquier extensión), ni nombres que terminan en espacio o en punto | Windows | Los archivos se guardan con nombres internos seguros. El nombre original queda solo como metadato y se usa al descargar | storage |
| Conexión cortada al entrar | Cuando PostgreSQL rechaza la contraseña, el proceso del servidor termina sin cerrar la conexión con orden y Windows la corta con un RST. El cliente puede perder el mensaje de error que ya había llegado y solo ve `WSAECONNRESET` (10054). PostgreSQL corrigió esto y lo revirtió en el commit `29992a6a509` | Windows | Si la conexión se corta mientras se conecta, se intenta hasta 3 veces, con 100 y 300 ms de espera. Solo para conexiones cortadas, nunca para otros errores ni para las consultas. Si las 3 se cortan, se informa como conexión cortada; nunca se adivina que fue la contraseña | A4 |
| Antivirus | El antivirus, o el indexador de Windows, abre el archivo recién escrito y el cambio de nombre falla con "acceso denegado" | Windows | Reintentos con espera creciente, verificación de la suma después de renombrar y un error claro si sigue fallando. Lo mismo en Tantivy, que renombra archivos al confirmar | storage y search |

### Medio

| Riesgo | Qué pasa | Plataforma | Solución | Paso |
|---|---|---|---|---|
| GLIBC antiguo | Un binario compilado con un GLIBC nuevo no arranca en distribuciones antiguas (`GLIBC_2.xx not found`) | Linux | Binarios estáticos con musl | Distribución |
| Demasiados archivos abiertos | Tantivy abre un archivo por cada parte de cada segmento y puede superar el límite (`Too many open files`) | Linux y macOS | `LimitNOFILE` en el servicio de systemd, el límite actual en `status` y fusión de segmentos | search y distribución |
| SELinux | Con SELinux, el contenedor no puede leer ni escribir en una carpeta montada del equipo (`Permission denied`) | Fedora, RHEL y derivadas con Docker o Podman | Volúmenes con nombre en el `compose.yaml`. El manual explica `:Z` para quien monte una carpeta propia | Distribución y manual |
| Sin tzdata | Las imágenes mínimas (Alpine, distroless, scratch) no traen las zonas horarias, y `TZ` no tiene efecto | Docker | La imagen de Ateneo incluye tzdata | Distribución |
| CRLF en migraciones | sqlx guarda la suma de cada migración. Si Git las convierte a CRLF en Windows, la suma cambia y sqlx dice que una migración aplicada fue modificada | Windows | `.gitattributes` con `* text=auto eol=lf` (ya está) | A1 |
| `localhost` lento | `localhost` resuelve primero a `::1`. Si PostgreSQL solo escucha en IPv4, Windows tarda unos 2 s en rechazar `::1` antes de probar `127.0.0.1`, y eso se repite en cada conexión nueva | Windows | `init` sugiere `127.0.0.1` en lugar de `localhost` cuando detecta el servidor local. Si alguien escribe `localhost`, `init` prueba primero `127.0.0.1` y, si responde, guarda `127.0.0.1` y avisa por qué. `status` avisa si la URL usa `localhost` en Windows y la conexión tardó más de 1 s. Las pruebas ya usan `127.0.0.1` en `.cargo/config.toml` | A4 |

### Bajo

| Riesgo | Qué pasa | Plataforma | Solución | Paso |
|---|---|---|---|---|
| Permisos de `ateneo.toml` | En Windows el archivo hereda los permisos de la carpeta, y otros usuarios del equipo pueden leer la contraseña de la base | Windows | `init` y `config set` dejan una ACL protegida con control total solo para el usuario actual, SYSTEM y Administradores, y no escriben en discos sin permisos. `status` avisa si otros pueden leerlo y muestra el comando para arreglarlo | A6 (hecho) |
| Comillas en PowerShell | PowerShell interpreta `&` y `;` dentro de una URL sin comillas, y en la 5.1 `curl` es otro comando (`Invoke-WebRequest`) | Windows | El manual pone los ejemplos entre comillas simples y usa `curl.exe` | Manual |

## Orden de construcción

Cada paso deja algo que funciona y se puede probar antes del siguiente. Desde el paso 3, además, un paso solo se marca "Hecho" si cumple sus controles de OWASP ASVS nivel 2 (S2, ver "Seguridad (etapa S)").

| # | Paso | Resultado |
|---|---|---|
| 1 | `config` y `db` | Lectura de `ateneo.toml`, conexión y migraciones centrales |
| 2 | Binario con `init`, `config`, `config set` y `status` | Instalación por consola y primer informe de salud |
| A1 | `.gitattributes` | LF en todos los archivos de texto (hecho, ya estaba desde `935b32a`) |
| A2 | Regla de dependencias en `CONTRIBUTING.md` | Hecho |
| A3 | CI en Linux, Windows y macOS | Hecho: fmt, clippy, pruebas con PostgreSQL, cargo-deny, revisión de SPDX y DCO |
| A4 | Mensajes de `init` para PostgreSQL | Hecho: explicación con PostgreSQL menor que 15 y con el error "peer"; `127.0.0.1` en lugar de `localhost` y aviso de conexión lenta en `status` |
| A5 | Detección de terminal | Hecho: modos completo, sencillo, ASCII y automático; ISE, WinRM y Git Bash; pruebas de `init` con portable-pty y vt100 (ver "Consola en distintos entornos"). Quedan verificaciones pendientes, anotadas en "Pendiente de verificar" |
| A6 | Permisos de `ateneo.toml` en Windows | Hecho: ACL protegida con control total solo para el usuario actual, SYSTEM y Administradores; error en discos sin permisos; aviso en `status` con el comando para arreglarlo, también en Linux y macOS (ver "Permisos de `ateneo.toml`") |
| S1 | `SECURITY.md` | Hecho: `SECURITY.md` publicado, con el reporte privado de vulnerabilidades activado en GitHub y las versiones con arreglos (ver "Seguridad (etapa S)") |
| S3 | Fuzzing de la configuración | Hecho: tres objetivos de la configuración (`config_toml`, `config_set` y `database_url`) en el crate `fuzz/`, que corren en el CI en cada push y cada domingo; corpus en la caché del CI; cargo-deny también para `fuzz/`; nightly y cargo-fuzz solo en el CI (ver "S3 · Fuzzing con cargo-fuzz") |
| 3 | `auth`, con `admin create` y `admin reset` | Hecho: super admin, sesiones, roles y 2FA en el núcleo, con las preguntas del super admin en `init`, `admin create`, `admin reset` y el resumen de cuentas en `status` (hasta `a11fe94`). Cumple sus controles ASVS nivel 2 de V6, V7, V8, V11 y V16 (ver "Controles ASVS 5.0.0"): los "Cumple (P7)" se vuelven a marcar en el paso 7, 16.3.4 queda para el paso 7, y 16.4.3 y la rotación de la clave (11.2.2) quedan para S5. Los lints `unwrap_used`, `expect_used`, `indexing_slicing` y los cinco `cast_*` ya están en `deny`, y el grupo `pedantic` en `warn` (ver "Seguridad"). Las contraseñas tienen un tipo propio (ver "Contraseñas en memoria"). Las pruebas de `tests/cli/` comparten la ayuda `super_admin`; la de `mfa_required.rs` (sin empezar los días de gracia) y `add_super_admin` de `consola.rs` (otro programa de prueba) se quedan aparte a propósito. `auth/` está ordenado en `credentials/`, `second_factor/`, `sign_in/` y `access/`; `keys.rs` y `admin.rs` quedan en la raíz, y las rutas públicas no cambian |
| 4 | `module` y `jobs` | Hecho el 30 de diciembre de 2026 (hasta `394c068`): cola con trabajadores y tareas periódicas, `trait Module` con su registro, migraciones de cada módulo, activar y desactivar con `modules.manage`, y la cola y los módulos en `ateneo status`. Controles ASVS nivel 2 de V8, V13 y V16 revisados (ver "Controles ASVS 5.0.0 del paso 4"): 13.2.1, 13.2.2 y 13.3.1 quedan para S5; 13.2.5, 13.4.2 a 13.4.5 y 16.3.4, para el paso 7, y 13.4.1, para el paso D. Nadie ejecuta la cola hasta el paso 7, cuando llega el servidor; lo que falta conectar está en cada "Pendiente del paso 7" de "Módulos y cola (paso 4)" |
| 5 | `storage` y `text` | Archivos en OCFL, texto de cada página en `file_texts`, revisión diaria y `ateneo verify`. Nombres internos seguros, rutas cortas, reintentos y verificación al renombrar, y aviso de rutas largas en `status` |
| 6 | `items` y `ark` | Obras con su ARK y su resolución |
| 7 | API y panel | Panel incluido en el binario, depósito desde el panel. API en `/api/v1`, igual en `localhost` y en el dominio, cambio de dominio con redirección, candado del servidor, aviso de versión nueva y modo de prueba |
| S4 | OWASP ZAP | Trabajo `zap` en el CI contra la API y el panel; se amplía al sitio público en el paso 9 |
| 8 | `search` y `reindex` | Índice Tantivy y `ateneo reindex`. Reintentos al renombrar, fusión de segmentos y límite de archivos abiertos en `status` |
| 9 | Sitio público | Portada, colecciones, ficha de obra, búsqueda. Franja y `noindex` en modo de prueba |
| 10 | OAI-PMH | Cosecha con `dc.identifier` = ARK, e identificador OAI-PMH que no cambia con el dominio |
| 11 | `backup now`, `backup restore` y `export` | Respaldo local sin cifrar con aviso, restauración en una base vacía, y exportación completa en formatos abiertos |
| 12 | `ateneo-mod-ai` | Módulo vacío registrado y visible en Módulos |
| S5 | Revisión de seguridad antes de publicar la 0.1 | Lista ASVS nivel 2 completa en `docs/asvs-0.1.md`, decisiones pendientes cerradas, promesas públicas revisadas y decisión sobre la auditoría externa |
| D | Distribución, antes de publicar la 0.1 | Binarios musl; binario de Windows con manifiesto `longPathAware`; imagen Docker con tzdata, `TZ` y volúmenes con nombre; servicio systemd con `LimitNOFILE`; servicio de Windows (falta decidir cómo se crea); tiempo de parada de al menos 70 segundos en Docker y systemd; `ateneo update` y `ateneo uninstall`; `CHANGELOG.md` y prueba de actualización en el CI |
| M | Manual de instalación | PGDG en Ubuntu 22.04; política de ejecución para npm; PowerShell normal o Windows Terminal (no ISE ni `Enter-PSSession`); comillas y `curl.exe`; UTF-8 al redirigir la salida; `:Z` con SELinux; actualizar, volver atrás, cambiar de dominio e instalación de pruebas |
