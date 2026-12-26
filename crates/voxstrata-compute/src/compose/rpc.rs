//! The RPC core: it stands between the model editor and its service and decides for each call
//! whether Studio answers it, tells of it or passes it.
//!
//! - `runs.open` with a `field` is Studio's: the result opens in its window.
//! - `composition.domains` with an archive and `composition.simulate` with a saved result pass, and
//!   Studio is told what came ([`Asked`]).
//! - The saved results of `runs.list`, `runs.open` and `composition.simulate` say that Studio is
//!   there, so the editor offers to open them.
//! - All else passes, and its answer comes back byte for byte.
//!
//! The service reads a call with another reader than Studio, one that takes more: a mark before
//! the text, UTF-16, `NaN`, half a pair of a character. So the core refuses whatever it cannot
//! read strictly as one JSON object and never passes it, and what it passes is the call written
//! out again from what it read, never the bytes as they came: the service cannot hear a call the
//! core did not.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use contracts::{RESULT_VOXEL_CONTRACT, VoxelResultMeta};
use serde_json::{Value, json};

use super::upstream::{Page, Upstream, UpstreamError};
use crate::said::cut_at;

/// The largest call taken, as the service has it.
pub const BODY_LIMIT: usize = 16 << 20;

/// The most bytes read of the root of a result: as many as of the metadata of any store
/// (`voxstrata_io::zarr3::MAX_METADATA_BYTES`, of a crate this one may not use).
const ROOT_LIMIT: u64 = 32 << 20;

/// The most characters repeated of a text of a call.
const QUOTED: usize = 100;

/// The call that runs a study of the editor.
const SIMULATE: &str = "composition.simulate";

/// The code of what a method refuses, as the service has it.
const REFUSED: i32 = 1;
/// The code of what is no JSON (JSON-RPC 2.0).
const PARSE_ERROR: i32 = -32700;
/// The code of what is no call (JSON-RPC 2.0).
const INVALID_REQUEST: i32 = -32600;
/// The code of a failure behind the call (JSON-RPC 2.0).
const INTERNAL_ERROR: i32 = -32603;

/// What the editor asked for that the window shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    /// "Open in Studio" of a saved result.
    OpenResult {
        /// The store of the result, on this machine.
        store: PathBuf,
        /// The field, one of the store's.
        field: String,
        /// The time in s, one of the store's.
        time: f64,
        /// The middle of the slice along z in um.
        z_um: f64,
    },
    /// The editor has a study. It asks by itself whenever something changes while its dialog for
    /// that is open, so the last one counts.
    Study {
        /// The id of the composition.
        id: String,
        /// The name of the geometry.
        geometry: String,
        /// The path of the composition below the service's root, if it was saved.
        composition: Option<String>,
        /// The files of the study, a ZIP.
        archive: Arc<[u8]>,
    },
    /// A simulation the user started in the editor ended, and its result is saved.
    Simulated {
        /// The id of the run.
        id: String,
        /// The store of the result, as the service names it.
        store: PathBuf,
    },
}

/// Called with what the editor asked for, on the thread of its call, before that is answered: it
/// must return soon.
pub type Told = Arc<dyn Fn(Asked) + Send + Sync>;

/// An answer to a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// Its HTTP status.
    pub status: u16,
    /// Its body. With the status 200 it is JSON, with 204 it is empty; with any other status it
    /// is what the service said, which may be plain text.
    pub body: Vec<u8>,
}

/// What stands between the editor and its service. It holds no lock, so calls are answered side by
/// side.
pub struct Core {
    upstream: Arc<dyn Upstream>,
    told: Told,
    /// How many simulations wait for their answers.
    simulations: AtomicUsize,
}

impl Core {
    /// A core before the service `upstream`; `told` hears what the editor asks for.
    pub fn new(upstream: Arc<dyn Upstream>, told: Told) -> Core {
        Core {
            upstream,
            told,
            simulations: AtomicUsize::new(0),
        }
    }

    /// Whether a simulation waits for its answer.
    pub fn simulating(&self) -> bool {
        self.simulations.load(Ordering::Relaxed) > 0
    }

    /// The file of the editor at `path` (with its query, `/` first), as the service has it.
    pub fn page(&self, path: &str) -> Result<Page, UpstreamError> {
        self.upstream.page(path)
    }

    /// The answer to the call `body`. It blocks until the service answered, for a simulation
    /// minutes: call it on a thread for each call.
    pub fn answer(&self, body: &[u8]) -> Answer {
        let too_large = |id: &Value| {
            let message = format!("The call is larger than {} MiB.", BODY_LIMIT >> 20);
            Answer {
                status: 413,
                ..refusal(id, INVALID_REQUEST, &message)
            }
        };
        if body.len() > BODY_LIMIT {
            return too_large(&Value::Null);
        }
        let call = match Call::read(body) {
            Ok(call) => call,
            Err(refused) => return refused,
        };
        if call.method == "runs.open" && call.params.get("field").is_some() {
            return call.answered(self.open(&call.params));
        }
        // (the call as it is sent on may be longer than as it came: a number is written again)
        let sent = call.read.to_string();
        if sent.len() > BODY_LIMIT {
            return too_large(call.id.as_ref().unwrap_or(&Value::Null));
        }
        // (counted until Studio is told of its result: reading that takes its time)
        let _simulating = (call.method == SIMULATE).then(|| Waiting::new(&self.simulations));
        match self.upstream.post(sent.as_bytes()) {
            Ok((200, body)) => Answer {
                status: 200,
                body: self.heard(&call, body),
            },
            Ok((status, body)) => Answer { status, body },
            Err(e) => call.answered(Err(Refused::Failed(e))),
        }
    }

    /// The body of the answer to `call` as the editor gets it; Studio is told what came with it.
    fn heard(&self, call: &Call, body: Vec<u8>) -> Vec<u8> {
        let watched = ["composition.domains", SIMULATE, "runs.list", "runs.open"];
        if !watched.contains(&call.method.as_str()) {
            return body;
        }
        let Ok(mut answer) = serde_json::from_slice::<Value>(&body) else {
            return body;
        };
        let Some(result) = answer.get_mut("result") else {
            return body;
        };
        let asked = match call.method.as_str() {
            "composition.domains" => study(&call.params, result),
            SIMULATE => simulated(result),
            _ => None,
        };
        if let Some(asked) = asked {
            (self.told)(asked);
        }
        let changed = match call.method.as_str() {
            "composition.domains" => false,
            "runs.list" => {
                let runs = result.get_mut("runs").and_then(Value::as_array_mut);
                // (each of them, not only up to the first that changes)
                runs.is_some_and(|runs| runs.iter_mut().filter_map(offer).count() > 0)
            }
            _ => result.get_mut("saved").and_then(offer).is_some(),
        };
        if changed {
            answer.to_string().into_bytes()
        } else {
            body
        }
    }

    /// Open the saved result that `params` of `runs.open` name in Studio: the result of the call.
    fn open(&self, params: &Value) -> Result<Value, Refused> {
        let id = params["id"].as_str();
        let id = id.ok_or_else(|| said("The call names no run."))?;
        let field = params["field"].as_str();
        let field = field.ok_or_else(|| said("The call names no field."))?;
        let time = params["time"].as_f64();
        let time = time.ok_or_else(|| said("The call names no time."))?;
        let depth = params["depth"].as_u64();
        let depth = depth.ok_or_else(|| said("The call names no slice."))?;
        let store = self.store_of(id)?;
        let meta = meta(&store).map_err(Refused::Said)?;
        if !meta.fields.iter().any(|name| name == field) {
            let field = cut_at(field, QUOTED);
            return Err(said(format!("The result has no field {field}.")));
        }
        if !meta.times.contains(&time) {
            return Err(said(format!("The result has nothing at {time} s.")));
        }
        let slices = meta.grid.dims[2];
        if depth >= slices as u64 {
            return Err(said(format!(
                "The result has no slice {depth}: it has {slices}, counted from 0."
            )));
        }
        (self.told)(Asked::OpenResult {
            store,
            field: field.to_owned(),
            time,
            z_um: meta.grid.min_um[2] + (depth as f64 + 0.5) * meta.grid.voxel_um,
        });
        Ok(json!({"launched": true}))
    }

    /// The store of the saved run `id`, as the service lists it.
    fn store_of(&self, id: &str) -> Result<PathBuf, Refused> {
        let list = json!({"jsonrpc": "2.0", "id": 1, "method": "runs.list", "params": {}});
        let (_, body) = self.upstream.post(list.to_string().as_bytes())?;
        let answer: Value = serde_json::from_slice(&body).unwrap_or_default();
        if let Some(message) = answer["error"]["message"].as_str() {
            return Err(said(message));
        }
        let runs = answer["result"]["runs"].as_array();
        let runs = runs.ok_or_else(|| {
            said("Studio cannot read the list of saved runs of the model editor's service.")
        })?;
        let run = runs.iter().find(|run| run["id"].as_str() == Some(id));
        let store = run.and_then(|run| run["store"].as_str()).ok_or_else(|| {
            let id = cut_at(id, QUOTED);
            said(format!("There is no saved run {id}: it may be removed."))
        })?;
        Ok(PathBuf::from(store))
    }
}

/// A call as far as Studio reads it.
struct Call {
    /// Its id; none for a notification, which gets no answer.
    id: Option<Value>,
    /// Its method; empty where it is no call of JSON-RPC 2.0, which the service then says.
    method: String,
    params: Value,
    /// The whole of it as it was read: what the service is sent.
    read: Value,
}

impl Call {
    /// The call in `body`, or the answer to what is none: only one JSON object is a call, read as
    /// strictly as the standard has it.
    fn read(body: &[u8]) -> Result<Call, Answer> {
        // (JSON-RPC 2.0 answers what it cannot read with the id null)
        let read = serde_json::from_slice::<Value>(body).map_err(|_| {
            let message = "The call is no JSON that Studio reads.";
            refusal(&Value::Null, PARSE_ERROR, message)
        })?;
        let Value::Object(call) = &read else {
            let message = match read {
                // (what is in one would pass unheard)
                Value::Array(_) => "Studio takes one call at a time, no batch.",
                _ => "The call is no JSON object.",
            };
            return Err(refusal(&Value::Null, INVALID_REQUEST, message));
        };
        let is_call = call.get("jsonrpc").is_some_and(|version| version == "2.0");
        let method = call.get("method").and_then(Value::as_str);
        Ok(Call {
            method: method.filter(|_| is_call).unwrap_or_default().to_owned(),
            id: call.get("id").cloned(),
            params: call.get("params").cloned().unwrap_or_default(),
            read,
        })
    }

    /// Its answer where Studio gives it.
    fn answered(&self, result: Result<Value, Refused>) -> Answer {
        let Some(id) = &self.id else {
            return Answer {
                status: 204,
                body: Vec::new(),
            };
        };
        match result {
            Ok(result) => answer(json!({"jsonrpc": "2.0", "id": id, "result": result})),
            Err(Refused::Said(message)) => refusal(id, REFUSED, &message),
            Err(Refused::Failed(e)) => refusal(id, INTERNAL_ERROR, &e.to_string()),
        }
    }
}

/// Why Studio does not do what a call asks.
enum Refused {
    /// What is asked is not there: a sentence.
    Said(String),
    /// The service gave no answer.
    Failed(UpstreamError),
}

impl From<UpstreamError> for Refused {
    fn from(e: UpstreamError) -> Refused {
        Refused::Failed(e)
    }
}

fn said(message: impl Into<String>) -> Refused {
    Refused::Said(message.into())
}

/// Counts a simulation from here until it is dropped.
struct Waiting<'a>(&'a AtomicUsize);

impl<'a> Waiting<'a> {
    fn new(count: &'a AtomicUsize) -> Waiting<'a> {
        count.fetch_add(1, Ordering::Relaxed);
        Waiting(count)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// `body` as an answer.
fn answer(body: Value) -> Answer {
    Answer {
        status: 200,
        body: body.to_string().into_bytes(),
    }
}

/// The error `code` with `message` for the call `id`.
fn refusal(id: &Value, code: i32, message: &str) -> Answer {
    let error = json!({"code": code, "message": message});
    answer(json!({"jsonrpc": "2.0", "id": id, "error": error}))
}

/// Say of the run `saved` that Studio is there; none where that is said, or it is no run.
fn offer(saved: &mut Value) -> Option<()> {
    let saved = saved.as_object_mut()?;
    let before = saved.insert("studio".to_owned(), Value::Bool(true));
    (before != Some(Value::Bool(true))).then_some(())
}

/// The study in the `result` of `composition.domains` called with `params`; none where it has
/// none Studio can read.
fn study(params: &Value, result: &Value) -> Option<Asked> {
    Some(Asked::Study {
        id: params["composition"]["id"].as_str()?.to_owned(),
        geometry: params["geometry"].as_str()?.to_owned(),
        composition: params["path"].as_str().map(str::to_owned),
        archive: BASE64_STANDARD
            .decode(result["archive"].as_str()?)
            .ok()?
            .into(),
    })
}

/// The saved run in the `result` of a simulation.
fn simulated(result: &Value) -> Option<Asked> {
    let saved = &result["saved"];
    Some(Asked::Simulated {
        id: saved["id"].as_str()?.to_owned(),
        store: saved["store"].as_str()?.into(),
    })
}

/// The attributes of the result `store`, or why there are none, in a sentence. (The reader of
/// stores is in a crate this one may not use; the type and its rules are the contract's.)
fn meta(store: &Path) -> Result<VoxelResultMeta, String> {
    let at = store.display();
    let root = store.join("zarr.json");
    // (a path that is not whole would be looked for in Studio's own folder)
    if !store.is_absolute() || !root.is_file() {
        return Err(format!(
            "The result is not on this machine: there is no store at {at}."
        ));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&root)
        .and_then(|file| file.take(ROOT_LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("{} cannot be read: {e}.", root.display()))?;
    if bytes.len() as u64 > ROOT_LIMIT {
        let most = ROOT_LIMIT >> 20;
        return Err(format!(
            "{} is larger than {most} MiB, the most Studio reads of it.",
            root.display()
        ));
    }
    let root: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("{} cannot be read: {e}.", root.display()))?;
    let mut attributes = root["attributes"]["voxstrata"].clone();
    if attributes["contract"] != RESULT_VOXEL_CONTRACT {
        return Err(format!(
            "The store at {at} is not a result of the voxel engine that Studio reads \
             ({RESULT_VOXEL_CONTRACT})."
        ));
    }
    // (the record of the run is not needed, and a damaged one does no harm)
    if let Some(attributes) = attributes.as_object_mut() {
        attributes.remove("provenance");
    }
    let damaged = |e: &dyn std::fmt::Display| format!("The result at {at} is damaged: {e}.");
    let meta: VoxelResultMeta = serde_json::from_value(attributes).map_err(|e| damaged(&e))?;
    meta.check().map_err(|e| damaged(&e))?;
    Ok(meta)
}
