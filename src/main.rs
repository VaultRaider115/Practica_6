use bluer::{
    Address, InvalidAddress,
    rfcomm::{SocketAddr, Stream},
};
use crossterm::event::KeyCode;
use practica_5::{
    app::*,
    bluetooth::{Adaptador, BluetoothConnection},
    cli::{Command, Param},
    config::{
        Config,
        config::{ConfigError, from_env},
        database,
        security::{Argon2IdError, EncryptionError, HMACError, aes::AES_KEY, hmac::HMAC_KEY},
    },
    motor::{MotorCommand, MotorControl},
    storage::{self, StorageError},
    tui::{Tui, events::InputHandler},
};

use clap::Parser;
use std::{
    str::FromStr,
    time::{Duration, Instant},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Error en el driver")]
    Bluer(#[from] bluer::Error),

    #[error("Error en el parser")]
    Parser(#[from] InvalidAddress),

    #[error("Error de entrada/salida")]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    App(#[from] AppError),

    #[error(transparent)]
    Config(#[from] ConfigError),

    #[error(transparent)]
    AES(#[from] EncryptionError),

    #[error(transparent)]
    Argon(#[from] Argon2IdError),

    #[error(transparent)]
    HMAC(#[from] HMACError),

    #[error(transparent)]
    SQLx(#[from] sqlx::Error),

    #[error(transparent)]
    Storage(#[from] StorageError),
}

pub enum Action {
    Command(MotorCommand),
    Control(MotorControl),
    Table,
    Quit,
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    let _ = &*HMAC_KEY;
    let _ = &*AES_KEY;

    let config: Config = from_env()?;
    let pool = database::create_pool(&config).await?;
    let params = Param::parse();
    match params.command {
        Command::Scan => {
            let adaptador = Adaptador::new().await?;
            adaptador.start_discover().await?;
        }
        Command::Connect {
            mac,
            email,
            password,
        } => {
            let address = Address::from_str(&mac)?;
            // Se autentica antes de abrir Bluetooth y la TUI: así el error sale en la terminal normal.
            let user_id = storage::login(&pool, &email, &password).await?;
            let (tx, rx, task) = App::initialize_bluetooth(BluetoothConnection::new(
                Stream::connect(SocketAddr::new(address, 1)).await?,
            ));
            let mut app = App::new(tx, rx, task);
            let mut tui = Tui::new()?;
            tui.init()?;
            let mut last_update = Instant::now();
            let mut timer = tokio::time::interval(Duration::from_millis(100));
            let mut input = InputHandler::default();
            let mut link_down = false;
            loop {
                tokio::select! {
                    _ = timer.tick() => {
                        let elapsed = last_update.elapsed();
                        match app.receive_status() {
                            Ok(Some(record)) => {
                                match storage::save_move(&pool, &user_id, &record).await {
                                    Ok(()) => {} // ya quedó guardado en motor
                                    Err(e) => log_error(&pool, "save_move", &e).await,
                                }
                            }
                            Ok(None) => {}
                            // Canal cerrado: el error se repite en cada tick, solo se registra la primera vez.
                            Err(e @ AppError::Recv(_)) => {
                                if !link_down {
                                    link_down = true;
                                    log_error(&pool, "receive_status", &e).await;
                                }
                            }
                            Err(e) => log_error(&pool, "receive_status", &e).await,
                        }

                        #[allow(clippy::collapsible_if)]
                        if app.is_initialized() {
                            if let Err(e) = app.update_consumption(elapsed) {
                                log_error(&pool, "update_consumption", &e).await;
                            }
                        }
                        if let Err(e) = tui.draw(&app) {
                            log_error(&pool, "draw", &e).await;
                        }
                        last_update = Instant::now();
                    }

                    event = input.next_event() => {
                        match event {
                            Ok(Some(key)) => {
                                let action = match key.code {
                                    KeyCode::Char('a') => Some(Action::Command(MotorCommand::SimpleLeft)),
                                    KeyCode::Char('b') => Some(Action::Command(MotorCommand::SimpleRight)),
                                    KeyCode::Char('c') => Some(Action::Command(MotorCommand::HalfStepLeft)),
                                    KeyCode::Char('d') => Some(Action::Command(MotorCommand::HalfStepRight)),
                                    KeyCode::Char('e') => Some(Action::Command(MotorCommand::DoubleStepLeft)),
                                    KeyCode::Char('f') => Some(Action::Command(MotorCommand::DoubleStepRight)),
                                    KeyCode::Char('x') => Some(Action::Control(MotorControl::Stop)),
                                    KeyCode::Char('m') => Some(Action::Table),
                                    KeyCode::Char('q') => Some(Action::Quit),
                                    _ => None,
                                };

                                match action {
                                    Some(Action::Command(command)) => {
                                        if let Err(e) = app.send_command(command).await {
                                            log_error(&pool, "send_command", &e).await;
                                        }
                                    }
                                    Some(Action::Control(command)) => match app.stop_motor(command).await {
                                        Ok(Some(record)) => {
                                            match storage::save_move(&pool, &user_id, &record).await {
                                                Ok(()) => {} // ya quedó guardado en motor
                                                Err(e) => log_error(&pool, "save_move", &e).await,
                                            }
                                        }
                                        Ok(None) => {}
                                        Err(e) => log_error(&pool, "stop_motor", &e).await,
                                    },
                                    Some(Action::Table) => {
                                        if app.table().is_some() {
                                            app.set_table(None);
                                        } else {
                                            match storage::list_motor(&pool, &user_id).await {
                                                Ok(rows) => app.set_table(Some(rows)),
                                                Err(e) => log_error(&pool, "list_motor", &e).await,
                                            }
                                        }
                                    }
                                    Some(Action::Quit) => break,
                                    None => {}
                                }
                            }
                            Ok(None) => {}
                            // Sin entrada ya no se puede controlar el motor; seguir solo repetiría el error sin parar.
                            Err(e) => {
                                log_error(&pool, "next_event", &e).await;
                                break;
                            }
                        }
                    }
                }
            }
            if let Err(e) = app.shutdown().await {
                log_error(&pool, "shutdown", &e).await;
            }
            tui.restore()?;
        }

        Command::User {
            username,
            email,
            password,
        } => {
            storage::create_user(&pool, &username, &email, &password).await?;
            println!("Usuario {username} creado");
        }
    }
    Ok(())
}

async fn log_error(pool: &sqlx::PgPool, origin: &str, error: &dyn std::fmt::Display) {
    if storage::log_warning(pool, origin, &error.to_string())
        .await
        .is_err()
    {
        // La BD también falló: respaldo en archivo, para no perder el error.
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("errores.log")
        {
            let _ = writeln!(f, "{origin}: {error}");
        }
    }
}
