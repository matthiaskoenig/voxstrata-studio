//! Compute backends of voxstrata-studio: local processes, SSH, Slurm, voxstrata serve and browser
//! runs. So far the runner of a study ([`run`]), the client of `voxstrata serve` ([`serve`]) and,
//! natively, the programs Studio starts ([`process`]), where they are ([`find`]), the meshes one
//! of them makes ([`mesh`]) and what stands between the model editor and its service
//! ([`compose`]).

#[cfg(not(target_arch = "wasm32"))]
pub mod compose;
#[cfg(not(target_arch = "wasm32"))]
pub mod find;
#[cfg(not(target_arch = "wasm32"))]
pub mod mesh;
#[cfg(not(target_arch = "wasm32"))]
pub mod process;
pub mod run;
mod said;
pub mod serve;

/// Called when there is something to take: of a process ([`process::Process::take`]) from a thread
/// of it, or of a run ([`run::Runner::take`]). It must return soon, as a process may wait to
/// write meanwhile.
pub type Wake = std::sync::Arc<dyn Fn() + Send + Sync>;
