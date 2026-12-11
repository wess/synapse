pub mod drift;
mod eval;
mod evidence;
mod gram;
mod graph;
mod ingest;
mod model;
mod optimize;
mod origin;
mod prompt;
mod rank;
mod read;
mod redact;
mod rekey;
mod scope;
pub(crate) mod settings;
mod store;

pub(crate) use eval::checks as evalchecks;
pub use eval::{Case, Evaluation, Scored, cases};
pub use evidence::{EvidenceStatus, MemoryEvidence};
pub use graph::{Graph, Kind as NodeKind, Link, NODES, Node, Tie, build as buildmap, map};
pub use model::{
    Explanation, Memory, MemoryScope, Optimization, Ranked, RecallRequest, RecallResponse,
    Recalled, RememberRequest, RememberResponse, Settings, Stats,
};
pub use read::{MemoryPage, ReadRequest, ReadResponse};
pub use redact::{Redacted, redact};
pub use scope::{projectkey, projectroot};
pub use store::Brain;
pub(crate) use store::COLUMNS;
#[cfg(unix)]
pub(crate) use store::MAXBODY;
