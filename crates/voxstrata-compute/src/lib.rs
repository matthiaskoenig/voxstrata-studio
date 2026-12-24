//! Compute backends of voxstrata-studio: local processes, SSH, Slurm, voxstrata serve and browser
//! runs. So far the runner of a study ([`run`]), the client of `voxstrata serve` ([`serve`]) and,
//! natively, the programs Studio starts ([`process`]) and where they are ([`find`]).

#[cfg(not(target_arch = "wasm32"))]
pub mod find;
#[cfg(not(target_arch = "wasm32"))]
pub mod process;
pub mod run;
pub mod serve;
