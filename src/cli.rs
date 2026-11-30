use clap::{Parser, Subcommand};

#[derive(Subcommand)]
pub enum Command {
    Scan,
    Connect {
        mac: String,
        email: String,
        password: String,
    },
    User {
        username: String,
        email: String,
        password: String,
    },
}

#[derive(Parser)]
pub struct Param {
    #[command(subcommand)]
    pub command: Command,
}
