use super::store;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use synapsecore::brain::{Brain, MemoryScope, Optimization};
use synapsecore::sync::{self, Config};
use synapsesync::correction::Correction;
use synapsesync::{
    Key, Numbered, Op, PullRequest, PullResponse, PushRequest, PushResponse, Record, Scope,
};

struct Relay {
    address: std::net::SocketAddr,
    operations: Arc<Mutex<Vec<Numbered>>>,
    thread: Option<JoinHandle<()>>,
}

impl Relay {
    fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let operations = Arc::new(Mutex::new(Vec::new()));
        let log = operations.clone();
        let thread = thread::spawn(move || {
            for stream in listener.incoming() {
                let stream = stream.unwrap();
                if !serve(stream, &log) {
                    break;
                }
            }
        });
        Self {
            address,
            operations,
            thread: Some(thread),
        }
    }

    fn config(&self) -> Config {
        Config {
            server: format!("http://{}", self.address),
            token: "test-token-for-local-relay".into(),
            key: Key::new([32; 32]),
        }
    }

    fn append(&self, op: Op) {
        append(&mut self.operations.lock().unwrap(), op);
    }

    fn head(&self) -> i64 {
        self.operations.lock().unwrap().len() as i64
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = TcpStream::connect(self.address);
        self.thread.take().unwrap().join().unwrap();
    }
}

fn append(log: &mut Vec<Numbered>, op: Op) {
    if log.iter().any(|record| record.opid == op.opid) {
        return;
    }
    log.push(Numbered {
        seq: log.len() as i64 + 1,
        opid: op.opid,
        envelope: op.envelope,
    });
}

fn serve(stream: TcpStream, log: &Mutex<Vec<Numbered>>) -> bool {
    let mut stream = BufReader::new(stream);
    let mut request = String::new();
    if stream.read_line(&mut request).unwrap() == 0 {
        return false;
    }
    let mut length = 0;
    loop {
        let mut header = String::new();
        stream.read_line(&mut header).unwrap();
        if header.trim().is_empty() {
            break;
        }
        if let Some((key, value)) = header.split_once(':') {
            if key.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap();
            }
        }
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    let mut log = log.lock().unwrap();
    let response = if request.starts_with("POST /push ") {
        let previous = log.len();
        for op in serde_json::from_slice::<PushRequest>(&body).unwrap().ops {
            append(&mut log, op);
        }
        serde_json::to_string(&PushResponse {
            accepted: log.len() - previous,
            head: log.len() as i64,
        })
        .unwrap()
    } else {
        assert!(request.starts_with("POST /pull "));
        let request: PullRequest = serde_json::from_slice(&body).unwrap();
        let ops = log
            .iter()
            .filter(|op| op.seq > request.since)
            .take(request.limit as usize)
            .cloned()
            .collect::<Vec<_>>();
        let head = log.len() as i64;
        let more = ops.last().is_some_and(|op| op.seq < head);
        serde_json::to_string(&PullResponse { ops, head, more }).unwrap()
    };
    write!(
        stream.get_mut(),
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
        response.len()
    )
    .unwrap();
    true
}

async fn remember(brain: &Brain, body: &str) -> i64 {
    brain
        .rememberscoped(body, None, MemoryScope::Global, None)
        .await
        .unwrap()
}

async fn recall(brain: &Brain, query: &str) -> Vec<String> {
    brain
        .recallscoped(query, 8, Some(Optimization::Lean), None)
        .await
        .unwrap()
        .1
        .into_iter()
        .map(|memory| memory.body)
        .collect()
}

#[tokio::test]
async fn explicit_corrections_and_restores_converge_without_deleting_either_memory() {
    let relay = Relay::start();
    let config = relay.config();
    let (first, first_dir) = store().await;
    let (second, _second_dir) = store().await;
    let old = remember(&first, "Orchard production retries twice.").await;
    let new = remember(&first, "Orchard production retries five times.").await;
    remember(&second, "A local record makes the row numbers differ.").await;
    let folder = first_dir.path().join("absolute");
    std::fs::create_dir(&folder).unwrap();
    first
        .rememberscoped(
            "Local project marker memory.",
            None,
            MemoryScope::Project,
            Some(&folder),
        )
        .await
        .unwrap();
    first.supersede(old, new).await.unwrap();

    assert_eq!(sync::push(&first, &config).await.unwrap(), 3);
    assert_eq!(sync::pull(&second, &config).await.unwrap(), (3, 3, 0));
    assert_eq!(
        recall(&second, "Orchard production retries").await,
        ["Orchard production retries five times."]
    );
    assert!(
        second
            .search("Local project marker", 10)
            .await
            .unwrap()
            .iter()
            .all(|row| !row.body.starts_with("Local project"))
    );
    let hidden = second.search("twice", 10).await.unwrap().remove(0);
    assert_ne!(hidden.id, old);
    assert_ne!(hidden.superseded, 0);
    assert_eq!(
        sync::push(&second, &config).await.unwrap(),
        1,
        "only the unrelated local record is new"
    );
    assert_eq!(sync::pull(&first, &config).await.unwrap().2, 0);
    assert_eq!(relay.head(), 4);

    assert!(second.unsupersede(hidden.id).await.unwrap());
    assert_eq!(sync::push(&second, &config).await.unwrap(), 1);
    sync::pull(&first, &config).await.unwrap();
    assert_eq!(first.memory(old).await.unwrap().unwrap().superseded, 0);
    assert_eq!(recall(&first, "Orchard production retries").await.len(), 2);
    assert_eq!(sync::push(&first, &config).await.unwrap(), 0);
}

#[tokio::test]
async fn upgrading_a_cursor_replays_corrections_and_repairs_out_of_order_endpoints() {
    let relay = Relay::start();
    let config = relay.config();
    let (brain, _dir) = store().await;
    let old = remember(&brain, "Orchard production rollbacks use a mutable tag.").await;
    assert_eq!(sync::push(&brain, &config).await.unwrap(), 1);
    let source = relay.operations.lock().unwrap()[0].opid.clone();
    let replacement = Record::Put {
        body: "Orchard production rollbacks use an immutable digest.".into(),
        source: "".into(),
        scope: Scope::Global,
        project: "".into(),
        created: 123,
    };
    let replacementid = synapsesync::opid(&replacement);
    let correction = Correction {
        source: source.clone(),
        replacement: Some(replacementid.clone()),
        revision: 1,
    };
    let encrypted = correction.seal(&config.key).unwrap();
    assert!(synapsesync::open(&config.key, &correction.id(), &encrypted).is_err());
    relay.append(Op {
        opid: correction.id(),
        envelope: encrypted,
    });
    brain.setpreference(sync::CURSOR, "2").await.unwrap();

    assert_eq!(sync::pull(&brain, &config).await.unwrap(), (0, 1, 0));
    assert_eq!(brain.memory(old).await.unwrap().unwrap().superseded, 0);
    assert_eq!(sync::pull(&brain, &config).await.unwrap(), (0, 0, 0));
    relay.append(Op {
        opid: replacementid.clone(),
        envelope: synapsesync::seal(&config.key, &replacementid, &replacement).unwrap(),
    });
    assert_eq!(sync::pull(&brain, &config).await.unwrap(), (1, 1, 0));
    assert_ne!(brain.memory(old).await.unwrap().unwrap().superseded, 0);
    assert_eq!(
        recall(&brain, "Orchard production rollbacks").await,
        ["Orchard production rollbacks use an immutable digest."]
    );

    let conflicting = Correction {
        source,
        replacement: None,
        revision: 1,
    };
    let restore_wins = conflicting.id() > correction.id();
    relay.append(Op {
        opid: conflicting.id(),
        envelope: conflicting.seal(&config.key).unwrap(),
    });
    sync::pull(&brain, &config).await.unwrap();
    assert_eq!(
        brain.memory(old).await.unwrap().unwrap().superseded == 0,
        restore_wins
    );
    let restore = Correction {
        revision: 2,
        ..conflicting
    };
    relay.append(Op {
        opid: restore.id(),
        envelope: restore.seal(&config.key).unwrap(),
    });
    sync::pull(&brain, &config).await.unwrap();
    assert_eq!(brain.memory(old).await.unwrap().unwrap().superseded, 0);
}

#[tokio::test]
async fn a_relay_cannot_accumulate_unbounded_corrections_without_source_memories() {
    let relay = Relay::start();
    let config = relay.config();
    let (brain, _dir) = store().await;
    for number in 0..530 {
        let correction = Correction {
            source: format!("{number:064x}"),
            replacement: None,
            revision: 1,
        };
        relay.append(Op {
            opid: correction.id(),
            envelope: correction.seal(&config.key).unwrap(),
        });
    }
    assert_eq!(sync::pull(&brain, &config).await.unwrap(), (530, 530, 0));
    let held: i64 =
        sqlx::query_scalar("SELECT count(*) FROM memorysynccorrection WHERE orphan = 1")
            .fetch_one(brain.pool())
            .await
            .unwrap();
    assert_eq!(held, 512);
    assert_eq!(brain.stats().await.unwrap().entries, 0);
}
