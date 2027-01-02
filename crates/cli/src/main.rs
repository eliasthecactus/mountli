//! Mountli on the command line.

use std::{
    collections::BTreeMap,
    error::Error,
    io::{IsTerminal, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
    time::Duration,
};

use clap::{Args, Parser, Subcommand, ValueEnum};
#[cfg(windows)]
use mountli_cloudfiles as system;
use mountli_engine::{APP_ID, Engine, Place};
#[cfg(target_os = "linux")]
use mountli_fuse as system;
use mountli_web::{Options, Server};
use serde_json::{Value, json};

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
    /// Add a location, such as: mountli add Cloud webdav address=https://cloud.example.ch/remote.php/dav/files/anna user=anna
    Add {
        #[command(flatten)]
        data: Data,
        /// Its name, and the name of its folder
        name: String,
        /// webdav, sftp, ftp, smb, s3, azure, gcs, swift, seafile, koofr or pcloud, and with --browser also
        /// dropbox, googledrive or onedrive
        provider: String,
        /// How to reach it, each as name=value. The documentation lists the names for every provider
        #[arg(value_name = "NAME=VALUE")]
        options: Vec<String>,
        /// Sign in on the page of your Nextcloud, of Dropbox, Google or Microsoft, instead of typing a password
        #[arg(long)]
        browser: bool,
        /// The folder is encrypted as in Cryptomator: open it, or create it where nothing is yet. The password comes
        /// from the variable MOUNTLI_VAULT_PASSWORD or is asked for. With the option vault=rclone, it is encrypted as
        /// with rclone crypt, and a second password can come from MOUNTLI_VAULT_SALT
        #[arg(long, value_name = "open|create")]
        vault: Option<Vault>,
        /// Keep all files on this device as well. What is deleted on the server also goes here
        #[arg(long)]
        everything: bool,
        /// Never upload files and folders with this name, such as node_modules or '*.iso'. Can be given more than once
        #[arg(long, value_name = "PATTERN")]
        never: Vec<String>,
        /// Save mobile data: changes wait for a network that costs nothing, and only what you open is fetched
        #[arg(long)]
        save_money: bool,
        /// Never change anything on the server
        #[arg(long)]
        read_only: bool,
        /// Add it without trying whether it works
        #[arg(long)]
        untested: bool,
    },
    /// Remove a location from this device. The files on the server stay
    Remove {
        #[command(flatten)]
        data: Data,
        name: String,
        /// Also if changes are not on the server yet. They are lost then
        #[arg(long)]
        force: bool,
    },
    /// Write all locations into a file, for another computer
    Export {
        #[command(flatten)]
        data: Data,
        file: PathBuf,
        /// Also the logins, encrypted with a password that is asked for or comes from MOUNTLI_FILE_PASSWORD
        #[arg(long)]
        logins: bool,
    },
    /// Add all locations from such a file that are not here yet
    Import {
        #[command(flatten)]
        data: Data,
        file: PathBuf,
    },
    /// Show all locations as folders until Ctrl+C, without a window
    Run {
        #[command(flatten)]
        data: Data,
    },
    /// Open Mountli in a browser on this computer
    Serve {
        #[command(flatten)]
        data: Data,
        /// The port to listen on, 0 takes any free one
        #[arg(long, default_value_t = 8717, conflicts_with = "listen")]
        port: u16,
        #[command(flatten)]
        door: Door,
        /// Only the interface, for a computer where the folders are of no use
        #[arg(long)]
        no_folders: bool,
    },
    /// Set the password with which other devices open the interface in a browser
    Password {
        #[command(flatten)]
        data: Data,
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

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Vault {
    Open,
    Create,
}

/// How other devices get in. Without any of this, only this computer does.
#[derive(Args)]
struct Door {
    /// The address under which people open it, such as https://files.example.ch
    #[arg(long, value_name = "URL", env = "MOUNTLI_ADDRESS")]
    address: Option<String>,
    /// Listen for other computers as well, such as 0.0.0.0:8717
    #[arg(long, value_name = "IP:PORT", requires = "address")]
    listen: Option<SocketAddr>,
    /// The certificate for HTTPS, with everything that belongs to it, as a PEM file
    #[arg(long, value_name = "FILE", requires = "key")]
    certificate: Option<PathBuf>,
    /// The key of the certificate, as a PEM file
    #[arg(long, value_name = "FILE", requires = "certificate")]
    key: Option<PathBuf>,
    /// A proxy in front of Mountli takes care of HTTPS, and nobody gets past it
    #[arg(long, requires = "address", conflicts_with = "certificate")]
    proxy: bool,
    /// Show only this location, can be given more than once
    #[arg(long = "only", value_name = "NAME")]
    only: Vec<String>,
    /// Files can be seen and downloaded, and nothing can be changed
    #[arg(long)]
    read_only: bool,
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
        Ok(mountli_system::open(&self.dir()?)?)
    }

    /// Only to see how things are, without any folder.
    fn look(self) -> Result<Engine, Box<dyn Error>> {
        if self.examples {
            return self.open();
        }
        Ok(mountli_system::look(&self.dir()?)?)
    }

    fn dir(&self) -> Result<PathBuf, Box<dyn Error>> {
        let usual = || dirs::data_dir().map(|dir| dir.join(APP_ID));
        Ok(self.dir.clone().or_else(usual).ok_or("This system has no folder for data. Name one with --dir.")?)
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
        Command::Status { data, json } => status(&data.look()?, json),
        Command::Add {
            data,
            name,
            provider,
            options,
            browser,
            vault,
            everything,
            never,
            save_money,
            read_only,
            untested,
        } => {
            let engine = data.open()?.with_browser();
            // Whoever names a format has an encrypted folder.
            let vault = vault.or(options.iter().any(|option| option.starts_with("vault=")).then_some(Vault::Open));
            let rclone = options.iter().any(|option| option == OF_RCLONE);
            let vault = vault.map(|vault| Ok::<_, Box<dyn Error>>((vault, vault_passwords(vault, rclone)?)));
            let vault = vault.transpose()?;
            add(
                &engine, &name, &provider, &options, browser, vault, everything, &never, save_money, read_only,
                untested,
            )
        }
        Command::Export { data, file, logins } => export(&data.open()?, &file, logins),
        Command::Import { data, file } => import(&data.open()?, &file),
        Command::Remove { data, name, force } => remove(&data.open()?, &name, force),
        Command::Run { data } => keep_running(&data.open()?),
        Command::Serve { data, port, door, no_folders } => {
            let place = if data.examples { None } else { Some(data.dir()?) };
            let engine = match &place {
                None => Engine::with_examples()?,
                Some(place) if no_folders => mountli_system::look(place)?,
                Some(place) => mountli_system::open(place)?,
            };
            serve(engine, door.options(port, place))
        }
        Command::Password { data } => password(&data.dir()?),
        #[cfg(any(target_os = "linux", windows))]
        Command::Mount { data, address, folder, user } => mount(&data.dir()?, &address, &folder, &user),
        #[cfg(any(target_os = "linux", windows))]
        Command::Unmount { folder } => Ok(system::remove(&folder)?),
    }
}

fn status(engine: &Engine, json: bool) -> Result<(), Box<dyn Error>> {
    engine.start()?;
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
            Place::Sending if location.waiting.saving => {
                format!("{} waiting for a network that costs nothing", changes(location.waiting.changes))
            }
            Place::Sending => format!("{} on the way to the server", changes(location.waiting.changes)),
            Place::Server => "everything is on the server".to_owned(),
            Place::Conflict => format!("{} changed in two places", files(location.conflicts.len() as u32)),
            Place::Unreachable => format!("not reachable, {} waiting", changes(location.waiting.changes)),
        };
        println!("{:width$}  {state}", location.name);
    }
    Ok(())
}

fn files(count: u32) -> String {
    if count == 1 { "1 file".to_owned() } else { format!("{count} files") }
}

fn changes(count: u32) -> String {
    if count == 1 { "1 change".to_owned() } else { format!("{count} changes") }
}

/// Passwords never belong on a command line, where every program can read them.
fn secrets(provider: &str) -> Result<BTreeMap<String, String>, Box<dyn Error>> {
    if let Ok(password) = std::env::var("MOUNTLI_PASSWORD") {
        return Ok(BTreeMap::from([("password".to_owned(), password)]));
    }
    if !std::io::stdin().is_terminal() {
        let mut password = String::new();
        std::io::stdin().read_line(&mut password)?;
        return Ok(BTreeMap::from([("password".to_owned(), password.trim_end_matches(['\r', '\n']).to_owned())]));
    }
    let what = match provider {
        "s3" => "Secret key",
        "googledrive" => "Client secret",
        _ => "Password",
    };
    Ok(BTreeMap::from([("password".to_owned(), rpassword::prompt_password(format!("{what}: "))?)]))
}

/// The option for a folder in the format of rclone crypt.
const OF_RCLONE: &str = "vault=rclone";

/// The secrets of an encrypted folder. Only rclone knows a second password, and not every folder has one.
fn vault_passwords(vault: Vault, rclone: bool) -> Result<BTreeMap<String, String>, Box<dyn Error>> {
    let ask = |question: &str| -> Result<String, Box<dyn Error>> {
        let password = rpassword::prompt_password(question)?;
        // Nobody can bring back what was encrypted with a password that was mistyped.
        let again = vault == Vault::Create && !password.is_empty();
        if again && rpassword::prompt_password("The same password once more: ")? != password {
            return Err("The two passwords are not the same.".into());
        }
        Ok(password)
    };
    let (first, second) = (std::env::var("MOUNTLI_VAULT_PASSWORD").ok(), std::env::var("MOUNTLI_VAULT_SALT").ok());
    // A script that gives only the first one has no second one, and nobody is there to answer.
    let second = if rclone && first.is_none() { second } else { Some(second.unwrap_or_default()) };
    let first = first.map_or_else(|| ask("Password of the encrypted folder: "), Ok)?;
    let second = second.map_or_else(|| ask("Second password of rclone, empty if there is none: "), Ok)?;
    Ok(BTreeMap::from([("vault".to_owned(), first), ("vaultSalt".to_owned(), second)]))
}

#[expect(clippy::too_many_arguments)]
fn add(
    engine: &Engine,
    name: &str,
    provider: &str,
    options: &[String],
    browser: bool,
    vault: Option<(Vault, BTreeMap<String, String>)>,
    everything: bool,
    never: &[String],
    save_money: bool,
    read_only: bool,
    untested: bool,
) -> Result<(), Box<dyn Error>> {
    let mut given = BTreeMap::new();
    for option in options {
        let (name, value) = option.split_once('=').ok_or_else(|| format!("{option:?} is not name=value."))?;
        given.insert(name.to_owned(), value.to_owned());
    }
    // Google is the only one of them that wants a secret from a program.
    let mut secrets = match (browser, provider) {
        (true, "googledrive") => secrets(provider)?.into_values().map(|secret| ("client".to_owned(), secret)).collect(),
        (true, _) => BTreeMap::new(),
        (false, _) => secrets(provider)?,
    };
    // A key is a file, and its path may be given like everything else.
    if let Some(path) = given.remove("key") {
        secrets.insert("key".to_owned(), std::fs::read_to_string(path)?);
        if let Some(password) = secrets.remove("password") {
            secrets.insert("passphrase".to_owned(), password);
        }
    }
    let create = vault.as_ref().is_some_and(|(vault, _)| *vault == Vault::Create);
    secrets.extend(vault.into_iter().flat_map(|(_, passwords)| passwords));
    let mut form = json!({
        "name": name, "provider": provider, "options": given, "secrets": secrets, "readOnly": read_only,
        "never": never, "everything": everything, "saveMoney": save_money,
    });
    if browser {
        form["login"] = sign_in(engine, &form)?;
    }
    while !untested && let Err(error) = engine.call("location.test", json!({ "form": form })) {
        if error.code() == "vault-empty" && create {
            engine.call("vault.create", json!({ "form": form }))?;
            println!("The folder is encrypted now. Without the password, nobody can open these files again.");
            // rclone leaves no sign in an empty folder, so there is nothing to try.
            if options.iter().any(|option| option == OF_RCLONE) {
                break;
            }
            continue;
        }
        let Some(key) = error.detail() else { return Err(error.into()) };
        // The first time, only a person knows whether this is the right server.
        println!("The server shows this key:\n\n  {key}\n");
        if !std::io::stdin().is_terminal() {
            return Err("Add fingerprint=… with this key if it is the right one.".into());
        }
        print!("Is this the right server? Type yes: ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if answer.trim() != "yes" {
            return Err("Nothing was added.".into());
        }
        form["options"]["fingerprint"] = json!(key);
    }
    engine.call("location.add", json!({ "form": form }))?;
    println!("Added. It appears as a folder while Mountli runs.");
    Ok(())
}

/// Waits until somebody has agreed in a browser. Answers with the number of the login.
fn sign_in(engine: &Engine, form: &Value) -> Result<Value, Box<dyn Error>> {
    let begun = engine.call("login.begin", json!({ "form": form }))?;
    println!(
        "Open this address in your browser and agree there:\n\n  {}\n",
        begun["address"].as_str().unwrap_or_default()
    );
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let state = engine.call("login.state", json!({ "login": begun["login"] }))?;
        match state["state"].as_str() {
            Some("waiting") => {}
            Some("done") => return Ok(begun["login"].clone()),
            _ => return Err(state["problem"]["message"].as_str().unwrap_or("The login did not work.").into()),
        }
    }
}

fn remove(engine: &Engine, name: &str, force: bool) -> Result<(), Box<dyn Error>> {
    let locations = engine.overview()?.locations;
    let location = locations.iter().find(|location| location.name == name || location.id == name);
    let location = location.ok_or_else(|| format!("There is no location named {name:?}."))?;
    engine.call("location.remove", json!({ "id": location.id, "force": force }))?;
    println!("Removed. The files on the server are still there.");
    Ok(())
}

fn export(engine: &Engine, file: &Path, logins: bool) -> Result<(), Box<dyn Error>> {
    let password = match std::env::var("MOUNTLI_FILE_PASSWORD") {
        _ if !logins => None,
        Ok(password) => Some(password),
        Err(_) => {
            let password = rpassword::prompt_password("Password for the file: ")?;
            if rpassword::prompt_password("The same password once more: ")? != password {
                return Err("The two passwords are not the same.".into());
            }
            Some(password)
        }
    };
    let text = engine.call("locations.export", json!({ "password": password }))?;
    // Never over something else.
    let mut out = std::fs::File::create_new(file).map_err(|error| format!("{}: {error}", file.display()))?;
    out.write_all(text.as_str().unwrap_or_default().as_bytes())?;
    println!("Done. The other computer adds them with: mountli import {}", file.display());
    Ok(())
}

fn import(engine: &Engine, file: &Path) -> Result<(), Box<dyn Error>> {
    let text = std::fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
    let before = engine.overview()?.locations.len();
    let mut answer = engine.call("locations.import", json!({ "text": text }));
    if answer.as_ref().is_err_and(|error| error.code() == "file-password") {
        let password = match std::env::var("MOUNTLI_FILE_PASSWORD") {
            Ok(password) => password,
            Err(_) => rpassword::prompt_password("Password of the file: ")?,
        };
        answer = engine.call("locations.import", json!({ "text": text, "password": password }));
    }
    answer?;
    println!("{} locations are new here.", engine.overview()?.locations.len() - before);
    Ok(())
}

#[tokio::main]
async fn keep_running(engine: &Engine) -> Result<(), Box<dyn Error>> {
    tokio::task::block_in_place(|| engine.start())?;
    let mut running = 0;
    for location in engine.overview()?.locations {
        match (location.problem, location.folder) {
            (Some(problem), _) => eprintln!("{}: {}", location.name, problem.message),
            (None, Some(folder)) => {
                println!("{}: {folder}", location.name);
                running += 1;
            }
            (None, None) => println!("{}", location.name),
        }
    }
    println!("{running} folders are there. Ctrl+C stops Mountli.");
    stopped().await;
    tokio::task::block_in_place(|| engine.end());
    Ok(())
}

impl Door {
    fn options(self, port: u16, data: Option<PathBuf>) -> Options {
        Options {
            listen: self.listen.unwrap_or_else(|| Options::local(port).listen),
            address: self.address,
            certificate: self.certificate.zip(self.key),
            data,
            proxy: self.proxy,
            only: self.only,
            read_only: self.read_only,
        }
    }
}

fn password(data: &Path) -> Result<(), Box<dyn Error>> {
    let given = if std::io::stdin().is_terminal() {
        let first = rpassword::prompt_password("New password for the browser: ")?;
        if rpassword::prompt_password("The same again: ")? != first {
            return Err("These are two different passwords. Nothing has changed.".into());
        }
        first
    } else {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        line.trim_end_matches(['\r', '\n']).to_owned()
    };
    mountli_web::password::set(data, &given)?;
    println!("Done. Everybody has to sign in again with it.");
    Ok(())
}

#[tokio::main]
async fn serve(engine: Engine, options: Options) -> Result<(), Box<dyn Error>> {
    let (listen, public) = (options.listen, options.address.is_some());
    let server = Server::bind(Arc::new(engine), options).await.map_err(|error| match error.kind() {
        std::io::ErrorKind::Other => error.to_string(),
        _ => format!("Mountli cannot listen on {listen}: {error}"),
    })?;
    let engine = server.engine();
    std::thread::spawn(move || engine.start().inspect_err(|error| eprintln!("{error}")));
    let place = if public { "" } else { " on this computer" };
    println!("Open this address in a browser{place}:\n\n  {}\n\nCtrl+C stops it.", server.address());
    Ok(server.run(stopped()).await?)
}

/// Without a way to be stopped by hand, this waits until the process ends.
async fn stopped() {
    #[cfg(unix)]
    if let Ok(mut ended) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        // This is how a service is stopped.
        tokio::select! {
            _ = ended.recv() => return,
            Ok(()) = tokio::signal::ctrl_c() => return,
        }
    }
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
    let runtime = tokio::runtime::Handle::current();
    // Windows itself keeps what was read, so nothing more has to be stored.
    let options = if cfg!(windows) { (true, 0) } else { (false, mountli_files::Options::default().limit) };
    let options = mountli_files::Options { system_keeps: options.0, limit: options.1, ..Default::default() };
    let files = mountli_files::Files::open(&data, storage, options)?;
    #[cfg(target_os = "linux")]
    let mount = system::Mount::new(files, "Mountli", folder, false, runtime)?;
    #[cfg(windows)]
    let mount = system::Mount::new(files, "Mountli", folder, runtime)?;
    println!("Your files are in {}\n\nCtrl+C stops it.", folder.display());
    stopped().await;
    Ok(tokio::task::spawn_blocking(|| mount.end()).await??)
}
