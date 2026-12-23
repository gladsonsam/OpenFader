//! Loads plugins, so that no other program has to.
//!
//! Without arguments it takes requests on stdin. `--scan <file>` lists the
//! plugins in a file, `--render <job>` runs a sound file through a chain.
use openfader_plugins::{host, render, scan};
use std::path::Path;

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => host::run(host::loader()),
        [option, file] if option == "--scan" => scan::run(Path::new(file)),
        [option, job] if option == "--render" => render::run(Path::new(job)),
        _ => {
            eprintln!("Usage: openfader-plugin-host [--scan <file> | --render <job file>]");
            std::process::exit(2)
        }
    }
}
