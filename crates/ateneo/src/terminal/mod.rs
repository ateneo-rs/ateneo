// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

mod theme;
#[cfg(windows)]
mod windows;

use std::io::{self, IsTerminal};
use std::sync::OnceLock;

use crate::i18n::tr;

#[cfg(windows)]
const ANCESTOR_LEVELS: usize = 5;
const ISE: &str = "powershell_ise.exe";
const WINRM: &str = "wsmprovhost.exe";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Full,
    Ascii,
    Plain,
    Automatic(Reason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Ise,
    WinRm,
    GitBash,
    NoTerminal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    pub mode: Mode,
    pub colors: bool,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "each field is an independent fact about the console"
)]
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub stdin: bool,
    pub stdout: bool,
    pub stderr: bool,
    pub no_color: bool,
    pub clicolor_off: bool,
    pub term_dumb: bool,
    pub force_color: bool,
    pub legacy_console: bool,
    pub unicode: bool,
    pub msystem: bool,
    pub ancestors: Vec<String>,
    pub plain: bool,
    pub ascii: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    pub plain: bool,
    pub ascii: bool,
}

pub fn decide(facts: &Facts) -> Decision {
    let mode = if !(facts.stdin && facts.stdout && facts.stderr) {
        Mode::Automatic(reason(facts))
    } else if facts.no_color
        || facts.term_dumb
        || facts.clicolor_off
        || facts.plain
        || facts.legacy_console
    {
        Mode::Plain
    } else if !facts.unicode || facts.ascii {
        Mode::Ascii
    } else {
        Mode::Full
    };
    let colors = match mode {
        Mode::Full | Mode::Ascii => true,
        Mode::Plain => false,
        Mode::Automatic(_) => facts.force_color && !facts.no_color && !facts.plain,
    };
    Decision { mode, colors }
}

fn reason(facts: &Facts) -> Reason {
    let has = |name: &str| {
        facts
            .ancestors
            .iter()
            .any(|ancestor| ancestor.eq_ignore_ascii_case(name))
    };
    if has(ISE) {
        Reason::Ise
    } else if has(WINRM) {
        Reason::WinRm
    } else if facts.msystem {
        Reason::GitBash
    } else {
        Reason::NoTerminal
    }
}

#[cfg(any(not(windows), test))]
fn locale_is_utf8(env: impl Fn(&str) -> Option<String>) -> bool {
    if env("TERM").as_deref() == Some("linux") {
        return false;
    }
    let Some(locale) = ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .filter_map(&env)
        .find(|value| !value.is_empty())
    else {
        return false;
    };
    let charset = locale.split('@').next().unwrap_or_default();
    let lower = charset.to_ascii_lowercase();
    lower.ends_with("utf-8") || lower.ends_with("utf8")
}

fn non_empty(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| !value.is_empty())
}

static DECISION: OnceLock<Decision> = OnceLock::new();

pub fn decision() -> Decision {
    *DECISION.get_or_init(|| Decision {
        mode: Mode::Automatic(Reason::NoTerminal),
        colors: false,
    })
}

pub fn mode() -> Mode {
    decision().mode
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marks {
    pub good: &'static str,
    pub bad: &'static str,
    pub neutral: &'static str,
}

pub fn marks() -> Marks {
    marks_for(mode())
}

fn marks_for(mode: Mode) -> Marks {
    match mode {
        Mode::Full => Marks {
            good: "✔",
            bad: "✖",
            neutral: "·",
        },
        Mode::Ascii | Mode::Plain | Mode::Automatic(_) => Marks {
            good: "+",
            bad: "x",
            neutral: "-",
        },
    }
}

pub fn is_interactive() -> bool {
    !matches!(mode(), Mode::Automatic(_))
}

pub fn allow_ctrl_c() {
    #[cfg(windows)]
    windows::restore_ctrl_c();
}

pub fn reason_message(reason: Reason, command: &str) -> Option<String> {
    let id = match reason {
        Reason::Ise => "no-terminal-ise",
        Reason::WinRm => "no-terminal-winrm",
        Reason::GitBash => "no-terminal-git-bash",
        Reason::NoTerminal => return None,
    };
    Some(tr(id, &[("command", command.to_string())]))
}

pub fn no_terminal_message(command: &str) -> Option<String> {
    match mode() {
        Mode::Automatic(reason) => reason_message(reason, command),
        _ => None,
    }
}

pub fn with_reason(command: &str, message: String) -> String {
    match no_terminal_message(command) {
        Some(reason) => format!("{reason}\n{message}"),
        None => message,
    }
}

pub struct Setup {
    #[cfg(windows)]
    restore: Vec<(windows_sys::Win32::Foundation::HANDLE, u32)>,
    #[cfg(windows)]
    relay: Option<windows::Relay>,
}

#[cfg_attr(not(windows), derive(Clone, Copy))]
pub struct Console {
    stdin: bool,
    stdout: bool,
    stderr: bool,
    #[cfg(windows)]
    ancestors: Vec<String>,
    #[cfg(windows)]
    relay: Option<windows::Relay>,
}

pub fn open() -> Console {
    let stdin = io::stdin().is_terminal();
    let stdout = io::stdout().is_terminal();
    let stderr = io::stderr().is_terminal();

    #[cfg(windows)]
    let ancestors = if stdin && stdout && stderr {
        Vec::new()
    } else {
        windows::ancestors(ANCESTOR_LEVELS)
    };
    #[cfg(windows)]
    let ise = decide(&Facts {
        stdin,
        stdout,
        stderr,
        ancestors: ancestors.clone(),
        ..Facts::default()
    })
    .mode
        == Mode::Automatic(Reason::Ise);

    Console {
        stdin,
        stdout,
        stderr,
        #[cfg(windows)]
        ancestors,
        #[cfg(windows)]
        relay: ise.then(windows::relay_to_ansi),
    }
}

pub fn setup(console: Console, options: Options) -> Setup {
    #[cfg(windows)]
    let virtual_terminal = windows::enable_virtual_terminal();

    let mut facts = Facts {
        stdin: console.stdin,
        stdout: console.stdout,
        stderr: console.stderr,
        no_color: anstyle_query::no_color(),
        clicolor_off: anstyle_query::clicolor() == Some(false),
        term_dumb: std::env::var_os("TERM").is_some_and(|term| term == "dumb"),
        force_color: anstyle_query::clicolor_force() || non_empty("FORCE_COLOR"),
        plain: options.plain,
        ascii: options.ascii,
        ..Facts::default()
    };
    let terminal = facts.stdin && facts.stdout && facts.stderr;

    #[cfg(windows)]
    {
        facts.legacy_console = virtual_terminal.failed;
        facts.msystem = std::env::var_os("MSYSTEM").is_some();
        facts.ancestors = console.ancestors;
        if terminal {
            facts.unicode = windows::console_font_is_truetype();
        }
    }
    #[cfg(not(windows))]
    if terminal {
        facts.unicode = locale_is_utf8(|name| std::env::var(name).ok());
    }

    let decision = decide(&facts);
    let _ = DECISION.set(decision);
    console::set_colors_enabled(decision.colors);
    console::set_colors_enabled_stderr(decision.colors);
    cliclack::set_theme(theme::AteneoTheme::new(match decision.mode {
        Mode::Full => &theme::UNICODE,
        _ => &theme::ASCII,
    }));

    Setup {
        #[cfg(windows)]
        restore: virtual_terminal.restore,
        #[cfg(windows)]
        relay: console.relay,
    }
}

#[cfg(windows)]
impl Drop for Setup {
    fn drop(&mut self) {
        windows::restore(&self.restore);
        drop(self.relay.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_full_mode_uses_marks_outside_ascii() {
        let is_ascii = |mode| {
            let marks = marks_for(mode);
            format!("{}{}{}", marks.good, marks.bad, marks.neutral).is_ascii()
        };

        assert!(!is_ascii(Mode::Full));
        for mode in [
            Mode::Ascii,
            Mode::Plain,
            Mode::Automatic(Reason::NoTerminal),
        ] {
            assert!(is_ascii(mode), "{mode:?}");
        }
    }

    fn terminal() -> Facts {
        Facts {
            stdin: true,
            stdout: true,
            stderr: true,
            unicode: true,
            ..Facts::default()
        }
    }

    fn piped() -> Facts {
        Facts {
            stdin: false,
            stdout: false,
            stderr: false,
            ..Facts::default()
        }
    }

    fn ancestors(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn decides_the_mode_in_the_documented_order() {
        let automatic = Mode::Automatic(Reason::NoTerminal);
        let rows: Vec<(&str, Facts, Mode, bool)> = vec![
            ("terminal completa", terminal(), Mode::Full, true),
            ("todo redirigido", piped(), automatic, false),
            (
                "stdin redirigido",
                Facts {
                    stdin: false,
                    ..terminal()
                },
                automatic,
                false,
            ),
            (
                "stdout redirigido",
                Facts {
                    stdout: false,
                    ..terminal()
                },
                automatic,
                false,
            ),
            (
                "stderr redirigido",
                Facts {
                    stderr: false,
                    ..terminal()
                },
                automatic,
                false,
            ),
            (
                "NO_COLOR",
                Facts {
                    no_color: true,
                    ..terminal()
                },
                Mode::Plain,
                false,
            ),
            (
                "TERM=dumb",
                Facts {
                    term_dumb: true,
                    ..terminal()
                },
                Mode::Plain,
                false,
            ),
            (
                "CLICOLOR=0",
                Facts {
                    clicolor_off: true,
                    ..terminal()
                },
                Mode::Plain,
                false,
            ),
            (
                "--plain",
                Facts {
                    plain: true,
                    ..terminal()
                },
                Mode::Plain,
                false,
            ),
            (
                "consola heredada",
                Facts {
                    legacy_console: true,
                    ..terminal()
                },
                Mode::Plain,
                false,
            ),
            (
                "consola heredada con --ascii",
                Facts {
                    legacy_console: true,
                    ascii: true,
                    ..terminal()
                },
                Mode::Plain,
                false,
            ),
            (
                "--plain gana a --ascii",
                Facts {
                    plain: true,
                    ascii: true,
                    ..terminal()
                },
                Mode::Plain,
                false,
            ),
            (
                "sin Unicode",
                Facts {
                    unicode: false,
                    ..terminal()
                },
                Mode::Ascii,
                true,
            ),
            (
                "--ascii",
                Facts {
                    ascii: true,
                    ..terminal()
                },
                Mode::Ascii,
                true,
            ),
            (
                "NO_COLOR vacío ya llega como falso",
                Facts {
                    no_color: false,
                    ..terminal()
                },
                Mode::Full,
                true,
            ),
            (
                "CLICOLOR_FORCE en una terminal no cambia nada",
                Facts {
                    force_color: true,
                    ..terminal()
                },
                Mode::Full,
                true,
            ),
            (
                "CLICOLOR_FORCE con salida redirigida enciende los colores",
                Facts {
                    force_color: true,
                    ..piped()
                },
                automatic,
                true,
            ),
            (
                "CLICOLOR_FORCE no pasa por encima de NO_COLOR",
                Facts {
                    force_color: true,
                    no_color: true,
                    ..piped()
                },
                automatic,
                false,
            ),
            (
                "CLICOLOR_FORCE no pasa por encima de --plain",
                Facts {
                    force_color: true,
                    plain: true,
                    ..piped()
                },
                automatic,
                false,
            ),
            (
                "CLICOLOR_FORCE no pasa por encima de NO_COLOR en una terminal",
                Facts {
                    force_color: true,
                    no_color: true,
                    ..terminal()
                },
                Mode::Plain,
                false,
            ),
            (
                "PowerShell ISE",
                Facts {
                    ancestors: ancestors(&["powershell.exe", "PowerShell_ISE.exe"]),
                    ..piped()
                },
                Mode::Automatic(Reason::Ise),
                false,
            ),
            (
                "ISE con npm en medio",
                Facts {
                    ancestors: ancestors(&["cmd.exe", "node.exe", "cmd.exe", "powershell_ise.exe"]),
                    ..piped()
                },
                Mode::Automatic(Reason::Ise),
                false,
            ),
            (
                "Enter-PSSession",
                Facts {
                    ancestors: ancestors(&["WSMPROVHOST.EXE"]),
                    ..piped()
                },
                Mode::Automatic(Reason::WinRm),
                false,
            ),
            (
                "Git Bash con mintty",
                Facts {
                    msystem: true,
                    ancestors: ancestors(&["bash.exe", "mintty.exe"]),
                    ..piped()
                },
                Mode::Automatic(Reason::GitBash),
                false,
            ),
            (
                "Git Bash con winpty es una terminal",
                Facts {
                    msystem: true,
                    ..terminal()
                },
                Mode::Full,
                true,
            ),
            (
                "ISE dentro de una terminal no importa",
                Facts {
                    ancestors: ancestors(&["powershell_ise.exe"]),
                    ..terminal()
                },
                Mode::Full,
                true,
            ),
            (
                "script con procesos comunes",
                Facts {
                    ancestors: ancestors(&["powershell.exe", "explorer.exe"]),
                    ..piped()
                },
                automatic,
                false,
            ),
        ];

        for (name, facts, mode, colors) in rows {
            assert_eq!(decide(&facts), Decision { mode, colors }, "{name}");
        }
    }

    #[test]
    fn each_reason_explains_what_to_do() {
        let ise = reason_message(Reason::Ise, "init").unwrap();
        assert!(ise.contains("ISE"));
        assert!(ise.contains("Windows Terminal"));
        assert!(ise.contains("`ateneo init`"));

        let winrm = reason_message(Reason::WinRm, "init").unwrap();
        assert!(winrm.contains("Enter-PSSession"));
        assert!(winrm.contains("SSH"));

        let git_bash = reason_message(Reason::GitBash, "config").unwrap();
        assert!(git_bash.contains("`winpty ateneo config`"));
        assert!(git_bash.contains("Windows Terminal"));

        assert_eq!(reason_message(Reason::NoTerminal, "init"), None);
    }

    #[test]
    fn reads_unicode_from_the_locale() {
        type Vars = &'static [(&'static str, &'static str)];
        let rows: &[(&str, Vars, bool)] = &[
            ("LANG UTF-8", &[("LANG", "es_EC.UTF-8")], true),
            ("LANG utf8", &[("LANG", "C.utf8")], true),
            (
                "LANG con modificador",
                &[("LANG", "de_DE.UTF-8@euro")],
                true,
            ),
            ("LANG latin1", &[("LANG", "es_EC.ISO-8859-1")], false),
            ("sin variables", &[], false),
            ("LANG=C", &[("LANG", "C")], false),
            (
                "LC_ALL gana a LANG",
                &[("LC_ALL", "C"), ("LANG", "es_EC.UTF-8")],
                false,
            ),
            (
                "LC_CTYPE gana a LANG",
                &[("LC_CTYPE", "es_EC.UTF-8"), ("LANG", "C")],
                true,
            ),
            (
                "LC_ALL vacío se salta",
                &[("LC_ALL", ""), ("LANG", "es_EC.UTF-8")],
                true,
            ),
            (
                "TERM=linux",
                &[("LANG", "es_EC.UTF-8"), ("TERM", "linux")],
                false,
            ),
        ];

        for (name, vars, expected) in rows {
            let env = |key: &str| {
                vars.iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| value.to_string())
            };
            assert_eq!(locale_is_utf8(env), *expected, "{name}");
        }
    }
}
