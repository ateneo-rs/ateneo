// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use ateneo_core::auth::admin::{self, NewAdmin};
use ateneo_core::auth::hashing::{self, Verification};
use ateneo_core::auth::password::Password;
use ateneo_core::config::NewConfig;
use ateneo_core::install::{self, DatabaseSource, Install};
use ateneo_core::module::Registry;
use portable_pty::{Child, CommandBuilder, ExitStatus, PtySize};
use sqlx::PgPool;
use sqlx::types::time::OffsetDateTime;

const ROWS: u16 = 60;
const COLS: u16 = 120;
const WAIT: Duration = Duration::from_secs(60);
const QUIET: Duration = Duration::from_millis(400);
const CURSOR_QUERY: &[u8] = b"\x1b[6n";
const CURSOR_REPLY: &[u8] = b"\x1b[1;1R";
const CANCELLED_CODE: u32 = 130;
#[cfg(windows)]
const CONTROL_C_EXIT: u32 = 0xC000_013A;
const UNICODE_SYMBOLS: &str = "◆■▲◇┌│└●○◻◼▪─╮├╯↑↓◒◐◓◑□";
const ADMIN_PASSWORD: &str = "nubes moradas sobre quito";
const OTHER_PASSWORD: &str = "otra clave distinta y larga";
const NEW_PASSWORD: &str = "faroles verdes junto al rio";
const POSTGRES_MARK: &str = "with_postgres";
const SITE_DOMAIN: &str = "repositorio.ejemplo.edu";
#[cfg(windows)]
const PROBE_VAR: &str = "ATENEO_TEST_CONSOLE_PROBE";
#[cfg(windows)]
const PROBE_MARK: &str = "modo-de-consola=";

const REMOVED_VARS: &[&str] = &[
    "ATENEO_CONFIG",
    "ATENEO_DOMAIN",
    "ATENEO_PORT",
    "ATENEO_DATA_DIR",
    "ATENEO_DATABASE_URL",
    "ATENEO_DATABASE_URL_FILE",
    "ATENEO_DATABASE_MAX_CONNECTIONS",
    "ATENEO_ASCII",
    "ATENEO_SITE_LANGUAGE",
    "ATENEO_TIMEZONE",
    "ATENEO_ADMIN_NAME",
    "ATENEO_ADMIN_EMAIL",
    "ATENEO_ADMIN_PASSWORD",
    "ATENEO_ADMIN_PASSWORD_FILE",
    "MSYSTEM",
    "NO_COLOR",
    "CLICOLOR",
    "CLICOLOR_FORCE",
    "FORCE_COLOR",
    "LC_ALL",
    "LC_CTYPE",
    "PGHOST",
    "PGPORT",
    "PGUSER",
];

struct Session {
    child: Box<dyn Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
    output: Receiver<Vec<u8>>,
    parser: vt100::Parser,
    raw: Vec<u8>,
    replies: usize,
    config: PathBuf,
    #[cfg(windows)]
    slave: Box<dyn portable_pty::SlavePty + Send>,
    #[cfg(unix)]
    master: Box<dyn portable_pty::MasterPty + Send>,
}

impl Session {
    fn start(name: &str, args: &[&str], vars: &[(&str, &str)]) -> Self {
        Self::open(name, args, vars, None)
    }

    fn start_installed(name: &str, args: &[&str], config_text: &str) -> Self {
        Self::open(name, args, &[], Some(config_text))
    }

    fn open(name: &str, args: &[&str], vars: &[(&str, &str)], config_text: Option<&str>) -> Self {
        let pair = portable_pty::native_pty_system()
            .openpty(PtySize {
                rows: ROWS,
                cols: COLS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let config =
            std::env::temp_dir().join(format!("ateneo-consola-{}-{name}.toml", std::process::id()));
        let _ = std::fs::remove_file(&config);
        if let Some(text) = config_text {
            std::fs::write(&config, text).unwrap();
        }

        let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_ateneo"));
        command.args(args);
        command.cwd(std::env::temp_dir());
        for var in REMOVED_VARS {
            command.env_remove(var);
        }
        command.env("TERM", "xterm-256color");
        command.env("LANG", "C.UTF-8");
        command.env("ATENEO_CONFIG", &config);
        for (key, value) in vars {
            command.env(key, value);
        }

        let child = pair.slave.spawn_command(command).unwrap();
        let mut reader = pair.master.try_clone_reader().unwrap();
        let writer = pair.master.take_writer().unwrap();
        let (sender, output) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        let _ = sender.send(buffer[..read].to_vec());
                    }
                }
            }
        });

        Self {
            child,
            writer,
            output,
            parser: vt100::Parser::new(
                NonZeroU16::new(ROWS).unwrap(),
                NonZeroU16::new(COLS).unwrap(),
                0,
            ),
            raw: Vec::new(),
            replies: 0,
            config,
            #[cfg(windows)]
            slave: pair.slave,
            #[cfg(unix)]
            master: pair.master,
        }
    }

    fn pump(&mut self, timeout: Duration) -> bool {
        match self.output.recv_timeout(timeout) {
            Ok(chunk) => {
                self.parser.process(&chunk);
                self.raw.extend_from_slice(&chunk);
                self.answer_cursor_queries();
                true
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => false,
        }
    }

    fn answer_cursor_queries(&mut self) {
        let queries = self
            .raw
            .windows(CURSOR_QUERY.len())
            .filter(|window| *window == CURSOR_QUERY)
            .count();
        while self.replies < queries {
            self.send(CURSOR_REPLY);
            self.replies += 1;
        }
    }

    fn settle(&mut self) {
        while self.pump(QUIET) {}
    }

    fn contents(&self) -> String {
        self.parser.screen().contents()
    }

    fn wait_for_any(&mut self, texts: &[&str]) -> usize {
        let deadline = Instant::now() + WAIT;
        loop {
            let screen = self.contents();
            if let Some(found) = texts.iter().position(|text| screen.contains(text)) {
                self.settle();
                return found;
            }
            assert!(
                Instant::now() <= deadline,
                "no apareció ninguno de {texts:?}. Pantalla:\n{screen}"
            );
            self.pump(Duration::from_millis(100));
        }
    }

    fn wait_for(&mut self, text: &str) {
        self.wait_for_any(&[text]);
    }

    fn send(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).unwrap();
        self.writer.flush().unwrap();
    }

    fn type_line(&mut self, text: &str) {
        self.send(format!("{text}\r").as_bytes());
    }

    fn finish(&mut self) -> ExitStatus {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                self.settle();
                return status;
            }
            if Instant::now() > deadline {
                let _ = self.child.kill();
                panic!("ateneo no terminó. Pantalla:\n{}", self.contents());
            }
            self.pump(Duration::from_millis(100));
        }
    }

    fn cells(&self) -> Vec<vt100::Cell> {
        let screen = self.parser.screen();
        (0..ROWS)
            .flat_map(|row| (0..COLS).filter_map(move |col| screen.cell(row, col).cloned()))
            .filter(vt100::Cell::has_contents)
            .collect()
    }

    fn has_colors(&self) -> bool {
        self.cells().iter().any(|cell| {
            cell.fgcolor() != vt100::Color::Default || cell.bgcolor() != vt100::Color::Default
        })
    }

    fn has_styles(&self) -> bool {
        self.cells().iter().any(|cell| {
            cell.fgcolor() != vt100::Color::Default
                || cell.bgcolor() != vt100::Color::Default
                || cell.bold()
                || cell.dim()
                || cell.italic()
                || cell.underline()
                || cell.inverse()
        })
    }

    fn reach_password_by_line(&mut self) {
        if self.wait_for_any(&["Servidor PostgreSQL", "Servidor ["]) == 0 {
            self.type_line("1");
        } else {
            self.type_line("");
            self.wait_for("Puerto [");
            self.type_line("");
        }
        self.wait_for("Usuario [");
        self.type_line("");
        self.wait_for("Contraseña: ");
    }

    #[cfg(unix)]
    fn echo_is_on(&self) -> bool {
        use nix::sys::termios::LocalFlags;

        let flags = self
            .master
            .get_termios()
            .expect("no se pudo leer la configuración de la terminal")
            .local_flags
            .bits();
        assert!(
            (flags & LocalFlags::ICANON.bits()) == LocalFlags::ICANON.bits(),
            "{flags:#x}"
        );
        (flags & LocalFlags::ECHO.bits()) == LocalFlags::ECHO.bits()
    }

    #[cfg(windows)]
    fn echo_is_on(&mut self) -> bool {
        use windows_sys::Win32::System::Console::{ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT};

        let mut probe = CommandBuilder::new(std::env::current_exe().unwrap());
        probe.args([
            "sonda_modo_de_consola",
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ]);
        probe.env(PROBE_VAR, "1");
        let mut child = self.slave.spawn_command(probe).unwrap();
        let status = child.wait().unwrap();
        self.settle();
        assert!(status.success(), "la sonda falló");
        let screen = self.contents();
        let start = screen
            .find(PROBE_MARK)
            .expect("la sonda no escribió el modo")
            + PROBE_MARK.len();
        let digits: String = screen[start..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let mode: u32 = digits.parse().unwrap();
        mode & ENABLE_ECHO_INPUT != 0 && mode & ENABLE_LINE_INPUT != 0
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = std::fs::remove_file(&self.config);
    }
}

#[cfg(unix)]
fn has_sgr(bytes: &[u8]) -> bool {
    bytes.windows(2).enumerate().any(|(start, pair)| {
        pair == b"\x1b["
            && bytes[start + 2..]
                .iter()
                .find(|byte| !(byte.is_ascii_digit() || **byte == b';'))
                == Some(&b'm')
    })
}

fn foreign_symbols(screen: &str) -> String {
    screen
        .chars()
        .filter(|c| !c.is_ascii() && !c.is_alphabetic() && !"¿¡«»…".contains(*c))
        .collect()
}

fn password(url: &str) -> &str {
    let userinfo = url.split_once("://").unwrap().1.split_once('@').unwrap().0;
    let password = userinfo.split_once(':').unwrap().1;
    assert!(!password.is_empty());
    password
}

async fn database_url(pool: &PgPool) -> String {
    let base = std::env::var("DATABASE_URL").unwrap();
    let name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(pool)
        .await
        .unwrap();
    let cut = base.rfind('/').unwrap();
    format!("{}/{name}", &base[..cut])
}

async fn installed_site(pool: &PgPool, first_admin: Option<&str>) -> String {
    ateneo_core::db::migrate(pool).await.unwrap();
    let answers = Install {
        domain: SITE_DOMAIN.into(),
        database: DatabaseSource::File,
        site_language: "es".into(),
        timezone: "UTC".into(),
        timezone_pending: false,
    };
    let account = match first_admin {
        Some(email) => {
            let new = NewAdmin {
                display_name: "Primera Persona",
                email,
                password: &Password::new(ADMIN_PASSWORD),
            };
            Some(admin::prepare(&new, SITE_DOMAIN).await.unwrap().unwrap())
        }
        None => None,
    };
    let now = OffsetDateTime::now_utc();
    install::save(pool, &answers, account.as_ref(), &Registry::default(), now)
        .await
        .unwrap();
    NewConfig {
        domain: SITE_DOMAIN.into(),
        database_url: Some(database_url(pool).await),
    }
    .to_toml()
}

async fn count_users(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn add_super_admin(pool: &PgPool, name: &str, email: &str) {
    let new = NewAdmin {
        display_name: name,
        email,
        password: &Password::new(ADMIN_PASSWORD),
    };
    let account = admin::prepare(&new, SITE_DOMAIN).await.unwrap().unwrap();
    admin::create_super_admin(pool, &account, OffsetDateTime::now_utc())
        .await
        .unwrap();
}

async fn has_password(pool: &PgPool, email: &str, password: &str) -> bool {
    let hash: String = sqlx::query_scalar(
        "SELECT u.password_hash FROM users u \
         JOIN user_emails e ON e.user_id = u.id WHERE e.email = $1",
    )
    .bind(email)
    .fetch_one(pool)
    .await
    .unwrap();
    matches!(
        hashing::verify(password, Some(&hash)).await.unwrap(),
        Verification::Verified { .. }
    )
}

fn postgres_mark_problems(source: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let mut uses_postgres = false;
    for line in source.lines().map(str::trim_start) {
        if line.starts_with("#[sqlx::test") {
            uses_postgres = true;
            continue;
        }
        let Some(rest) = line
            .strip_prefix("async fn ")
            .or_else(|| line.strip_prefix("fn "))
        else {
            continue;
        };
        let name = rest
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .next()
            .unwrap_or_default();
        let marked = name.contains(POSTGRES_MARK);
        if uses_postgres && !marked {
            problems.push(format!(
                "{name} usa PostgreSQL: agrega {POSTGRES_MARK} al nombre para que los trabajos sin PostgreSQL la salten"
            ));
        } else if marked && !uses_postgres {
            problems.push(format!(
                "{name} lleva {POSTGRES_MARK} en el nombre pero no es #[sqlx::test]"
            ));
        }
        uses_postgres = false;
    }
    problems
}

#[test]
fn postgres_tests_carry_the_mark() {
    let problems = postgres_mark_problems(include_str!("consola.rs"));

    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_mark_check_reads_attributes_on_separate_lines() {
    let sample = [
        "#[sqlx::test(migrations = false)]",
        "#[ignore = \"usa PostgreSQL\"]",
        "async fn installs_with_postgres(pool: PgPool) {}",
        "#[sqlx::test(migrations = false)]",
        "#[ignore = \"usa PostgreSQL\"]",
        "async fn forgot_the_mark(pool: PgPool) {}",
        "#[test]",
        "#[ignore = \"sin PostgreSQL\"]",
        "fn wrongly_with_postgres() {}",
        "#[cfg(windows)]",
        "#[test]",
        "fn plain_test() {}",
        "    fn helper_in_an_impl(&self) {}",
    ]
    .join("\n");

    let problems = postgres_mark_problems(&sample);

    assert_eq!(problems.len(), 2, "{problems:#?}");
    assert!(problems[0].starts_with("forgot_the_mark usa PostgreSQL"));
    assert!(problems[1].starts_with("wrongly_with_postgres lleva with_postgres"));
}

#[test]
#[ignore = "usa una terminal simulada; corre en el trabajo consola del CI"]
fn full_mode_draws_the_frame_with_colors() {
    let mut session = Session::start("completo", &["init"], &[]);

    session.wait_for("Idioma del instalador");
    assert!(session.contents().contains("Español"));
    assert!(!session.contents().contains("Escribir otro"));
    session.type_line("");
    session.wait_for("Dominio del repositorio");

    let screen = session.contents();
    assert!(screen.contains('┌'), "{screen}");
    assert!(screen.contains('◇'), "{screen}");
    assert!(session.has_colors(), "{screen}");

    session.send(b"\x03");
    let status = session.finish();
    assert!(!status.success());
    assert!(session.contents().contains("Cancelado. No se cambió nada."));
    assert!(!session.config.exists());
}

fn check_plain_mode(name: &str, args: &[&str], vars: &[(&str, &str)]) {
    let mut session = Session::start(name, args, vars);

    session.wait_for("Escribe el número de la opción");
    assert!(session.contents().contains("  1. Español"));
    assert!(!session.contents().contains("Escribir otro"));
    session.type_line("1");
    session.wait_for("Dominio del repositorio (por ejemplo");
    session.type_line("repositorio.ejemplo.edu");
    session.reach_password_by_line();
    session.type_line("");
    session.wait_for_any(&[
        "¿Qué quieres hacer?",
        "Nombre de la base de datos",
        "No se pudo ver la lista",
    ]);

    let screen = session.contents();
    assert!(
        screen.contains("Comprobando el usuario y la contraseña…"),
        "{screen}"
    );
    assert!(!session.has_styles(), "{screen}");
    assert_eq!(foreign_symbols(&screen), "", "{screen}");
    #[cfg(unix)]
    assert!(!has_sgr(&session.raw), "{screen}");
}

#[test]
#[ignore = "usa una terminal simulada; corre en el trabajo consola del CI"]
fn no_color_uses_plain_mode_with_numbered_choices() {
    check_plain_mode("no-color", &["init"], &[("NO_COLOR", "1")]);
}

#[test]
#[ignore = "usa una terminal simulada; corre en el trabajo consola del CI"]
fn plain_flag_uses_plain_mode_with_numbered_choices() {
    check_plain_mode("plain", &["init", "--plain"], &[]);
}

#[test]
#[ignore = "usa una terminal simulada; corre en el trabajo consola del CI"]
fn ascii_flag_draws_only_ascii_symbols() {
    let mut session = Session::start("ascii", &["init", "--ascii"], &[]);

    session.wait_for("Idioma del instalador");
    session.type_line("");
    session.wait_for("Dominio del repositorio");

    let screen = session.contents();
    assert!(screen.contains("+  Instalación de Ateneo"), "{screen}");
    assert!(
        !screen.chars().any(|c| UNICODE_SYMBOLS.contains(c)),
        "{screen}"
    );
    assert_eq!(foreign_symbols(&screen), "", "{screen}");
    assert!(session.has_colors(), "{screen}");
}

#[test]
#[ignore = "usa una terminal simulada; corre en el trabajo consola del CI"]
fn ctrl_c_on_the_plain_password_leaves_echo_on() {
    let mut session = Session::start("ctrl-c", &["init", "--plain"], &[]);

    session.wait_for("Escribe el número de la opción");
    session.type_line("1");
    session.wait_for("Dominio del repositorio (por ejemplo");
    session.type_line("repositorio.ejemplo.edu");
    session.reach_password_by_line();
    session.send(b"secreta");
    session.settle();
    session.send(b"\x03");
    let status = session.finish();

    let screen = session.contents();
    assert_eq!(status.signal(), None, "{screen}");
    assert_eq!(status.exit_code(), CANCELLED_CODE, "{screen}");
    assert!(screen.contains("Cancelado. No se cambió nada."), "{screen}");
    assert!(!screen.contains("secreta"), "{screen}");
    assert!(!session.config.exists());
    assert!(session.echo_is_on(), "{}", session.contents());
}

#[test]
#[ignore = "usa una terminal simulada; corre en el trabajo consola del CI"]
fn ctrl_c_on_a_plain_text_question_leaves_echo_on() {
    let mut session = Session::start("ctrl-c-texto", &["init", "--plain"], &[]);

    session.wait_for("Escribe el número de la opción");
    session.type_line("1");
    session.wait_for("Dominio del repositorio (por ejemplo");
    session.send(b"repositorio");
    session.settle();
    session.send(b"\x03");
    let status = session.finish();

    let screen = session.contents();
    assert!(!status.success(), "{screen}");
    #[cfg(unix)]
    assert!(status.signal().is_some(), "{screen}");
    #[cfg(windows)]
    assert_eq!(status.exit_code(), CONTROL_C_EXIT, "{screen}");
    assert!(!session.config.exists());
    assert!(session.echo_is_on(), "{}", session.contents());
}

#[cfg(windows)]
#[test]
#[ignore = "sonda que usan las pruebas de Ctrl+C"]
#[expect(unsafe_code, reason = "reads the console mode with GetConsoleMode")]
fn sonda_modo_de_consola() {
    use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE};

    if std::env::var_os(PROBE_VAR).is_none() {
        return;
    }
    let mut mode = 0;
    let read = unsafe { GetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), &raw mut mode) };
    assert_ne!(read, 0);
    println!("{PROBE_MARK}{mode}.");
}

#[sqlx::test(migrations = false)]
#[ignore = "usa una terminal simulada y PostgreSQL; corre en el trabajo consola del CI en Linux"]
async fn full_install_in_a_terminal_with_postgres(pool: PgPool) {
    let url = database_url(&pool).await;
    let mut session = Session::start("instalacion", &["init"], &[("ATENEO_DATABASE_URL", &url)]);

    session.wait_for("Idioma del instalador");
    session.type_line("");
    session.wait_for("Dominio del repositorio");
    session.type_line("repositorio.ejemplo.edu");
    session.wait_for("Nombre completo del super administrador");
    session.type_line("Ana Pérez");
    session.wait_for("Correo del super administrador");
    session.type_line("admin@ejemplo.edu");
    session.wait_for("Contraseña del super administrador");
    session.type_line("corta");
    session.wait_for("Debe tener al menos 15 caracteres.");
    session.settle();
    session.type_line(ADMIN_PASSWORD);
    session.wait_for("Repite la contraseña");
    session.type_line(OTHER_PASSWORD);
    session.wait_for("Las contraseñas no coinciden.");
    session.settle();
    session.type_line(ADMIN_PASSWORD);
    session.settle();
    session.type_line(ADMIN_PASSWORD);
    session.wait_for("Idioma principal del sitio");
    session.type_line("");
    session.wait_for("Zona horaria");
    if session.contents().contains("Escribir otro") {
        session.type_line("");
    } else {
        session.type_line("America/Guayaquil");
    }
    session.wait_for("¿Todo correcto?");
    assert!(
        session
            .contents()
            .contains("Super administrador: Ana Pérez (admin@ejemplo.edu)"),
        "{}",
        session.contents()
    );
    session.type_line("");
    session.wait_for("Listo: Ateneo quedó instalado con tu cuenta de super administrador.");
    let status = session.finish();

    let screen = session.contents();
    assert!(status.success(), "{screen}");
    assert!(
        screen.contains("Conexión a PostgreSQL correcta"),
        "{screen}"
    );
    assert!(screen.contains('◇'), "{screen}");
    assert!(session.has_colors(), "{screen}");
    let text = std::fs::read_to_string(&session.config).unwrap();
    assert!(text.contains("repositorio.ejemplo.edu"), "{text}");
    let secret = format!(":{}@", password(&url));
    let raw = String::from_utf8_lossy(&session.raw).into_owned();
    for shown in [&screen, &raw, &text] {
        assert!(!shown.contains(&secret), "{shown}");
        assert!(!shown.contains(&url), "{shown}");
        assert!(!shown.contains(ADMIN_PASSWORD), "{shown}");
        assert!(!shown.contains(OTHER_PASSWORD), "{shown}");
    }
    let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(applied > 0);
    let (name, state): (String, String) = sqlx::query_as(
        "SELECT u.display_name, (SELECT value #>> '{}' FROM settings WHERE key = 'site.state') \
         FROM users u JOIN user_emails e ON e.user_id = u.id WHERE e.email = 'admin@ejemplo.edu'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(name, "Ana Pérez");
    assert_eq!(state, "fresh");
}

#[sqlx::test(migrations = false)]
#[ignore = "usa una terminal simulada y PostgreSQL; corre en el trabajo consola del CI en Linux"]
async fn admin_create_in_a_terminal_with_postgres(pool: PgPool) {
    let config = installed_site(&pool, Some("primera@ejemplo.edu")).await;
    let mut session = Session::start_installed("admin-completo", &["admin", "create"], &config);

    session.wait_for("Ya hay 1 super administrador activo; esta será una cuenta de emergencia.");
    session.wait_for("Nombre completo del super administrador");
    session.type_line("Ana Pérez");
    session.wait_for("Correo del super administrador");
    session.type_line("nueva@ejemplo.edu");
    session.wait_for("Contraseña del super administrador");
    session.type_line(ADMIN_PASSWORD);
    session.wait_for("Repite la contraseña");
    session.type_line(OTHER_PASSWORD);
    session.wait_for("Las contraseñas no coinciden.");
    session.settle();
    session.type_line(ADMIN_PASSWORD);
    session.settle();
    session.type_line(ADMIN_PASSWORD);
    session.wait_for("¿Crear este super administrador?");
    assert!(
        session
            .contents()
            .contains("Super administrador: Ana Pérez (nueva@ejemplo.edu)"),
        "{}",
        session.contents()
    );
    session.send(b"y");
    session.wait_for("se creó la cuenta de super administrador nueva@ejemplo.edu");
    let status = session.finish();

    let screen = session.contents();
    let raw = String::from_utf8_lossy(&session.raw).into_owned();
    assert!(status.success(), "{screen}");
    for shown in [&screen, &raw] {
        assert!(!shown.contains(ADMIN_PASSWORD), "{shown}");
        assert!(!shown.contains(OTHER_PASSWORD), "{shown}");
    }
    assert_eq!(count_users(&pool).await, 2);
}

#[sqlx::test(migrations = false)]
#[ignore = "usa una terminal simulada y PostgreSQL; corre en el trabajo consola del CI en Linux"]
async fn admin_create_in_plain_mode_needs_an_explicit_yes_with_postgres(pool: PgPool) {
    let config = installed_site(&pool, None).await;
    let mut session =
        Session::start_installed("admin-sencillo", &["admin", "create", "--plain"], &config);

    session.wait_for("Nombre completo del super administrador (por ejemplo");
    session.type_line("Ana Pérez");
    session.wait_for("Correo del super administrador (por ejemplo");
    session.type_line("nueva@ejemplo.edu");
    session.wait_for("Contraseña del super administrador");
    session.type_line(ADMIN_PASSWORD);
    session.wait_for("Repite la contraseña");
    session.type_line(ADMIN_PASSWORD);
    session.wait_for("¿Crear este super administrador? (s/n) [n]:");
    assert!(
        session
            .contents()
            .contains("Super administrador: Ana Pérez (nueva@ejemplo.edu)"),
        "{}",
        session.contents()
    );
    session.type_line("n");
    session.wait_for("No se creó la cuenta.");
    let status = session.finish();

    let screen = session.contents();
    assert_eq!(status.exit_code(), CANCELLED_CODE, "{screen}");
    assert!(!screen.contains("Ya hay"), "{screen}");
    assert!(!screen.contains(ADMIN_PASSWORD), "{screen}");
    assert!(!session.has_styles(), "{screen}");
    assert_eq!(foreign_symbols(&screen), "", "{screen}");
    assert_eq!(count_users(&pool).await, 0);
}

#[sqlx::test(migrations = false)]
#[ignore = "usa una terminal simulada y PostgreSQL; corre en el trabajo consola del CI en Linux"]
async fn admin_create_in_ascii_cancels_on_ctrl_c_with_postgres(pool: PgPool) {
    let config = installed_site(&pool, None).await;
    let mut session =
        Session::start_installed("admin-ascii", &["admin", "create", "--ascii"], &config);

    session.wait_for("Nombre completo del super administrador");
    session.type_line("Ana Pérez");
    session.wait_for("Correo del super administrador");
    session.type_line("nueva@ejemplo.edu");
    session.wait_for("Contraseña del super administrador");
    session.send(ADMIN_PASSWORD.as_bytes());
    session.settle();
    session.send(b"\x03");
    let status = session.finish();

    let screen = session.contents();
    let raw = String::from_utf8_lossy(&session.raw).into_owned();
    assert_eq!(status.exit_code(), CANCELLED_CODE, "{screen}");
    assert!(screen.contains("Cancelado. No se cambió nada."), "{screen}");
    assert!(
        !screen.chars().any(|c| UNICODE_SYMBOLS.contains(c)),
        "{screen}"
    );
    assert_eq!(foreign_symbols(&screen), "", "{screen}");
    assert!(!raw.contains(ADMIN_PASSWORD), "{raw}");
    assert_eq!(count_users(&pool).await, 0);
}

#[sqlx::test(migrations = false)]
#[ignore = "usa una terminal simulada y PostgreSQL; corre en el trabajo consola del CI en Linux"]
async fn admin_reset_in_a_terminal_lists_the_super_admins_with_postgres(pool: PgPool) {
    let config = installed_site(&pool, Some("primera@ejemplo.edu")).await;
    add_super_admin(&pool, "Segunda Persona", "segunda@ejemplo.edu").await;
    let mut session = Session::start_installed("reset-completo", &["admin", "reset"], &config);

    session.wait_for("¿Qué cuenta quieres restablecer?");
    let screen = session.contents();
    assert!(
        screen.contains("Primera Persona (primera@ejemplo.edu)"),
        "{screen}"
    );
    assert!(screen.contains("sin verificación en dos pasos"), "{screen}");
    session.send(b"\x1b[B");
    session.settle();
    session.send(b"\r");
    session.wait_for("Nueva contraseña");
    session.type_line("corta");
    session.wait_for("Debe tener al menos 15 caracteres.");
    session.settle();
    session.type_line(NEW_PASSWORD);
    session.wait_for("Repite la contraseña");
    session.type_line(NEW_PASSWORD);
    session.wait_for("¿Restablecer esta cuenta?");
    let screen = session.contents();
    for expected in [
        "Se cambiará la contraseña de Segunda Persona (segunda@ejemplo.edu).",
        "No tiene verificación en dos pasos.",
        "No tiene sesiones abiertas.",
        "no se borrarán los intentos fallidos",
    ] {
        assert!(screen.contains(expected), "{expected}: {screen}");
    }
    session.send(b"y");
    session.wait_for("se restableció la cuenta segunda@ejemplo.edu");
    let status = session.finish();

    let screen = session.contents();
    let raw = String::from_utf8_lossy(&session.raw).into_owned();
    assert!(status.success(), "{screen}");
    assert!(
        screen.contains("No se borraron los intentos fallidos"),
        "{screen}"
    );
    for shown in [&screen, &raw] {
        assert!(!shown.contains(NEW_PASSWORD), "{shown}");
    }
    assert_eq!(std::fs::read_to_string(&session.config).unwrap(), config);
    assert!(has_password(&pool, "segunda@ejemplo.edu", NEW_PASSWORD).await);
    assert!(has_password(&pool, "primera@ejemplo.edu", ADMIN_PASSWORD).await);
}

#[sqlx::test(migrations = false)]
#[ignore = "usa una terminal simulada y PostgreSQL; corre en el trabajo consola del CI en Linux"]
async fn admin_reset_in_plain_mode_needs_an_explicit_yes_with_postgres(pool: PgPool) {
    let config = installed_site(&pool, Some("primera@ejemplo.edu")).await;
    let mut session = Session::start_installed(
        "reset-sencillo",
        &["admin", "reset", "PRIMERA@ejemplo.edu", "--plain"],
        &config,
    );

    session.wait_for("Nueva contraseña");
    session.type_line(NEW_PASSWORD);
    session.wait_for("Repite la contraseña");
    session.type_line(NEW_PASSWORD);
    session.wait_for("¿Restablecer esta cuenta? (s/n) [n]:");
    let screen = session.contents();
    assert!(
        screen.contains("Se cambiará la contraseña de Primera Persona (primera@ejemplo.edu)."),
        "{screen}"
    );
    assert!(
        screen.contains("no se borrarán los intentos fallidos"),
        "{screen}"
    );
    session.type_line("n");
    session.wait_for("No se cambió la cuenta.");
    let status = session.finish();

    let screen = session.contents();
    assert_eq!(status.exit_code(), CANCELLED_CODE, "{screen}");
    assert!(!screen.contains("Listo"), "{screen}");
    assert!(!screen.contains(NEW_PASSWORD), "{screen}");
    assert!(!session.has_styles(), "{screen}");
    assert_eq!(foreign_symbols(&screen), "", "{screen}");
    assert!(has_password(&pool, "primera@ejemplo.edu", ADMIN_PASSWORD).await);
}

#[sqlx::test(migrations = false)]
#[ignore = "usa una terminal simulada y PostgreSQL; corre en el trabajo consola del CI en Linux"]
async fn status_draws_the_marks_of_each_mode_with_postgres(pool: PgPool) {
    let config = installed_site(&pool, Some("primera@ejemplo.edu")).await;
    sqlx::query(
        "INSERT INTO jobs (kind, status, finished_at) VALUES ('text.extract', 'failed', now())",
    )
    .execute(&pool)
    .await
    .unwrap();

    for (name, args, bad, outside_ascii) in [
        ("status-full", &["status"][..], "✖", "✔·✖"),
        ("status-ascii", &["status", "--ascii"], "x", ""),
        ("status-plain", &["status", "--plain"], "x", ""),
    ] {
        let mut session = Session::start_installed(name, args, &config);
        let status = session.finish();

        let screen = session.contents();
        assert_eq!(status.exit_code(), 0, "{screen}");
        assert!(screen.contains(&format!("  {bad} Fallidas: 1")), "{screen}");
        assert!(
            screen.contains("Módulos: esta versión no trae ninguno"),
            "{screen}"
        );
        let symbols: BTreeSet<char> = foreign_symbols(&screen).chars().collect();
        assert_eq!(symbols, outside_ascii.chars().collect(), "{screen}");
        assert!(!session.has_styles(), "{screen}");
    }
}

#[sqlx::test(migrations = false)]
#[ignore = "usa una terminal simulada y PostgreSQL; corre en el trabajo consola del CI en Linux"]
async fn ctrl_c_on_the_admin_password_writes_nothing_with_postgres(pool: PgPool) {
    let url = database_url(&pool).await;
    let mut session = Session::start("ctrl-c-admin", &["init"], &[("ATENEO_DATABASE_URL", &url)]);

    session.wait_for("Idioma del instalador");
    session.type_line("");
    session.wait_for("Dominio del repositorio");
    session.type_line("repositorio.ejemplo.edu");
    session.wait_for("Nombre completo del super administrador");
    session.type_line("Ana Pérez");
    session.wait_for("Correo del super administrador");
    session.type_line("admin@ejemplo.edu");
    session.wait_for("Contraseña del super administrador");
    session.send(ADMIN_PASSWORD.as_bytes());
    session.settle();
    session.send(b"\x03");
    let status = session.finish();

    let screen = session.contents();
    let raw = String::from_utf8_lossy(&session.raw).into_owned();
    assert_eq!(status.exit_code(), CANCELLED_CODE, "{screen}");
    assert!(screen.contains("Cancelado. No se cambió nada."), "{screen}");
    assert!(!raw.contains(ADMIN_PASSWORD), "{raw}");
    assert!(!session.config.exists());
    let tables: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.tables WHERE table_name = 'users'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(tables, 0);
}
