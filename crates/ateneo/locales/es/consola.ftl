# SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
# SPDX-License-Identifier: AGPL-3.0-or-later

error-line = Error: { $message }
error-detail = Detalle técnico: { $detail }
warning-line = Aviso: { $message }
error-terminal = No se pudo usar la terminal.
error-hash = No se pudo calcular el hash de la contraseña.
cancelled = Cancelado. No se cambió nada.
value-none = (sin valor)
answer-yes = Sí
answer-yes-unaccented = Si
answer-no = No
choice-other = Escribir otro
hint-detected = detectado
field-required = Este campo es obligatorio.
language-es = Español
language-example = es
no-terminal-ise = `ateneo { $command }` no funciona en PowerShell ISE, porque ISE no es una consola real. Abre PowerShell normal o Windows Terminal.
no-terminal-winrm = `ateneo { $command }` no funciona dentro de Enter-PSSession, porque las sesiones remotas de PowerShell no tienen consola. Conéctate al servidor por SSH.
no-terminal-git-bash = `ateneo { $command }` no puede preguntar en la ventana de Git Bash (mintty), porque no es una consola de Windows. Usa `winpty ateneo { $command }` o abre Git Bash dentro de Windows Terminal.
prompt-choose-number = Escribe el número de la opción
prompt-invalid-number = «{ $value }» no es una opción. Escribe un número del 1 al { $max }.
prompt-line-example = { $prompt } (por ejemplo, { $example }):
prompt-line-previous = { $prompt } [{ $value }]:
prompt-yes-no-default-yes = { $prompt } (s/n) [s]:
prompt-yes-no-default-no = { $prompt } (s/n) [n]:
prompt-yes-no-invalid = Escribe s para sí o n para no.

cli-about = Ateneo, repositorio institucional de acceso abierto
cli-usage = ateneo <comando>
cli-usage-heading = Uso
cli-commands-heading = Comandos
cli-arguments-heading = Argumentos
cli-options-heading = Opciones
cli-help-flag = Muestra esta ayuda
cli-version-flag = Muestra la versión
cli-verbose-flag = Muestra el detalle técnico de los errores
cli-plain-flag = Modo sencillo: sin colores ni animaciones, y cada pregunta en una línea
cli-ascii-flag = Usa solo símbolos ASCII (también con ATENEO_ASCII=1)
cli-init-about = Instala Ateneo respondiendo unas preguntas básicas
cli-init-usage = ateneo init
cli-config-about = Cambia la configuración con un menú
cli-config-usage = ateneo config [set <opción> <valor>]
cli-config-set-about = Cambia una opción sin menú, para scripts
cli-config-set-usage = ateneo config set <opción> <valor> [--yes]
cli-option-name = opción
cli-option-help = domain, port, data_dir, database.url, database.max_connections, site.language o site.timezone
cli-value-name = valor
cli-value-help = El valor nuevo
cli-yes-help = Aplica el cambio sin pedir confirmación
cli-status-about = Muestra cómo están la base de datos, las cuentas, la cola de tareas y los módulos
cli-status-usage = ateneo status
cli-admin-about = Gestiona las cuentas de super administrador desde la consola
cli-admin-usage = ateneo admin <comando>
cli-admin-create-about = Crea otra cuenta de super administrador, por ejemplo de emergencia
cli-admin-create-usage = ateneo admin create
cli-admin-reset-about = Restablece la contraseña de un super administrador y quita su verificación en dos pasos
cli-admin-reset-usage = ateneo admin reset [correo] [--yes]
cli-email-name = correo
cli-email-help = El correo del super administrador; sin él, se elige de una lista
cli-reset-yes-help = Restablece la cuenta sin pedir confirmación

config-error-not-found = No existe el archivo { $path }.
config-error-read = No se pudo leer { $path }: { $detail }
config-error-parse = { $path } tiene un error: { $detail }
config-error-missing = Falta `{ $key }`: agrégalo en ateneo.toml o usa la variable { $var }.
config-error-invalid = `{ $key }` no es válido: { $reason }.
config-error-conflict = Usa `{ $first }` o `{ $second }`, no los dos a la vez.
config-error-exists = Ya existe { $path }.
config-error-write = No se pudo escribir { $path }: { $detail }
config-error-protect = No se guardó { $path }, porque no se pudo dejar legible solo para tu usuario, SYSTEM y Administradores ({ $detail }). El archivo guarda la contraseña de la base y la clave de cifrado, y Ateneo no lo escribe sin proteger. Pasa con discos que no guardan permisos, como FAT32, exFAT o algunas carpetas de red: guárdalo en un disco NTFS o indica otra ruta con ATENEO_CONFIG.
config-error-unknown-key = `{ $key }` no es una opción de ateneo.toml.
config-error-random = No se pudo generar la clave de cifrado: { $detail }

reason-empty = está vacío
reason-protocol = «{ $value }» lleva el protocolo; escribe solo el dominio, por ejemplo repositorio.ejemplo.edu.ec
reason-slash-space = «{ $value }» no puede tener barras ni espacios
reason-not-a-number = «{ $value }» no es un número válido
reason-port-range = debe ser un número entre 1 y 65535
reason-no-connections = debe ser al menos 1
reason-not-postgres = debe empezar con postgres:// o postgresql://
reason-key-id = debe ser un número entre 1 y 2147483647
reason-not-a-key = debe ser una clave de 32 bytes en Base64
reason-unknown-language = «{ $value }» no es un idioma disponible. Idiomas: { $options }

db-error-credentials = El usuario o la contraseña de PostgreSQL no son correctos.
db-error-peer =
    PostgreSQL rechazó la conexión con la autenticación «peer» (Peer authentication failed).
    Esto pasa cuando la conexión entra por el socket local del equipo, sin pasar por la red: PostgreSQL no pide contraseña y solo acepta al usuario de la base si se llama igual que el usuario del sistema que ejecuta Ateneo.
    Usa 127.0.0.1 como servidor para conectarte por TCP con usuario y contraseña, por ejemplo postgres://ateneo:contraseña@127.0.0.1:5432/ateneo
db-error-no-server = No hay un servidor PostgreSQL en esa dirección.
db-error-connection-lost = PostgreSQL cerró la conexión antes de terminar de responder. Vuelve a intentarlo. Si se repite, revisa el registro (log) de PostgreSQL: ahí aparece el motivo real.
db-error-database-missing = La base de datos no existe en ese servidor.
db-error-timeout = PostgreSQL no respondió a tiempo.
db-error-connect = No se pudo conectar a PostgreSQL.
db-error-migrate = No se pudieron aplicar las migraciones.
db-error-query = PostgreSQL devolvió un error.

init-exists = Ya existe { $path }. No se sobrescribe. Para cambiar valores usa `ateneo config`.
init-no-terminal = `ateneo init` necesita una terminal interactiva. Con Docker usa `docker compose exec -it ateneo ateneo init`; sin Docker, ejecútalo desde una terminal.
init-auto-missing = No hay una terminal para preguntar, así que `ateneo init` se configura con variables de entorno. Faltan: { $variables }. Opcionales: ATENEO_SITE_LANGUAGE (si falta, español), ATENEO_TIMEZONE (si falta, la zona del sistema) y, para crear la cuenta del super admin, ATENEO_ADMIN_NAME, ATENEO_ADMIN_EMAIL y ATENEO_ADMIN_PASSWORD_FILE, las tres juntas.
init-auto-either = { $first } o { $second }
init-timezone-not-detected = No se pudo detectar la zona horaria del sistema, así que se usará UTC por ahora y quedará pendiente.
init-timezone-unknown = Se detectó la zona horaria { $zone } en el sistema, pero PostgreSQL no la conoce, así que se usará UTC por ahora y quedará pendiente.
init-timezone-how-to-change = Cámbiala con `ateneo config set site.timezone <zona> --yes`, por ejemplo America/Guayaquil.
init-intro = Instalación de Ateneo
init-installer-language = Idioma del instalador
init-domain = Dominio del repositorio
init-domain-example = repositorio.ejemplo.edu.ec
init-db-server = Servidor PostgreSQL
init-db-not-found = No se encontró PostgreSQL en este equipo
init-db-failed-next = ¿Qué quieres hacer?
init-db-retry = Volver a intentar
init-db-other-server = Usar otro servidor
init-db-gave-up = No se pudo conectar a PostgreSQL con ATENEO_DATABASE_URL. No se escribió nada; revisa la base y vuelve a ejecutar `ateneo init`.
init-db-old-server =
    Este servidor tiene PostgreSQL { $version } y Ateneo necesita la versión { $minimum } o más nueva.
    Puedes instalar una versión nueva desde el repositorio oficial de PostgreSQL (PGDG).
    En Ubuntu y Debian:
      sudo apt install -y postgresql-common
      sudo /usr/share/postgresql-common/pgdg/apt.postgresql.org.sh
      sudo apt install -y postgresql-17
    Si la versión anterior sigue instalada, la nueva usa otro puerto (por lo general 5433). `pg_lsclusters` muestra el puerto de cada versión.
    En otros sistemas, sigue las instrucciones de https://www.postgresql.org/download/
init-db-foreign-tables = La base de datos ya tiene tablas que no son de Ateneo ({ $tables }). Usa una base vacía para no mezclarlas.
init-db-foreign-more = y { $count } más
init-db-stopped = La instalación se detuvo y no se escribió nada. Corrige la base y vuelve a ejecutar `ateneo init`.
init-db-host = Servidor
init-db-host-example = 127.0.0.1
init-db-localhost-replaced = Se usará 127.0.0.1 en lugar de localhost, porque PostgreSQL responde ahí. Con localhost, el sistema puede probar primero ::1 (IPv6) y, si PostgreSQL no escucha en esa dirección, cada conexión tarda unos segundos más.
init-db-port = Puerto
init-db-port-example = 5432
init-db-user = Usuario
init-db-user-example = ateneo
init-db-password = Contraseña
init-db-name = Nombre de la base de datos
init-db-name-example = ateneo
init-db-other-name = Escribir otra
init-db-checking = Comprobando el usuario y la contraseña…
init-db-credentials-ok = Usuario y contraseña correctos
init-db-list-unavailable = No se pudo ver la lista de bases de datos. Escribe el nombre.
init-db-testing = Probando la conexión…
init-db-ok = Conexión a PostgreSQL correcta
init-db-docker = Conectando a PostgreSQL de Docker…
init-db-environment = Conectando a PostgreSQL con ATENEO_DATABASE_URL…
init-db-retrying = Esperando a PostgreSQL (intento { $attempt } de { $total })…
init-site-language = Idioma principal del sitio
init-timezone = Zona horaria
init-timezone-example = America/Guayaquil
init-timezone-invalid = «{ $zone }» no es una zona horaria conocida. Usa un nombre como America/Guayaquil.
init-summary-title = Resumen
init-summary-domain = Dominio: { $value }
init-summary-database = Base de datos: { $value }
init-summary-db-docker = PostgreSQL de Docker
init-summary-db-environment = Variable ATENEO_DATABASE_URL
init-summary-site-language = Idioma del sitio: { $value }
init-summary-timezone = Zona horaria: { $value }
init-summary-file = Archivo: { $value }
init-confirm = ¿Todo correcto?
init-not-confirmed = Instalación cancelada. No se escribió nada.
init-migrating = Aplicando migraciones…
init-migrated = Migraciones aplicadas
init-saving = Guardando la configuración…
init-saved = Configuración guardada en { $path }
init-failed = La instalación no terminó y no se escribió ateneo.toml. Puedes volver a ejecutar `ateneo init`.
init-next-step = Siguiente paso: ateneo admin create
init-done-with-admin = Listo: Ateneo quedó instalado con tu cuenta de super administrador.
init-email-taken = Ese correo ya tiene una cuenta en esta base de datos, así que no se guardó nada. Usa otro correo, o recupera esa cuenta con `ateneo admin reset`.

admin-name = Nombre completo del super administrador
admin-name-example = Ana Pérez
admin-name-invalid = El nombre debe tener entre 1 y 200 caracteres, sin saltos de línea ni caracteres de control.
admin-email = Correo del super administrador
admin-email-example = admin@ejemplo.edu.ec
admin-email-invalid = Escribe un correo válido, por ejemplo admin@ejemplo.edu.ec, sin espacios.
admin-password = Contraseña del super administrador (mínimo { $min } caracteres)
admin-password-again = Repite la contraseña
admin-password-mismatch = Las contraseñas no coinciden. Escríbelas otra vez.
admin-password-too-short = Debe tener al menos { $min } caracteres.
admin-password-too-long = Debe tener como máximo { $max } caracteres.
admin-password-common = Es una contraseña muy común; elige otra.
admin-password-personal = No puede contener tu nombre ni tu correo.
admin-password-site = No puede contener el nombre de Ateneo, de tu institución ni el dominio.
admin-password-variable = No se usa ATENEO_ADMIN_PASSWORD: una contraseña en una variable de entorno la pueden leer otros procesos, aparece en `docker inspect` y puede quedar en los registros. Guárdala en un archivo, pon su ruta en ATENEO_ADMIN_PASSWORD_FILE y quita ATENEO_ADMIN_PASSWORD.
admin-password-file-missing = No existe el archivo de { $variable }: { $path }
admin-password-file-read = No se pudo leer el archivo de { $variable }: { $path }
admin-password-file-empty = El archivo de { $variable } está vacío: { $path }
admin-password-file-not-text = El archivo de { $variable } no es texto UTF-8: { $path }
admin-password-file-too-large = El archivo de { $variable } pesa más de { $kib } KiB: { $path }. Una contraseña tiene como máximo { $max } caracteres; revisa que la ruta sea la del archivo correcto.
admin-variable-invalid = { $variable } no sirve: { $reason }
admin-summary = Super administrador: { $name } ({ $email })
admin-two-step-reminder = Por seguridad, activa la verificación en dos pasos en los próximos { $days } días.
admin-create-intro = Nuevo super administrador
admin-create-connecting = Conectando a PostgreSQL…
admin-create-not-installed = Ateneo todavía no está instalado en esta base de datos. Primero ejecuta `ateneo init`.
admin-create-others = { $count ->
        [one] Ya hay 1 super administrador activo; esta será una cuenta de emergencia.
       *[other] Ya hay { $count } super administradores activos; esta será una cuenta de emergencia.
    }
admin-create-summary-title = Resumen
admin-create-confirm = ¿Crear este super administrador?
admin-create-not-confirmed = No se creó la cuenta.
admin-create-done = Listo: se creó la cuenta de super administrador { $email }.
admin-create-email-taken = Ese correo ya tiene una cuenta. Para recuperarla usa `ateneo admin reset`.
admin-create-auto-missing = No hay una terminal para preguntar, así que `ateneo admin create` se configura con variables de entorno. Faltan: { $variables }.
admin-reset-intro = Restablecer un super administrador
admin-reset-email-conflict = El correo del argumento y el de ATENEO_ADMIN_EMAIL son distintos. Usa solo uno de los dos.
admin-reset-auto-missing = No hay una terminal para preguntar, así que `ateneo admin reset` necesita el correo (como argumento o en ATENEO_ADMIN_EMAIL), ATENEO_ADMIN_PASSWORD_FILE y --yes. Faltan: { $missing }.
admin-reset-none = No hay super administradores activos. Crea uno con `ateneo admin create`.
admin-reset-choose = ¿Qué cuenta quieres restablecer?
admin-reset-choice = { $name } ({ $email })
admin-reset-hint-two-factor = con verificación en dos pasos
admin-reset-hint-no-two-factor = sin verificación en dos pasos
admin-reset-hint-sessions = { $count ->
        [one] 1 sesión abierta
       *[other] { $count } sesiones abiertas
    }
admin-reset-missing = No hay ninguna cuenta con el correo { $email }.
admin-reset-not-super-admin = { $email } no es super administrador. A las demás cuentas las restablece un super administrador desde el panel.
admin-reset-disabled = La cuenta { $email } está desactivada, y `ateneo admin reset` no la vuelve a activar.
admin-reset-password = Nueva contraseña (mínimo { $min } caracteres)
admin-reset-summary-title = Esto va a pasar
admin-reset-summary-password = Se cambiará la contraseña de { $name } ({ $email }).
admin-reset-summary-two-factor = Se desactivará la verificación en dos pasos y sus códigos de respaldo.
admin-reset-summary-no-two-factor = No tiene verificación en dos pasos.
admin-reset-summary-sessions = { $count ->
        [one] Se cerrará su sesión abierta.
       *[other] Se cerrarán sus { $count } sesiones abiertas.
    }
admin-reset-summary-no-sessions = No tiene sesiones abiertas.
admin-reset-no-key = ateneo.toml no tiene la clave de cifrado, así que no se borrarán los intentos fallidos de esta cuenta. Ateneo no crea una clave aquí, porque dejaría ilegibles las verificaciones en dos pasos de las demás cuentas.
admin-reset-confirm = ¿Restablecer esta cuenta?
admin-reset-not-confirmed = No se cambió la cuenta.
admin-reset-done = Listo: se restableció la cuenta { $email }.
admin-reset-attempts-kept = No se borraron los intentos fallidos, porque ateneo.toml no tiene la clave de cifrado.

option-domain = Dominio
option-port = Puerto
option-data-dir = Carpeta de datos
option-database-url = Dirección de la base de datos
option-max-connections = Conexiones máximas a la base
option-site-language = Idioma del sitio
option-site-timezone = Zona horaria
example-port = 8080
example-data-dir = datos
example-database-url = postgres://usuario:contraseña@127.0.0.1:5432/ateneo
example-max-connections = 10

config-no-terminal = `ateneo config` necesita una terminal interactiva. Para scripts usa `ateneo config set <opción> <valor> --yes`.
config-intro = Configuración de Ateneo
config-choose = ¿Qué quieres cambiar?
config-new-value = { $option }: valor nuevo
config-unchanged = El valor nuevo es igual al actual. No se cambió nada.
config-review = Revisa el cambio
config-change-option = Opción: { $value }
config-change-before = Antes: { $value }
config-change-after = Después: { $value }
config-confirm = ¿Aplicar el cambio?
config-not-confirmed = Cambio cancelado. No se cambió nada.
config-saved = Cambio guardado y registrado en la auditoría.
config-unknown-option = `{ $option }` no es una opción. Opciones: { $options }.
config-set-needs-yes = No hay una terminal para confirmar. Agrega --yes para aplicar el cambio.
config-missing-file = No existe { $path }. Ejecuta primero `ateneo init`.
config-language-invalid = «{ $value }» no es un idioma disponible. Idiomas: { $options }.
config-audit-failed = No se pudo registrar el cambio en la auditoría, así que se dejó el archivo como estaba: { $detail }
config-restore-failed = No se pudo registrar el cambio en la auditoría ({ $detail }) ni restaurar el archivo: { $restore }
config-env-override = La variable { $var } está definida y tiene prioridad sobre ateneo.toml.
config-domain-reminder = Recuerda actualizar el DNS y el certificado del dominio nuevo, y reiniciar Ateneo.
config-restart-reminder = Reinicia Ateneo para usar el valor nuevo.

status-title = Ateneo { $version }
status-config-file = Configuración: { $path }
status-domain = Dominio: { $value }
status-database = Base de datos: { $value }
status-config-open-windows = otros usuarios de este equipo pueden leer { $path }, que guarda la contraseña de la base y la clave de cifrado: { $readers }. Para dejarlo solo para ti, SYSTEM y Administradores, ejecuta: { $command }
status-config-everyone = todos (el archivo no tiene lista de permisos)
status-config-open-unix = otros usuarios de este equipo pueden leer { $path }, que guarda la contraseña de la base y la clave de cifrado (permisos { $mode }). Para dejarlo solo para ti, ejecuta: { $command }
status-config-access-unknown = no se pudieron revisar los permisos de { $path }: { $detail }
status-connection-ok = Conexión: correcta (PostgreSQL { $version })
status-connection-failed = Conexión: falló. { $detail }
status-slow-localhost = La conexión tardó { $ms } ms. La dirección de la base usa localhost, y en Windows localhost prueba primero ::1 (IPv6); si PostgreSQL solo escucha en IPv4, cada conexión nueva espera unos 2 segundos. Usa 127.0.0.1 en lugar de localhost.
status-migrations-applied = Migraciones aplicadas: { $count }
status-migration-ok = {"  "}{ $mark } { $version } { $description } ({ $date })
status-migration-failed = {"  "}{ $mark } { $version } { $description } ({ $date }, falló)
status-migrations-none-pending = Migraciones pendientes: ninguna
status-migrations-pending = Migraciones pendientes: { $count }
status-migration-pending = {"  "}{ $mark } { $version } { $description }
status-migrations-hint = Las migraciones pendientes se aplicarán al iniciar el servidor de Ateneo.
status-site-state = Estado del sitio: { $value }
status-timezone = Zona horaria: { $value }
status-timezone-pending = Zona horaria: { $value } (pendiente: no se pudo elegir al instalar). Cámbiala con `ateneo config set site.timezone <zona> --yes`.
status-super-admins = Super administradores activos: { $count }
status-super-admins-none = Super administradores activos: ninguno
status-no-super-admin = no hay ningún super administrador activo. Ejecuta `ateneo admin create`.
status-account = { $name } ({ $email })
status-account-enabled = {"  "}{ $mark } { $account }: verificación en dos pasos activa
status-account-grace = {"  "}{ $mark } { $account }: en días de gracia, { $count ->
        [one] le queda 1 día
       *[other] le quedan { $count } días
    }
status-account-overdue = {"  "}{ $mark } { $account }: sin verificación en dos pasos y con los días de gracia vencidos
status-pending-accounts = Otras cuentas que deben activar la verificación en dos pasos:
status-pending-more = {"  "}y { $count } más
status-two-factor-summary = Verificación en dos pasos obligatoria: { $enabled } de { $count ->
        [one] 1 cuenta la tiene
       *[other] { $count } cuentas la tienen
    }, { $grace } en días de gracia y { $overdue } con los días de gracia vencidos
status-two-factor-none-required = Verificación en dos pasos obligatoria: ninguna cuenta la necesita
status-two-factor-overdue = { $count ->
        [one] 1 cuenta pasó sus días de gracia sin activar la verificación en dos pasos: solo puede activarla o salir.
       *[other] { $count } cuentas pasaron sus días de gracia sin activar la verificación en dos pasos: solo pueden activarla o salir.
    }
status-encryption-key-invalid = la clave de cifrado de ateneo.toml no es válida: { $detail }
status-two-factor-key-missing = { $count ->
        [one] 1 cuenta tiene la verificación en dos pasos guardada con una clave de cifrado que ya no está en { $path }. Esa persona no podrá entrar con su código.
       *[other] { $count } cuentas tienen la verificación en dos pasos guardada con una clave de cifrado que ya no está en { $path }. Esas personas no podrán entrar con su código.
    } Recupera el archivo ateneo.toml desde su respaldo. Si no lo tienes, los super admins se recuperan con `ateneo admin reset` y las demás cuentas las restablece un super admin desde el panel; después, cada persona vuelve a activar su verificación.
status-queue = Cola de tareas:
status-queue-empty = Cola de tareas: vacía
status-queue-missing = Cola de tareas: todavía no existe; se crea al aplicar las migraciones pendientes.
status-queue-unreadable = Cola de tareas: no se pudo leer ({ $code })
status-queue-ready = {"  "}{ $mark } Listas para correr: { $count } (la más antigua espera desde { $since })
status-queue-scheduled = {"  "}{ $mark } Programadas para después: { $count }
status-queue-paused = {"  "}{ $mark } En pausa, porque su módulo no está funcionando: { $count }
status-queue-running = {"  "}{ $mark } En marcha: { $count }
status-queue-stuck = {"  "}{ $mark } Trabadas: { $count } (la más antigua, sin señales desde { $since })
status-queue-done = {"  "}{ $mark } Terminadas: { $count }
status-queue-failed = {"  "}{ $mark } Fallidas: { $count }
status-queue-failed-kind = {"    "}{ $kind }: { $count } (la última, { $last })
status-queue-failed-more = {"    "}y otros tipos de tarea: { $count }
status-queue-stuck-warning = hay tareas trabadas: llevan 5 minutos o más en marcha sin dar señales. Vuelven solas a la cola, o quedan como fallidas si ya usaron todos sus intentos, cuando el servidor de Ateneo está funcionando.
status-modules = Módulos:
status-modules-none = Módulos: esta versión no trae ninguno
status-modules-missing = Módulos: todavía no hay datos; se crean al aplicar las migraciones pendientes.
status-modules-unreadable = Módulos: no se pudieron leer ({ $code })
status-module-good = {"  "}{ $mark } { $name } ({ $id }): encendido y funcionando
status-module-warning = {"  "}{ $mark } { $name } ({ $id }): encendido, con un aviso ({ $detail })
status-module-failing = {"  "}{ $mark } { $name } ({ $id }): encendido, pero falla ({ $detail })
status-module-waiting = {"  "}{ $mark } { $name } ({ $id }): encendido, pero espera a que se active: { $detail }
status-module-off = {"  "}{ $mark } { $name } ({ $id }): apagado
status-module-unknown = {"  "}{ $mark } { $id }: está en la base, pero esta versión de Ateneo no lo trae

site-state-install-incomplete = instalación incompleta
site-state-fresh = recién instalado
site-state-published = publicado
site-state-under-construction = en construcción
