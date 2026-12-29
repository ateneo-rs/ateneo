// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

mod admin;
mod cli;
mod config_cmd;
mod exit;
mod i18n;
mod init;
mod modules;
mod overview;
mod prompt;
mod status;
mod terminal;

use std::process::ExitCode;

use clap::ArgMatches;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let console = terminal::open();
    let mut command = cli::command();
    let matches = match command.try_get_matches_from_mut(std::env::args_os()) {
        Ok(matches) => matches,
        Err(err) => {
            let _ = err.print();
            #[cfg(windows)]
            drop(console);
            return ExitCode::from(u8::try_from(err.exit_code()).unwrap_or(1));
        }
    };
    let _terminal = terminal::setup(
        console,
        terminal::Options {
            plain: flag(&matches, cli::PLAIN),
            ascii: flag(&matches, cli::ASCII)
                || std::env::var(cli::ENV_ASCII).is_ok_and(|value| value == "1"),
        },
    );
    exit::set_verbose(flag(&matches, cli::VERBOSE));

    let result = match matches.subcommand() {
        Some((cli::INIT, _)) => init::run().await,
        Some((cli::CONFIG, config)) => match config.subcommand() {
            Some((cli::SET, args)) => {
                let option = args
                    .get_one::<String>(cli::OPTION)
                    .map_or("", String::as_str);
                let value = args
                    .get_one::<String>(cli::VALUE)
                    .map_or("", String::as_str);
                config_cmd::set(option, value, args.get_flag(cli::YES)).await
            }
            _ => config_cmd::menu().await,
        },
        Some((cli::STATUS, _)) => status::run().await,
        Some((cli::ADMIN, group)) => match group.subcommand() {
            Some((cli::CREATE, _)) => admin::create().await,
            Some((cli::RESET, args)) => {
                let email = args.get_one::<String>(cli::EMAIL).map(String::as_str);
                admin::reset(email, args.get_flag(cli::YES)).await
            }
            _ => {
                if let Some(help) = command.find_subcommand_mut(cli::ADMIN) {
                    let _ = help.print_help();
                }
                Ok(())
            }
        },
        _ => {
            let _ = command.print_help();
            Ok(())
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(exit) => exit.report(),
    }
}

fn flag(matches: &ArgMatches, name: &str) -> bool {
    let mut current = Some(matches);
    while let Some(level) = current {
        if level.get_flag(name) {
            return true;
        }
        current = level.subcommand().map(|(_, sub)| sub);
    }
    false
}
