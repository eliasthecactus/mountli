//! Mountli on the command line.

use std::{error::Error, path::PathBuf, process::ExitCode, sync::Arc};

use clap::{Args, Parser, Subcommand};
#[cfg(windows)]
use mountli_cloudfiles as system;
use mountli_engine::{APP_ID, Engine, Place};
#[cfg(target_os = "linux")]
use mountli_fuse as system;
use mountli_web::Server;

/// Your servers and cloud storage as ordinary folders.
#[derive(Parser)]
#[command(name = "mountli", version, arg_required_else_help = true)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show your locations and what is on its way
    Status {
        #[command(flatten)]
        data: Data,
        /// Print JSON, for scripts
        #[arg(long)]
        json: bool,
    },
    /// Open Mountli in a browser on this computer
    Serve {
        #[command(flatten)]
        data: Data,
        /// The port to listen on, 0 takes any free one
        #[arg(long, default_value_t = 8717)]
        port: u16,
    },
    /// Show a WebDAV server as a folder
    #[cfg(any(target_os = "linux", windows))]
    Mount {
        #[command(flatten)]
        data: Data,
        /// The address of the server, such as https://cloud.example.ch/remote.php/dav/files/anna
        address: String,
        /// The folder that shows the files
        folder: PathBuf,
        /// The user name. The password comes from the variable MOUNTLI_PASSWORD
        #[arg(long, default_value = "")]
        user: String,
    },
    /// Take such a folder away again
    #[cfg(any(target_os = "linux", windows))]
    Unmount { folder: PathBuf },
}

#[derive(Args)]
struct Data {
    /// The folder with Mountli's data, instead of the usual one
    #[arg(long, value_name = "FOLDER", env = "MOUNTLI_DIR")]
    dir: Option<PathBuf>,
    /// Use made-up locations and store nothing
    #[arg(long)]
    examples: bool,
}

impl Data {
    fn open(self) -> Result<Engine, Box<dyn Error>> {
        if self.examples {
            return Ok(Engine::with_examples()?);
        }
        Ok(Engine::open(&self.dir()?)?)
    }

    fn dir(self) -> Result<PathBuf, Box<dyn Error>> {
        let usual = || dirs::data_dir().map(|dir| dir.join(APP_ID));
        Ok(self.dir.or_else(usual).ok_or("This system has no folder for data. Name one with --dir.")?)
    }
}

fn main() -> ExitCode {
    let filter = tracing_subscriber::EnvFilter::try_from_env("MOUNTLI_LOG").unwrap_or_else(|_| "warn".into());
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn Error>> {
    match cli.command {
        Command::Status { data, json } => status(&data.open()?, json),
        Command::Serve { data, port } => serve(data.open()?, port),
        #[cfg(any(target_os = "linux", windows))]
        Command::Mount { data, address, folder, user } => mount(&data.dir()?, &address, &folder, &user),
        #[cfg(any(target_os = "linux", windows))]
        Command::Unmount { folder } => Ok(system::remove(&folder)?),
    }
}

fn status(engine: &Engine, json: bool) -> Result<(), Box<dyn Error>> {
    let overview = engine.overview()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&overview.locations)?);
        return Ok(());
    }
    if overview.locations.is_empty() {
        println!("No locations yet.");
    }
    let width = overview.locations.iter().map(|location| location.name.chars().count()).max().unwrap_or_default();
    for location in overview.locations {
        let state = match location.place {
            Place::Both => "everything saved".to_owned(),
            Place::Sending => format!("{} on the way to the server", files(location.waiting.files)),
            Place::Server => "everything is on the server".to_owned(),
            Place::Conflict => format!("{} changed in two places", files(location.conflicts)),
            Place::Unreachable => format!("not reachable, {} waiting", files(location.waiting.files)),
        };
        println!("{:width$}  {state}", location.name);
    }
    Ok(())
}

fn files(count: u32) -> String {
    if count == 1 { "1 file".to_owned() } else { format!("{count} files") }
}

#[tokio::main]
async fn serve(engine: Engine, port: u16) -> Result<(), Box<dyn Error>> {
    let server =
        Server::bind(Arc::new(engine), port).await.map_err(|e| format!("Mountli cannot listen on port {port}: {e}"))?;
    println!("Open this address in a browser on this computer:\n\n  {}\n\nCtrl+C stops it.", server.address());
    Ok(server.run(stopped()).await?)
}

/// Without a way to be stopped by hand, this waits until the process ends.
async fn stopped() {
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// A short name for the data of one address and user, always the same (FNV-1a).
#[cfg(any(target_os = "linux", windows))]
fn number(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |number, byte| (number ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3))
}

#[cfg(any(target_os = "linux", windows))]
#[tokio::main]
async fn mount(
    data: &std::path::Path,
    address: &str,
    folder: &std::path::Path,
    user: &str,
) -> Result<(), Box<dyn Error>> {
    let password = std::env::var("MOUNTLI_PASSWORD").unwrap_or_default();
    let storage = {
        use mountli_storage::{Provider, Secrets, Storage, Target};
        let target = Target::new(Provider::WebDav, &[("address", address), ("user", user)]);
        Storage::new(&target, &Secrets::password(&password))?
    };
    // A wrong address or login is said here, not later by an empty folder. Without a network, what is here is enough.
    let data = data.join("mounts").join(format!("{:016x}", number(&format!("{user}@{address}"))));
    match storage.list("/").await {
        Err(mountli_storage::Error::Unreachable(why)) if data.exists() => {
            eprintln!("The server does not answer: {why}")
        }
        answer => drop(answer?),
    }
    let files = mountli_files::Files::open(&data, storage, mountli_files::Options::default())?;
    let mount = system::Mount::new(files, "Mountli", folder, tokio::runtime::Handle::current())?;
    println!("Your files are in {}\n\nCtrl+C stops it.", folder.display());
    stopped().await;
    Ok(tokio::task::spawn_blocking(|| mount.end()).await??)
}
