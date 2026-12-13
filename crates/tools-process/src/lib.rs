//! Tools that run programs, for the Seshat agent library: the process helper ([`process`]: argv commands with a timeout, an
//! output cap and the whole tree killed), the shell tools ([`shell`]: `bash` and `powershell`), the background jobs they
//! start ([`jobs`]) and the checks of a project ([`checks`]).

pub mod checks;
pub mod jobs;
pub mod process;
pub mod shell;
