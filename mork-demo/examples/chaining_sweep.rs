//! Run one unmodified trueagi-io/chaining `.metta` file on a chosen space backend and
//! print its results, one result set per line. A driver script runs every file in the
//! repo on both backends under a timeout and diffs the outputs; this binary keeps each
//! run in its own process so a panic, abort, or runaway search in one file cannot take
//! the sweep down with it.
//!
//! Usage: chaining_sweep <file.metta> <grounding|mork>
//!
//! The working directory of the MeTTa environment is the file's parent, so
//! `register-module!` / `import!` with relative paths resolve the way the metta CLI
//! resolves them. The `mork` backend puts `MorkSpace` in as `&self` (program, stdlib,
//! and every `new-space` the stdlib serves stay wherever the script puts them; only
//! the top-level space backend changes), exactly the `full-mork` configuration the
//! chaining_compat example proves on the dtl chainers.

use hyperon::metta::runner::{EnvBuilder, Metta};
use hyperon::metta::text::SExprParser;

fn main() {
    env_logger::init();

    let mut args = std::env::args().skip(1);
    let file = args
        .next()
        .expect("usage: chaining_sweep <file.metta> <grounding|mork>");
    let backend = args
        .next()
        .expect("usage: chaining_sweep <file.metta> <grounding|mork>");

    let path = std::path::Path::new(&file);
    let program = std::fs::read_to_string(path).expect("program file reads");
    let env = EnvBuilder::new().set_working_dir(path.parent());

    let metta = match backend.as_str() {
        "grounding" => Metta::new(Some(env)),
        "mork" => Metta::new_with_stdlib_loader(None, Some(mork_demo::mork_space()), Some(env)),
        other => panic!("unknown backend {other:?}"),
    };

    match metta.run(SExprParser::new(program.as_str())) {
        Ok(results) => {
            for set in results {
                let line: Vec<String> = set.iter().map(|a| a.to_string()).collect();
                println!("R: [{}]", line.join(", "));
            }
            println!("EXIT: ok");
        }
        Err(e) => {
            // A run error is a comparable outcome, not a sweep failure: both backends
            // erroring identically still means the backend changed nothing.
            println!("RUNERR: {e}");
            println!("EXIT: err");
        }
    }
}
