# Ateneo
Repositorio institucional en Rust, alternativa a DSpace. Licencia AGPL-3.0-or-later.

## Reglas
- Código sin comentarios de ningún tipo. Las únicas excepciones son la línea SPDX del encabezado y la versión junto al SHA de una acción de GitHub Actions, con la sintaxis de comentario de cada lenguaje.
- Mensajes de commit siempre en inglés, con Conventional Commits y firmados con git commit -s.
- No agregar la línea Co-Authored-By en los commits.
- Cada archivo de código lleva el encabezado SPDX: AGPL-3.0-or-later.
- Responde y explica en español sencillo.
- Antes de construir algo, lee solo la sección de docs/planificacion.md y de docs/arquitectura-0.1.md que corresponda a la tarea. Abre los PDF solo si necesitas ver un mockup.
- La estructura y el orden de la 0.1 están en docs/arquitectura-0.1.md.
- Edita archivos solo con las herramientas Edit y Write, nunca con scripts de Python, PowerShell, Perl o sed.
- Antes de agregar una dependencia nueva, justifica por qué hace falta y confirma que esté mantenida y tenga licencia compatible con AGPL-3.0 (cargo-deny lo revisa en el CI). Mantenida significa: con versiones en el último año, o estable, de un equipo u organización reconocida, con su repositorio activo y sin avisos de seguridad abiertos. Las dependencias solo de pruebas (dev-dependencies) pueden ser más flexibles, porque no llegan al binario. Si una librería poco conocida resuelve algo, úsala solo como referencia, no como dependencia, salvo que yo lo apruebe.
- Todo lo opcional viene desactivado y solo se activa de forma manual desde el panel: módulos, conexiones a servicios externos (Google Drive, OneDrive, S3, inicio de sesión con Google o Microsoft, proveedor de IA, Google Fonts o Fontsource, importación desde DSpace), SWORD, biblioteca abierta, ranking público, página pública de estadísticas y países en las estadísticas. Ateneo nunca se conecta a un servicio externo sin que el super admin, o alguien con permiso, lo configure.
- Las únicas excepciones activadas por defecto son las estadísticas propias y el OCR, porque funcionan dentro del servidor y no envían datos a terceros.
- Cada opción, módulo o conexión opcional muestra en el panel, junto a su interruptor, una explicación sencilla: para qué sirve, qué pasa al activarla (qué datos usa o envía, a dónde se conecta, qué recursos consume, qué credenciales necesita), qué pasa al desactivarla y de qué otro módulo depende. Antes de activar algo que se conecta afuera, se pide confirmación.

## Stack
Rust (edición 2024), Axum, sqlx con PostgreSQL, Tantivy, minijinja para el sitio público,
React + MUI para el panel, un solo binario, cliclack para la instalación por consola.

## Ahora
Versión 0.1 (Cimientos): estructura del proyecto, instalación por consola,
modelo de datos, cuentas del personal, roles y 2FA, depósito con ARK, sitio público,
búsqueda, OAI-PMH y backup now (local y sin cifrar, solo para pruebas).
Google/Microsoft y las cuentas de lector pasan a la 0.2.
