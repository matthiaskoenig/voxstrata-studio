//! The model editor and its service. The editor is a page that speaks JSON-RPC 2.0 to a service of
//! its own (`python -m voxstrata_models.compose serve`), which Studio starts, watches and stops
//! ([`service`]). Studio stands between the two: the core ([`rpc`]) answers what Studio does itself,
//! tells of the studies and results that pass, and passes all else on to the service ([`upstream`]).
//! The host ([`host`]) puts the page and the core before the user's browser.

pub mod host;
pub mod rpc;
pub mod service;
pub mod upstream;
