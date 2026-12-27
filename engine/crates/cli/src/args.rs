use anvil_lanes::Want;
use anvil_net::AllowHost;
use anvil_types::{Viewport, WaitUntil};
use std::ffi::OsString;
use std::path::PathBuf;

pub const DEFAULT_CDP_PORT: u16 = 9477;
pub const RESERVED_CHROME_PORT: u16 = 9222;
pub const DEFAULT_TIMEOUT_MS: u64 = 20_000;
const MAX_TIMEOUT_MS: u64 = 3_600_000;
const MAX_DIMENSION: f32 = 16_384.0;
const MAX_SCALE: f32 = 8.0;
const MAX_ALLOW_HOSTS: usize = 16;

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Page {
        kind: PageCmd,
        url: String,
        expr: Option<String>,
        opts: PageOptions,
    },
    Open {
        url: String,
        opts: OpenOptions,
    },
    Serve(ServeOptions),
    Mcp,
    Prove { quantity:u32, frames:bool, summary:bool },
    Run { input: String, web: bool, frames: bool, allow_hosts: Vec<AllowHost> },
    Doctor {
        json: bool,
    },
    Version,
    Help(Option<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageCmd {
    Html,
    Text,
    Markdown,
    Links,
    Tables,
    Snapshot,
    Screenshot,
    Eval,
}

impl PageCmd {
    pub fn as_str(self) -> &'static str {
        match self {
            PageCmd::Html => "html",
            PageCmd::Text => "text",
            PageCmd::Markdown => "markdown",
            PageCmd::Links => "links",
            PageCmd::Tables => "tables",
            PageCmd::Snapshot => "snapshot",
            PageCmd::Screenshot => "screenshot",
            PageCmd::Eval => "eval",
        }
    }

    pub fn needs_images(self) -> bool {
        matches!(self, PageCmd::Screenshot)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PageOptions {
    pub output: Option<PathBuf>,
    pub viewport: Viewport,
    pub full_page: bool,
    pub wait: WaitUntil,
    pub timeout_ms: u64,
    pub scripts: bool,
    pub main_only: bool,
    pub proxy: Option<String>,
    pub allow_private: bool,
    pub allow_hosts: Vec<AllowHost>,
    pub user_agent: Option<String>,
    pub json: bool,
}

impl Default for PageOptions {
    fn default() -> Self {
        Self {
            output: None,
            viewport: Viewport::default(),
            full_page: false,
            wait: WaitUntil::Settled,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            scripts: true,
            main_only: false,
            proxy: None,
            allow_private: false,
            allow_hosts: Vec::new(),
            user_agent: None,
            json: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpenOptions {
    pub output: Option<PathBuf>,
    pub want: Option<Want>,
    pub must_contain: Vec<String>,
    pub timeout_ms: u64,
    pub lanes_file: Option<PathBuf>,
    pub json: bool,
}

impl Default for OpenOptions {
    fn default() -> Self {
        Self {
            output: None,
            want: None,
            must_contain: Vec::new(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            lanes_file: None,
            json: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeOptions {
    pub port: u16,
    pub token: Option<String>,
    /// Pages may reach this machine and the local network. Off: a page can then probe them.
    pub allow_private: bool,
    /// Private hosts pages may reach by name. Everything else on the local network stays closed.
    pub allow_hosts: Vec<AllowHost>,
    /// The only folder (with its subfolders) downloads may be written to. None: downloads are refused.
    pub downloads: Option<std::path::PathBuf>,
}

impl Default for ServeOptions {
    fn default() -> Self {
        Self {
            port: DEFAULT_CDP_PORT,
            token: None,
            allow_private: false,
            allow_hosts: Vec::new(),
            downloads: None,
        }
    }
}

/// What pages may reach beyond the public internet.
#[derive(Debug, Clone, Default)]
pub struct Reach {
    pub private: bool,
    pub hosts: Vec<AllowHost>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError {
    pub message: String,
}

impl UsageError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

pub fn parse_args<I>(args: I) -> Result<Command, UsageError>
where
    I: IntoIterator<Item = OsString>,
{
    let mut raw: Vec<String> = Vec::new();
    for item in args {
        match item.into_string() {
            Ok(s) => raw.push(s),
            Err(_) => {
                return Err(UsageError::new(
                    "An argument contains invalid text (not UTF-8). Re-run with plain UTF-8 arguments.",
                ));
            }
        }
    }

    // Drop argv[0] (program name).
    if !raw.is_empty() {
        raw.remove(0);
    }

    let Some(first) = raw.first().map(String::as_str) else {
        return Err(UsageError::new(
            "Missing command. Run `anvil --help` to see available commands.",
        ));
    };

    match first {
        "-h" | "--help" | "help" => Ok(Command::Help(raw.get(1).cloned())),
        "-V" | "--version" | "version" => {
            if raw.len() > 1 {
                return Err(UsageError::new(format!(
                    "`version` takes no extra arguments (got `{}`). Run `anvil version`.",
                    raw[1]
                )));
            }
            Ok(Command::Version)
        }
        "prove" | "demo" => {
            let summary=first=="demo";
            let (mut quantity,mut frames)=(None,false);
            for arg in &raw[1..] {
                match arg.as_str() {
                    "-h" | "--help" => return Ok(Command::Help(Some(first.into()))),
                    "--frames" if !frames && !summary=>frames=true,
                    x if quantity.is_none()=>quantity=Some(x.parse::<u32>().ok().filter(|v|(1..=23).contains(v)).ok_or_else(||UsageError::new("Choose 1 to 23 kits."))?),
                    _=>return Err(UsageError::new("Use anvil prove [1-23] [--frames]"))
                }
            }
            Ok(Command::Prove{quantity:quantity.unwrap_or(8),frames,summary})
        }
        "run" => {
            let (mut input,mut web,mut frames,mut allow_hosts) = (None, false, false, Vec::new());
            let args = &raw[1..];
            let mut i = 0;
            while i < args.len() {
                match args[i].as_str() {
                    "-h" | "--help" => return Ok(Command::Help(Some("run".into()))),
                    "--web" if !web => web = true,
                    "--frames" if !frames => frames = true,
                    a if is_allow_host(a) => take_allow_host(args, &mut i, &mut allow_hosts)?,
                    name if input.is_none() && (!name.starts_with('-') || name == "-") => input = Some(name.to_string()),
                    _ => return Err(UsageError::new("Use anvil run [--web [--allow-host HOST[:PORT]]] [--frames] FILE or -".to_string())),
                }
                i += 1;
            }
            if !web && !allow_hosts.is_empty() {
                return Err(UsageError::new("`--allow-host` needs `--web`. An offline workflow has no network."));
            }
            let input = input.ok_or_else(|| UsageError::new("Provide a workflow file or - for stdin.".to_string()))?;
            Ok(Command::Run { input, web, frames, allow_hosts })
        }
        "mcp" => {
            parse_empty_cmd("mcp", &raw[1..]).map(|()| Command::Mcp)
        }
        "doctor" => parse_doctor(&raw[1..]),
        "serve" => parse_serve(&raw[1..]).map(Command::Serve),
        "open" => parse_open(&raw[1..]),
        "html" => parse_page_cmd(PageCmd::Html, &raw[1..]),
        "text" => parse_page_cmd(PageCmd::Text, &raw[1..]),
        "markdown" => parse_page_cmd(PageCmd::Markdown, &raw[1..]),
        "links" => parse_page_cmd(PageCmd::Links, &raw[1..]),
        "tables" => parse_page_cmd(PageCmd::Tables, &raw[1..]),
        "snapshot" => parse_page_cmd(PageCmd::Snapshot, &raw[1..]),
        "screenshot" => parse_page_cmd(PageCmd::Screenshot, &raw[1..]),
        "eval" => parse_page_cmd(PageCmd::Eval, &raw[1..]),
        other => Err(UsageError::new(format!(
            "Unknown command `{other}`. Run `anvil --help` to see available commands."
        ))),
    }
}

fn parse_empty_cmd(name: &str, args: &[String]) -> Result<(), UsageError> {
    if let Some(a) = args.first() {
        if a == "-h" || a == "--help" {
            return Err(UsageError::new(format!(
                "`anvil {name}` takes no options. Run `anvil help {name}` for details."
            )));
        }
        return Err(UsageError::new(format!(
            "Unexpected argument `{a}` for `{name}`. Run `anvil help {name}`."
        )));
    }
    Ok(())
}

fn parse_doctor(args: &[String]) -> Result<Command, UsageError> {
    let mut json = false;
    for a in args {
        match a.as_str() {
            "-h" | "--help" => return Ok(Command::Help(Some("doctor".into()))),
            "--json" => json = true,
            other => {
                return Err(UsageError::new(format!(
                    "Unknown option `{other}` for `doctor`. Supported: --json."
                )));
            }
        }
    }
    Ok(Command::Doctor { json })
}

fn parse_serve(args: &[String]) -> Result<ServeOptions, UsageError> {
    let mut opts = ServeOptions::default();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--port" || a == "-p" {
            let val = take_value(args, &mut i, a)?;
            opts.port = parse_port(&val)?;
        } else if let Some(val) = a.strip_prefix("--port=") {
            opts.port = parse_port(val)?;
        } else if a == "--token" {
            let val = take_value(args, &mut i, a)?;
            if val.is_empty() {
                return Err(UsageError::new(
                    "`--token` cannot be empty. Pass a secret token string or omit the flag.",
                ));
            }
            opts.token = Some(val);
        } else if let Some(val) = a.strip_prefix("--token=") {
            if val.is_empty() {
                return Err(UsageError::new(
                    "`--token` cannot be empty. Pass a secret token string or omit the flag.",
                ));
            }
            opts.token = Some(val.to_string());
        } else if a == "--allow-private" {
            opts.allow_private = true;
        } else if is_allow_host(a) {
            take_allow_host(args, &mut i, &mut opts.allow_hosts)?;
        } else if a == "--downloads" || a.starts_with("--downloads=") {
            let val = match a.strip_prefix("--downloads=") { Some(v) => v.to_string(), None => take_value(args, &mut i, a)? };
            let p = std::path::PathBuf::from(&val);
            if val.is_empty() || !p.is_absolute() {
                return Err(UsageError::new(format!(
                    "`--downloads` needs an absolute folder, got `{val}`. Example: --downloads /tmp/anvil-downloads"
                )));
            }
            opts.downloads = Some(p);
        } else if a == "-h" || a == "--help" {
            return Err(UsageError::new(
                "Usage: anvil serve [--port 9477] [--token TOKEN] [--allow-host HOST[:PORT]] [--allow-private] [--downloads DIR]. Run `anvil help serve` for details.",
            ));
        } else {
            return Err(UsageError::new(format!(
                "Unknown option `{a}` for `serve`. Supported: --port PORT, --token TOKEN, --allow-host HOST[:PORT], --allow-private, --downloads DIR."
            )));
        }
        i += 1;
    }
    Ok(opts)
}

fn parse_port(s: &str) -> Result<u16, UsageError> {
    let port: u16 = s.parse().map_err(|_| {
        UsageError::new(format!(
            "Invalid port `{s}`. Pass a whole number between 1 and 65535 (default {DEFAULT_CDP_PORT})."
        ))
    })?;
    if port == 0 {
        return Err(UsageError::new(
            "Port 0 is not allowed here. Pass a port between 1 and 65535 (default 9477).",
        ));
    }
    if port == RESERVED_CHROME_PORT {
        return Err(UsageError::new(
            "Port 9222 is reserved for the owner's Chrome and Anvil will never open it. Use --port 9477 or another port.",
        ));
    }
    Ok(port)
}

fn parse_open(args: &[String]) -> Result<Command, UsageError> {
    let mut opts = OpenOptions::default();
    let mut positionals: Vec<String> = Vec::new();
    let mut after_double_dash = false;
    let mut i = 0;

    while i < args.len() {
        let a = args[i].as_str();
        if !after_double_dash && a == "--" {
            after_double_dash = true;
            i += 1;
            continue;
        }
        if !after_double_dash && a.starts_with('-') && a != "-" {
            if a == "-h" || a == "--help" {
                return Ok(Command::Help(Some("open".into())));
            } else if a == "-o" || a == "--output" {
                let val = take_value(args, &mut i, a)?;
                opts.output = Some(non_empty_path(&val, a)?);
            } else if let Some(val) = a.strip_prefix("--output=") {
                opts.output = Some(non_empty_path(val, "--output")?);
            } else if let Some(val) = a.strip_prefix("-o") {
                opts.output = Some(non_empty_path(val, "-o")?);
            } else if a == "--want" {
                let val = take_value(args, &mut i, a)?;
                opts.want = Some(parse_want(&val)?);
            } else if let Some(val) = a.strip_prefix("--want=") {
                opts.want = Some(parse_want(val)?);
            } else if a == "--must-contain" {
                let val = take_value(args, &mut i, a)?;
                if val.is_empty() {
                    return Err(UsageError::new("`--must-contain` cannot be empty."));
                }
                opts.must_contain.push(val);
            } else if let Some(val) = a.strip_prefix("--must-contain=") {
                if val.is_empty() {
                    return Err(UsageError::new("`--must-contain` cannot be empty."));
                }
                opts.must_contain.push(val.to_string());
            } else if a == "--timeout" {
                let val = take_value(args, &mut i, a)?;
                opts.timeout_ms = parse_timeout_ms(&val)?;
            } else if let Some(val) = a.strip_prefix("--timeout=") {
                opts.timeout_ms = parse_timeout_ms(val)?;
            } else if a == "--lanes" {
                let val = take_value(args, &mut i, a)?;
                opts.lanes_file = Some(non_empty_path(&val, a)?);
            } else if let Some(val) = a.strip_prefix("--lanes=") {
                opts.lanes_file = Some(non_empty_path(val, "--lanes")?);
            } else if a == "--json" {
                opts.json = true;
            } else {
                return Err(UsageError::new(format!(
                    "Unknown option `{a}` for `open`. Run `anvil help open` to see supported options."
                )));
            }
        } else {
            positionals.push(a.to_string());
        }
        i += 1;
    }

    if positionals.is_empty() {
        return Err(UsageError::new(
            "Missing URL for `open`. Run `anvil open https://example.com`.",
        ));
    }
    if positionals.len() > 1 {
        return Err(UsageError::new(format!(
            "Too many arguments for `open` (unexpected `{}`). Pass one URL.",
            positionals[1]
        )));
    }
    let url = validate_url(&positionals[0])?;
    Ok(Command::Open { url, opts })
}

fn parse_page_cmd(kind: PageCmd, args: &[String]) -> Result<Command, UsageError> {
    let mut opts = PageOptions::default();
    let mut positionals: Vec<String> = Vec::new();
    let mut after_double_dash = false;
    let mut i = 0;

    while i < args.len() {
        let a = args[i].as_str();
        if !after_double_dash && a == "--" {
            after_double_dash = true;
            i += 1;
            continue;
        }
        if !after_double_dash && a.starts_with('-') && a != "-" {
            if a == "-h" || a == "--help" {
                return Ok(Command::Help(Some(kind.as_str().into())));
            } else if a == "-o" || a == "--output" {
                let val = take_value(args, &mut i, a)?;
                opts.output = Some(non_empty_path(&val, a)?);
            } else if let Some(val) = a.strip_prefix("--output=") {
                opts.output = Some(non_empty_path(val, "--output")?);
            } else if let Some(val) = a.strip_prefix("-o") {
                opts.output = Some(non_empty_path(val, "-o")?);
            } else if a == "--viewport" {
                let val = take_value(args, &mut i, a)?;
                let (w, h) = parse_viewport(&val)?;
                opts.viewport.width = w;
                opts.viewport.height = h;
            } else if let Some(val) = a.strip_prefix("--viewport=") {
                let (w, h) = parse_viewport(val)?;
                opts.viewport.width = w;
                opts.viewport.height = h;
            } else if a == "--scale" {
                let val = take_value(args, &mut i, a)?;
                opts.viewport.scale = parse_scale(&val)?;
            } else if let Some(val) = a.strip_prefix("--scale=") {
                opts.viewport.scale = parse_scale(val)?;
            } else if a == "--full-page" {
                opts.full_page = true;
            } else if a == "--wait" {
                let val = take_value(args, &mut i, a)?;
                opts.wait = parse_wait(&val)?;
            } else if let Some(val) = a.strip_prefix("--wait=") {
                opts.wait = parse_wait(val)?;
            } else if a == "--timeout" {
                let val = take_value(args, &mut i, a)?;
                opts.timeout_ms = parse_timeout_ms(&val)?;
            } else if let Some(val) = a.strip_prefix("--timeout=") {
                opts.timeout_ms = parse_timeout_ms(val)?;
            } else if a == "--no-scripts" {
                opts.scripts = false;
            } else if a == "--main-only" {
                opts.main_only = true;
            } else if a == "--proxy" {
                let val = take_value(args, &mut i, a)?;
                opts.proxy = Some(validate_proxy(&val)?);
            } else if let Some(val) = a.strip_prefix("--proxy=") {
                opts.proxy = Some(validate_proxy(val)?);
            } else if a == "--allow-private" {
                opts.allow_private = true;
            } else if is_allow_host(a) {
                take_allow_host(args, &mut i, &mut opts.allow_hosts)?;
            } else if a == "--user-agent" {
                let val = take_value(args, &mut i, a)?;
                if val.is_empty() {
                    return Err(UsageError::new(
                        "`--user-agent` cannot be empty. Pass a user-agent string or omit the flag.",
                    ));
                }
                opts.user_agent = Some(val);
            } else if let Some(val) = a.strip_prefix("--user-agent=") {
                if val.is_empty() {
                    return Err(UsageError::new(
                        "`--user-agent` cannot be empty. Pass a user-agent string or omit the flag.",
                    ));
                }
                opts.user_agent = Some(val.to_string());
            } else if a == "--json" {
                opts.json = true;
            } else {
                return Err(UsageError::new(format!(
                    "Unknown option `{a}` for `{}`. Run `anvil --help` to see supported options.",
                    kind.as_str()
                )));
            }
        } else {
            positionals.push(a.to_string());
        }
        i += 1;
    }

    if kind == PageCmd::Eval {
        if positionals.is_empty() {
            return Err(UsageError::new(
                "Missing URL and script expression for `eval`. Run `anvil eval https://example.com \"document.title\"`.",
            ));
        }
        if positionals.len() == 1 {
            return Err(UsageError::new(
                "Missing JavaScript expression for `eval`. Run `anvil eval https://example.com \"document.title\"`.",
            ));
        }
        if positionals.len() > 2 {
            return Err(UsageError::new(format!(
                "Too many arguments for `eval` (unexpected `{}`). Quote the expression as one argument.",
                positionals[2]
            )));
        }
        let url = validate_url(&positionals[0])?;
        let expr = positionals[1].clone();
        if expr.trim().is_empty() {
            return Err(UsageError::new(
                "The JavaScript expression for `eval` is empty. Pass code like \"document.title\".",
            ));
        }
        return Ok(Command::Page {
            kind,
            url,
            expr: Some(expr),
            opts,
        });
    }

    if positionals.is_empty() {
        return Err(UsageError::new(format!(
            "Missing URL for `{}`. Run `anvil {} https://example.com`.",
            kind.as_str(),
            kind.as_str()
        )));
    }
    if positionals.len() > 1 {
        return Err(UsageError::new(format!(
            "Too many arguments for `{}` (unexpected `{}`). Pass one URL.",
            kind.as_str(),
            positionals[1]
        )));
    }
    let url = validate_url(&positionals[0])?;
    Ok(Command::Page {
        kind,
        url,
        expr: None,
        opts,
    })
}

fn take_value(args: &[String], i: &mut usize, flag: &str) -> Result<String, UsageError> {
    if *i + 1 >= args.len() {
        return Err(UsageError::new(format!(
            "Option `{flag}` needs a value. Run `anvil --help` for examples."
        )));
    }
    *i += 1;
    Ok(args[*i].clone())
}

fn is_allow_host(arg: &str) -> bool {
    arg == "--allow-host" || arg.starts_with("--allow-host=")
}

fn take_allow_host(args: &[String], i: &mut usize, into: &mut Vec<AllowHost>) -> Result<(), UsageError> {
    let raw = match args[*i].strip_prefix("--allow-host=") {
        Some(v) => v.to_string(),
        None => take_value(args, i, "--allow-host")?,
    };
    let host = AllowHost::parse(&raw).map_err(|e| UsageError::new(e.message))?;
    if into.len() >= MAX_ALLOW_HOSTS {
        return Err(UsageError::new(format!("Name at most {MAX_ALLOW_HOSTS} hosts with `--allow-host`.")));
    }
    if !into.contains(&host) {
        into.push(host);
    }
    Ok(())
}

fn non_empty_path(val: &str, flag: &str) -> Result<PathBuf, UsageError> {
    if val.is_empty() {
        return Err(UsageError::new(format!(
            "Option `{flag}` needs a non-empty file path."
        )));
    }
    Ok(PathBuf::from(val))
}

fn parse_viewport(s: &str) -> Result<(f32, f32), UsageError> {
    let parts: Vec<&str> = s.split(|c| c == 'x' || c == 'X').collect();
    if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() {
        return Err(UsageError::new(format!(
            "Invalid viewport `{s}`. Use WIDTHxHEIGHT like `1280x720`."
        )));
    }
    let w: f32 = parts[0].parse().map_err(|_| {
        UsageError::new(format!(
            "Invalid viewport width `{}` in `{s}`. Use WIDTHxHEIGHT like `1280x720`.",
            parts[0]
        ))
    })?;
    let h: f32 = parts[1].parse().map_err(|_| {
        UsageError::new(format!(
            "Invalid viewport height `{}` in `{s}`. Use WIDTHxHEIGHT like `1280x720`.",
            parts[1]
        ))
    })?;
    if !w.is_finite() || !h.is_finite() || w < 1.0 || h < 1.0 || w > MAX_DIMENSION || h > MAX_DIMENSION
    {
        return Err(UsageError::new(format!(
            "Viewport `{s}` is out of range. Width and height must be between 1 and {MAX_DIMENSION:.0}."
        )));
    }
    Ok((w, h))
}

fn parse_scale(s: &str) -> Result<f32, UsageError> {
    let scale: f32 = s.parse().map_err(|_| {
        UsageError::new(format!(
            "Invalid scale `{s}`. Pass a positive number like `1` or `2`."
        ))
    })?;
    if !scale.is_finite() || scale <= 0.0 || scale > MAX_SCALE {
        return Err(UsageError::new(format!(
            "Scale `{s}` is out of range. Pass a number greater than 0 and at most {MAX_SCALE:.0}."
        )));
    }
    Ok(scale)
}

fn parse_wait(s: &str) -> Result<WaitUntil, UsageError> {
    match s.to_ascii_lowercase().as_str() {
        "load" => Ok(WaitUntil::Load),
        "settled" => Ok(WaitUntil::Settled),
        "domcontentloaded" => Ok(WaitUntil::DomContentLoaded),
        _ => Err(UsageError::new(format!(
            "Invalid `--wait` value `{s}`. Use `load`, `settled`, or `domcontentloaded`."
        ))),
    }
}

fn parse_want(s: &str) -> Result<Want, UsageError> {
    match s.to_ascii_lowercase().as_str() {
        "html" => Ok(Want::Html),
        "text" => Ok(Want::Text),
        "markdown" => Ok(Want::Markdown),
        "screenshot" => Ok(Want::Screenshot),
        _ => Err(UsageError::new(format!(
            "Invalid `--want` value `{s}`. Use `html`, `text`, `markdown`, or `screenshot`."
        ))),
    }
}

pub fn parse_timeout_ms(s: &str) -> Result<u64, UsageError> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err(UsageError::new(
            "Timeout cannot be empty. Pass milliseconds like `20000` or seconds like `20s`.",
        ));
    }
    let ms: u64 = if let Some(num) = trimmed.strip_suffix("ms") {
        num.parse().map_err(|_| {
            UsageError::new(format!(
                "Invalid timeout `{s}`. Pass milliseconds like `20000` or seconds like `20s`."
            ))
        })?
    } else if let Some(num) = trimmed.strip_suffix('s') {
        let secs: u64 = num.parse().map_err(|_| {
            UsageError::new(format!(
                "Invalid timeout `{s}`. Pass milliseconds like `20000` or seconds like `20s`."
            ))
        })?;
        secs.checked_mul(1000).ok_or_else(|| {
            UsageError::new(format!(
                "Timeout `{s}` is too large. Pass at most {MAX_TIMEOUT_MS} ms (3600s)."
            ))
        })?
    } else {
        trimmed.parse().map_err(|_| {
            UsageError::new(format!(
                "Invalid timeout `{s}`. Pass milliseconds like `20000` or seconds like `20s`."
            ))
        })?
    };

    if ms == 0 || ms > MAX_TIMEOUT_MS {
        return Err(UsageError::new(format!(
            "Timeout `{s}` is out of range. Pass between 1 and {MAX_TIMEOUT_MS} ms (3600s)."
        )));
    }
    Ok(ms)
}

fn validate_url(raw: &str) -> Result<String, UsageError> {
    if raw.trim().is_empty() {
        return Err(UsageError::new(
            "URL cannot be empty. Pass a full URL like `https://example.com`.",
        ));
    }
    let parsed = url::Url::parse(raw).map_err(|e| {
        UsageError::new(format!(
            "Invalid URL `{raw}` ({e}). Pass a full URL including the scheme, like `https://example.com`."
        ))
    })?;
    match parsed.scheme() {
        "http" | "https" | "file" | "data" | "about" => Ok(raw.to_string()),
        scheme => Err(UsageError::new(format!(
            "Unsupported URL scheme `{scheme}:` in `{raw}`. Use http://, https://, file://, data:, or about:."
        ))),
    }
}

fn validate_proxy(raw: &str) -> Result<String, UsageError> {
    let parsed = url::Url::parse(raw).map_err(|e| {
        UsageError::new(format!(
            "Invalid `--proxy` URL `{raw}` ({e}). Pass a URL like `http://127.0.0.1:8080`."
        ))
    })?;
    match parsed.scheme() {
        "http" | "https" | "socks5" | "socks5h" => Ok(raw.to_string()),
        scheme => Err(UsageError::new(format!(
            "Unsupported proxy scheme `{scheme}:` in `{raw}`. Use http://, https://, socks5://, or socks5h://."
        ))),
    }
}

pub fn help_text(topic: Option<&str>) -> &'static str {
    match topic {
        Some("serve") => {
            "Usage: anvil serve [--port 9477] [--token TOKEN] [--allow-host HOST[:PORT]] [--allow-private] [--downloads DIR]\n\
             \n\
             Starts the Chrome DevTools Protocol server on 127.0.0.1 so Playwright and\n\
             Puppeteer can connect. Port 9222 is blocked because it belongs to the owner's Chrome.\n\
             Each browser context has its own cookies, cache and storage. Downloads go only to the\n\
             folder a client names, and only inside DIR. Without --downloads every download is refused and the sandbox\n\
             lets the server write nowhere. For Playwright, which picks a temp folder: --downloads /tmp\n\
             --allow-host opens one private host by name. --allow-private opens all of them.\n"
        }
        Some("open") => {
            "Usage: anvil open [OPTIONS] URL\n\
             \n\
             Fetches a URL through the configured browser lanes with fallback and prints\n\
             which engine answered on standard error.\n\
             \n\
             Options:\n\
               -o, --output FILE       Write output bytes to FILE instead of stdout\n\
               --want KIND             html, text, markdown, or screenshot\n\
               --must-contain TEXT     Reject results missing TEXT (repeatable)\n\
               --timeout MS            Per-job timeout in ms, or Ns (default 20000)\n\
               --lanes FILE            JSON file of lane definitions\n\
               --json                  Print a JSON summary report to stdout\n"
        }
        Some("doctor") => {
            "Usage: anvil doctor [--json]\n\
             \n\
             Checks system fonts, TLS certificates, sandbox status, and available browser engines.\n"
        }
        Some("demo")=> "Usage: anvil demo [1-23]\nReplay a synthetic reservation offline. The comparison runs twice with the same quantity.\n",
        Some("prove")=> "Usage: anvil prove [1-23] [--frames]\nRun two offline stock checks. Success requires finding exactly one planted error.\n",
        Some("run") => {
            "Usage: anvil run [--frames] [--web [--allow-host HOST[:PORT]]] FILE|-\nRead a JSON workflow. Offline fixture pages by default. --web explicitly enables public HTTPS.\n--allow-host opens one private staging host by name. Repeat it for more, up to 16. Every other private\naddress stays closed, and cloud metadata always does. The receipt lists the hosts that were opened.\n--frames includes viewport PNGs. The JSON receipt goes to stdout. Exit 0 complete, 1 failed, 2 invalid workflow.\n"
        }
        Some("mcp") => {
            "Usage: anvil mcp\n\
             \n\
             Runs the MCP server over standard input and output.\n"
        }
        Some("eval") => {
            "Usage: anvil eval [OPTIONS] URL EXPR\n\
             \n\
             Loads URL and evaluates the JavaScript expression EXPR.\n\
             Use `--` before EXPR if it starts with `-`.\n"
        }
        _ => {
            "Usage: anvil <command> [options] [args]\n\
             \n\
             Commands:\n\
               html URL            Print the page HTML\n\
               text URL            Extract plain text\n\
               markdown URL        Extract Markdown\n\
               links URL           Extract links as JSON\n\
               tables URL          Extract tables as JSON\n\
               snapshot URL        Print an accessibility snapshot with element refs\n\
               screenshot URL      Capture a PNG screenshot\n\
               eval URL EXPR       Load URL and run a JavaScript expression\n\
               open URL            Run through browser lanes with fallback\n\
               serve               Start DevTools server on 127.0.0.1 (--port 9477)\n\
               demo [1-23]         Run the paired demo and read a short summary\n\
               prove [1-23]        Catch an offline stock error using a quantity you choose\n\
               run FILE|-          Replay a JSON workflow and check results (offline by default)\n\
               mcp                 Start MCP server over stdin/stdout\n\
               doctor              Check fonts, certificates, sandbox, and engines\n\
               version             Print Anvil version\n\
             \n\
             Page options:\n\
               -o, --output FILE   Write result to FILE instead of stdout\n\
               --viewport WxH      Viewport size in pixels (default 1280x720)\n\
               --scale N           Device scale factor (default 1)\n\
               --full-page         Capture the full scrollable page\n\
               --wait MODE         load | settled | domcontentloaded (default load)\n\
               --timeout MS        Timeout in ms, or Ns (default 20000)\n\
               --no-scripts        Disable JavaScript execution\n\
               --main-only         Extract main content only\n\
               --proxy URL         Route requests through proxy URL\n\
               --allow-host HOST   Allow one private host by name, HOST or HOST:PORT (repeatable)\n\
               --allow-private     Allow loopback, LAN, and link-local addresses\n\
               --user-agent STR    Override the HTTP User-Agent header\n\
               --json              Emit JSON report (status, timings, errors, failed requests)\n\
             \n\
             Exit codes:\n\
               0  Good\n\
               1  Page or runtime failure\n\
               2  Wrong command usage\n\
               3  Loaded, but not complete (unsettled, script errors, or failed requests)\n"
        }
    }
}
