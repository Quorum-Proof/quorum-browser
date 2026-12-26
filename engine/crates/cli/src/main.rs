mod args;
mod flow;
mod doctor;
mod lanes_cfg;
mod output;
mod real;
mod run;

#[cfg(test)]
mod tests;

fn main() {
    let code = real::run_cli(std::env::args_os());
    std::process::exit(code);
}
