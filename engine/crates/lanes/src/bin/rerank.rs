//! CLI tool: converts tools/race JSON lines into lane ranks (and optionally updates lanes.toml).

use anvil_lanes::rerank::{compute_ranks, parse_race_jsonl, rerank_toml};
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    match run_cli(env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("rerank: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn run_cli(args: Vec<String>) -> Result<(), String> {
    let mut input_path: Option<String> = None;
    let mut lanes_path: Option<PathBuf> = None;
    let mut write_in_place = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--lanes" => {
                i += 1;
                let path = args
                    .get(i)
                    .ok_or_else(|| "missing path after --lanes".to_string())?;
                lanes_path = Some(PathBuf::from(path));
            }
            "--write" => {
                write_in_place = true;
            }
            "--help" | "-h" => {
                println!("usage: rerank <results.jsonl|-> [--lanes lanes.toml] [--write]");
                return Ok(());
            }
            flag if flag.starts_with('-') && flag != "-" => {
                return Err(format!("unknown flag: {flag}"));
            }
            path => {
                if input_path.is_some() {
                    return Err("only one input file may be given".to_string());
                }
                input_path = Some(path.to_string());
            }
        }
        i += 1;
    }

    let input_path =
        input_path.ok_or_else(|| "usage: rerank <results.jsonl|-> [--lanes lanes.toml] [--write]".to_string())?;

    let raw = if input_path == "-" {
        let mut buf = String::new();
        io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("read stdin: {e}"))?;
        buf
    } else {
        fs::read_to_string(&input_path).map_err(|e| format!("read {input_path}: {e}"))?
    };

    let rows = parse_race_jsonl(&raw).map_err(|e| e.message)?;
    let scores = compute_ranks(&rows);

    if let Some(path) = lanes_path {
        let toml_in = fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let toml_out = rerank_toml(&toml_in, &scores).map_err(|e| e.message)?;
        if write_in_place {
            fs::write(&path, toml_out).map_err(|e| format!("write {}: {e}", path.display()))?;
        } else {
            print!("{toml_out}");
        }
    } else {
        let json = serde_json::to_string_pretty(&scores).map_err(|e| format!("serialize: {e}"))?;
        println!("{json}");
    }

    Ok(())
}
