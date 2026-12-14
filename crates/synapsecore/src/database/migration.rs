use crate::database::{Schema, backup, version};
use anyhow::{Context, Result};
use sqlx::SqlitePool;
use std::path::Path;

pub const LATEST: i64 = 25;

/// The vault's own schema, in its own file. One table today, with the numbered
/// migration around it anyway: the day it grows a column is not the day to
/// start keeping track of what a file has already had done to it.
pub const VAULTLATEST: i64 = 1;

struct Migration {
    version: i64,
    statements: &'static [&'static str],
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        statements: &[
            "CREATE VIRTUAL TABLE IF NOT EXISTS memory USING fts5(\
             body, source UNINDEXED, created UNINDEXED, tokenize='unicode61')",
            "CREATE TABLE IF NOT EXISTS setting(\
             key TEXT PRIMARY KEY, value TEXT NOT NULL)",
            "CREATE TABLE IF NOT EXISTS vault(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, created INTEGER NOT NULL)",
            "CREATE TABLE IF NOT EXISTS secret(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, vaultid INTEGER NOT NULL REFERENCES vault(id) ON DELETE CASCADE, \
             name TEXT NOT NULL, env TEXT NOT NULL, account TEXT NOT NULL UNIQUE, created INTEGER NOT NULL, \
             UNIQUE(vaultid, name), UNIQUE(vaultid, env))",
            "CREATE TABLE IF NOT EXISTS globalenv(\
             env TEXT PRIMARY KEY, secretid INTEGER NOT NULL UNIQUE REFERENCES secret(id) ON DELETE CASCADE)",
            "CREATE TABLE IF NOT EXISTS trust(\
             path TEXT PRIMARY KEY, digest TEXT NOT NULL, updated INTEGER NOT NULL)",
        ],
    },
    Migration {
        version: 2,
        statements: &[
            "CREATE TABLE memorymeta(\
             memoryid INTEGER PRIMARY KEY, \
             scope TEXT NOT NULL CHECK(scope IN ('global', 'project')), \
             project TEXT NOT NULL DEFAULT '', \
             native INTEGER NOT NULL DEFAULT 1 CHECK(native IN (0, 1)))",
            "INSERT INTO memorymeta(memoryid, scope, project, native) \
             SELECT rowid, 'global', '', 1 FROM memory",
            "CREATE INDEX memorymetascope ON memorymeta(scope, project)",
            "CREATE TABLE importbatch(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, provider TEXT NOT NULL, created INTEGER NOT NULL, \
             imported INTEGER NOT NULL DEFAULT 0, linked INTEGER NOT NULL DEFAULT 0, \
             skipped INTEGER NOT NULL DEFAULT 0, flagged INTEGER NOT NULL DEFAULT 0, \
             undone INTEGER NOT NULL DEFAULT 0 CHECK(undone IN (0, 1)))",
            "CREATE TABLE memoryorigin(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, \
             memoryid INTEGER NOT NULL REFERENCES memorymeta(memoryid) ON DELETE CASCADE, \
             batchid INTEGER NOT NULL REFERENCES importbatch(id) ON DELETE CASCADE, \
             provider TEXT NOT NULL, externalid TEXT NOT NULL, digest TEXT NOT NULL, path TEXT NOT NULL, \
             UNIQUE(provider, externalid))",
            "CREATE INDEX memoryoriginbatch ON memoryorigin(batchid)",
        ],
    },
    Migration {
        version: 3,
        statements: &[
            "CREATE TABLE meshagent(\
             name TEXT PRIMARY KEY, \
             role TEXT NOT NULL DEFAULT '', \
             capabilities TEXT NOT NULL DEFAULT '', \
             project TEXT NOT NULL DEFAULT '', \
             tool TEXT NOT NULL DEFAULT '', \
             cursor INTEGER NOT NULL DEFAULT 0, \
             registered INTEGER NOT NULL DEFAULT 1 CHECK(registered IN (0, 1)), \
             status TEXT NOT NULL DEFAULT '', \
             seen INTEGER NOT NULL DEFAULT 0)",
            "CREATE TABLE meshsub(\
             agent TEXT NOT NULL, channel TEXT NOT NULL, PRIMARY KEY(agent, channel))",
            "CREATE INDEX meshsubchannel ON meshsub(channel)",
            "CREATE TABLE meshmessage(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, \
             sender TEXT NOT NULL, \
             kind TEXT NOT NULL CHECK(kind IN ('direct', 'channel', 'broadcast')), \
             target TEXT, \
             body TEXT NOT NULL, \
             created INTEGER NOT NULL)",
            "CREATE INDEX meshmessagetarget ON meshmessage(target, id)",
            "CREATE TABLE meshworker(\
             name TEXT PRIMARY KEY, \
             role TEXT NOT NULL DEFAULT '', \
             program TEXT NOT NULL, \
             arguments TEXT NOT NULL DEFAULT '[]', \
             directory TEXT NOT NULL DEFAULT '', \
             keepalive INTEGER NOT NULL DEFAULT 1 CHECK(keepalive IN (0, 1)), \
             session TEXT, \
             supervisor INTEGER NOT NULL DEFAULT 0, \
             process INTEGER NOT NULL DEFAULT 0, \
             log TEXT NOT NULL DEFAULT '', \
             status TEXT NOT NULL DEFAULT '', \
             restarts INTEGER NOT NULL DEFAULT 0, \
             created INTEGER NOT NULL)",
        ],
    },
    Migration {
        version: 4,
        statements: &[
            // What Synapse copied where, so a later run can tell its own work
            // from a skill somebody wrote by hand under the same name.
            "CREATE TABLE skillinstall(\
             skill TEXT NOT NULL, \
             tool TEXT NOT NULL, \
             path TEXT NOT NULL, \
             digest TEXT NOT NULL, \
             source TEXT NOT NULL DEFAULT '', \
             installed INTEGER NOT NULL, \
             PRIMARY KEY(skill, tool))",
        ],
    },
    Migration {
        version: 5,
        statements: &[
            // When a memory was stored, kept beside its scope so the most
            // recent can be found from an index. It lives in the FTS table too,
            // but only as an unindexed column, so ordering by it there meant
            // reading every memory and sorting the lot to answer a question
            // about the newest handful.
            "ALTER TABLE memorymeta ADD COLUMN created INTEGER NOT NULL DEFAULT 0",
            "UPDATE memorymeta SET created = COALESCE(\
             (SELECT CAST(memory.created AS INTEGER) FROM memory \
             WHERE memory.rowid = memorymeta.memoryid), 0)",
            "CREATE INDEX memorymetacreated ON memorymeta(created DESC, memoryid DESC)",
        ],
    },
    Migration {
        version: 6,
        statements: &[
            // Whether this roster row is a person rather than an agent. Agents
            // are told a human is reachable and by what name, and the roster
            // has to be able to say which name that is — an agent that mistakes
            // a person for a worker delegates to them and parks.
            "ALTER TABLE meshagent ADD COLUMN human INTEGER NOT NULL DEFAULT 0 \
             CHECK(human IN (0, 1))",
        ],
    },
    Migration {
        version: 7,
        statements: &[
            // What an agent is doing, beside the state it is in. `working` says
            // a worker has not stalled; it does not say what it is working on,
            // and the only place that was legible before was its own log — which
            // meant reading another tool's stream format to find out.
            "ALTER TABLE meshagent ADD COLUMN note TEXT NOT NULL DEFAULT ''",
        ],
    },
    Migration {
        version: 8,
        statements: &[
            // What sync knows about a memory, beside the memory.
            //
            // Its own table rather than columns on `memory`, which is an FTS5
            // virtual table and a poor place for anything that is not searched,
            // and rather than `memorymeta`, which describes what a memory *is*
            // where this describes what has been done with it.
            //
            // `opid` is stored rather than recomputed. It is derived from the
            // record's content, so it could be worked out again on demand — but
            // applying a remote deletion would then mean recomputing an identity
            // for every memory in the store to find the one being removed, and
            // any later change to how identities are derived would quietly stop
            // deletions matching anything at all.
            //
            // `pushed` exists so a sync sends what is new instead of the whole
            // store. Re-sending everything would be correct — the server rejects
            // an identity it already holds — and would move the entire library
            // on every run.
            "CREATE TABLE memorysync(\
             memoryid INTEGER PRIMARY KEY REFERENCES memorymeta(memoryid) ON DELETE CASCADE, \
             opid TEXT NOT NULL UNIQUE, \
             pushed INTEGER NOT NULL DEFAULT 0 CHECK(pushed IN (0, 1)))",
            "CREATE INDEX memorysync_unpushed ON memorysync(pushed) WHERE pushed = 0",
        ],
    },
    Migration {
        version: 9,
        statements: &[
            // Which memory replaced this one, or 0 while it still stands.
            //
            // A correction used to be a second memory contradicting the first,
            // with nothing to say which one was current — recall returned both
            // and the ranking decided, so an agent could act on the version its
            // author had already retracted. Pointing at the replacement rather
            // than setting a flag means `memory show` can name it, and it costs
            // no second column.
            //
            // Superseded is not deleted. The memory stays readable, keeps its
            // id, and comes back with `memory restore` — the whole point of
            // hiding rather than removing is that a wrong correction is
            // reversible.
            "ALTER TABLE memorymeta ADD COLUMN superseded INTEGER NOT NULL DEFAULT 0",
            // Partial, because the rows worth finding this way are the live
            // ones and almost every row is live.
            "CREATE INDEX memorymetalive ON memorymeta(scope, project) WHERE superseded = 0",
        ],
    },
    Migration {
        version: 10,
        statements: &[
            // Which shelf an installed copy came from. A skill can now belong to
            // one project as well as to everybody, and the same name can exist
            // on both shelves at once in two different folders — so the tool and
            // the name no longer identify a copy on their own. SQLite cannot
            // widen a primary key in place, hence the rebuild.
            "ALTER TABLE skillinstall RENAME TO skillinstallold",
            "CREATE TABLE skillinstall(\
             shelf TEXT NOT NULL DEFAULT '', \
             skill TEXT NOT NULL, \
             tool TEXT NOT NULL, \
             path TEXT NOT NULL, \
             digest TEXT NOT NULL, \
             source TEXT NOT NULL DEFAULT '', \
             installed INTEGER NOT NULL, \
             PRIMARY KEY(shelf, skill, tool))",
            "INSERT INTO skillinstall(shelf, skill, tool, path, digest, source, installed) \
             SELECT '', skill, tool, path, digest, source, installed FROM skillinstallold",
            "DROP TABLE skillinstallold",
            // A skill an agent wrote, waiting for a person to approve it.
            //
            // The row *is* the proposal: approving deletes it and installs the
            // skill, rejecting deletes it and the skill with it. Nothing reaches
            // a tool's own skills folder while a row is here, which is what
            // makes teaching one free — a session that writes a mediocre skill
            // has cost the user a line in a list, not context in every session
            // on the machine.
            "CREATE TABLE skillproposal(\
             shelf TEXT NOT NULL DEFAULT '', \
             skill TEXT NOT NULL, \
             project TEXT NOT NULL DEFAULT '', \
             tool TEXT NOT NULL DEFAULT '', \
             note TEXT NOT NULL DEFAULT '', \
             created INTEGER NOT NULL, \
             PRIMARY KEY(shelf, skill))",
            // What a skill said before it was revised.
            //
            // A revision reaches every copy Synapse installed, so it changes how
            // sessions behave without anybody watching it happen. Keeping the
            // previous text is what makes that reversible, and it is the same
            // bargain `memorymeta.superseded` makes for a corrected memory:
            // nothing is hidden without a way back.
            "CREATE TABLE skillrevision(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, \
             shelf TEXT NOT NULL DEFAULT '', \
             skill TEXT NOT NULL, \
             body TEXT NOT NULL, \
             note TEXT NOT NULL DEFAULT '', \
             tool TEXT NOT NULL DEFAULT '', \
             created INTEGER NOT NULL)",
            "CREATE INDEX skillrevisionskill ON skillrevision(shelf, skill, id DESC)",
        ],
    },
    Migration {
        version: 11,
        statements: &[
            // Where secret values are kept became a choice in this release, and
            // the answer for a machine that already has some is settled here
            // rather than guessed at every read: anything stored before now is
            // in the Keychain, because that is the only place there was. A
            // fresh install runs this against an empty table, writes nothing,
            // and gets the encrypted store. Either way `vault migrate` is what
            // changes the answer, and it moves the values with it.
            "INSERT OR IGNORE INTO setting(key, value) \
             SELECT 'vault.backend', 'keychain' WHERE EXISTS(SELECT 1 FROM secret)",
        ],
    },
    Migration {
        version: 12,
        statements: &[
            // What a connection was made from, so a descriptor that moves in a
            // later release can say so instead of waiting to be guessed at. The
            // digest is of the descriptor text as it stood when Synapse set the
            // tool up; a different one now means this release would connect it
            // differently. Same bargain `skillinstall` makes for a skill.
            //
            // A machine that connected its tools before this release has no
            // rows here, and an absent row reads as "nothing to compare",
            // never as out of date — inventing a stale connection for every
            // existing user would be a worse lie than saying nothing.
            "CREATE TABLE IF NOT EXISTS toolconnect(             slug TEXT PRIMARY KEY, descriptor TEXT NOT NULL, connected INTEGER NOT NULL)",
        ],
    },
    Migration {
        version: 13,
        statements: &[
            // Search used to match words only as written, so a question about
            // "deploying" missed a memory that says "deploys", and a memory's
            // source — the topic it was filed under — could not be searched at
            // all. The table is rebuilt rather than altered because an FTS5
            // tokenizer is fixed when the table is made. Rowids are copied
            // across, because a memory's rowid is its id everywhere else.
            //
            // The old table is renamed out of the way first. Creating the new
            // one under a temporary name and renaming it after the drop fails
            // inside a transaction.
            "ALTER TABLE memory RENAME TO memoryold",
            "CREATE VIRTUAL TABLE memory USING fts5(\
             body, source, created UNINDEXED, tokenize='porter unicode61')",
            "INSERT INTO memory(rowid, body, source, created) \
             SELECT rowid, body, source, created FROM memoryold",
            "DROP TABLE memoryold",
            // A second index over the same rows, by three-character pieces,
            // which finds a fragment of an identifier or a word whose ending
            // the stemmer does not know. It is contentless — the text lives in
            // `memory` only — so every write to `memory` updates it too (see
            // `brain::gram`). Search ranks both and fuses the two lists.
            "CREATE VIRTUAL TABLE memorygram USING fts5(\
             body, source, content='', contentless_delete=1, tokenize='trigram')",
            "INSERT INTO memorygram(rowid, body, source) SELECT rowid, body, source FROM memory",
        ],
    },
    Migration {
        version: 14,
        statements: &[
            // Savings ledger: sizes only, never text. Local to this machine;
            // sync ignores it. See `usage`.
            "CREATE TABLE usage(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, \
             kind TEXT NOT NULL CHECK(kind IN ('session', 'recall', 'read')), \
             memories INTEGER NOT NULL DEFAULT 0, \
             reach INTEGER NOT NULL DEFAULT 0, \
             matched INTEGER NOT NULL DEFAULT 0, \
             sent INTEGER NOT NULL DEFAULT 0, \
             overhead INTEGER NOT NULL DEFAULT 0, \
             created INTEGER NOT NULL)",
            "CREATE INDEX usagecreated ON usage(created)",
        ],
    },
    Migration {
        version: 15,
        statements: &[
            "CREATE TABLE learningfeedback(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, project TEXT NOT NULL, \
             target TEXT NOT NULL, digest TEXT NOT NULL, lesson TEXT NOT NULL, session TEXT NOT NULL, \
             outcome TEXT NOT NULL CHECK(outcome IN ('helpful', 'failed', 'unresolved')), \
             verification TEXT NOT NULL DEFAULT 'reported' \
             CHECK(verification IN ('reported', 'checkpassed', 'checkfailed', 'checktimedout', 'confirmed', 'rejected')), \
             judgment TEXT NOT NULL DEFAULT 'unreviewed' CHECK(judgment IN ('unreviewed','accepted','rejected')), \
             checkstate TEXT NOT NULL DEFAULT 'none' CHECK(checkstate IN ('none','passed','failed','timedout')), \
             checked INTEGER NOT NULL DEFAULT 0, reviewed INTEGER NOT NULL DEFAULT 0, \
             unstable INTEGER NOT NULL DEFAULT 0 CHECK(unstable IN (0,1)), \
             problem TEXT NOT NULL, correction TEXT NOT NULL, evidence TEXT NOT NULL, \
             query TEXT NOT NULL DEFAULT '', expected TEXT NOT NULL DEFAULT '', \
             created INTEGER NOT NULL, updated INTEGER NOT NULL, \
             UNIQUE(project, target, digest, lesson, session))",
            "CREATE INDEX learningfeedbackproject ON learningfeedback(project, id DESC)",
            "CREATE INDEX learningfeedbacklesson ON learningfeedback(project, target, digest, lesson)",
            "CREATE INDEX learningfeedbackupdated ON learningfeedback(updated)",
            "CREATE TABLE driftresolution(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, project TEXT NOT NULL, fingerprint TEXT NOT NULL, \
             memoryid INTEGER NOT NULL REFERENCES memorymeta(memoryid) ON DELETE CASCADE, \
             disposition TEXT NOT NULL CHECK(disposition IN ('corrected', 'contextual', 'falsepositive')), \
             note TEXT NOT NULL, created INTEGER NOT NULL, UNIQUE(project, fingerprint))",
            "CREATE INDEX driftresolutioncreated ON driftresolution(created)",
            "CREATE INDEX driftresolutionmemory ON driftresolution(project,memoryid)",
            "CREATE TABLE learningcase(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, project TEXT NOT NULL, \
             feedback INTEGER REFERENCES learningfeedback(id) ON DELETE SET NULL, \
             query TEXT NOT NULL, expected TEXT NOT NULL, reviewed INTEGER NOT NULL DEFAULT 0 \
             CHECK(reviewed IN (0, 1)), dismissed INTEGER NOT NULL DEFAULT 0 CHECK(dismissed IN (0,1)), \
             created INTEGER NOT NULL, UNIQUE(project, query, expected))",
            "CREATE INDEX learningcaseproject ON learningcase(project, reviewed, id)",
            "CREATE TABLE learningpromotion(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, project TEXT NOT NULL, lesson TEXT NOT NULL, \
             feedback INTEGER NOT NULL REFERENCES learningfeedback(id) ON DELETE CASCADE, \
             skill TEXT NOT NULL, description TEXT NOT NULL, instructions TEXT NOT NULL, \
             origin TEXT NOT NULL DEFAULT 'repeated' CHECK(origin IN ('repeated','revision')), \
             state TEXT NOT NULL DEFAULT 'proposed' CHECK(state IN ('proposed', 'approved', 'rejected')), \
             created INTEGER NOT NULL, UNIQUE(project, lesson))",
            "CREATE INDEX learningpromotionproject ON learningpromotion(project, state, id)",
        ],
    },
    Migration {
        version: 16,
        statements: &[
            "CREATE TABLE presence(id TEXT PRIMARY KEY, tool TEXT NOT NULL, project TEXT NOT NULL, name TEXT NOT NULL DEFAULT '', status TEXT NOT NULL DEFAULT '', note TEXT NOT NULL DEFAULT '', slot INTEGER NOT NULL, started INTEGER NOT NULL, seen INTEGER NOT NULL, ended INTEGER NOT NULL DEFAULT 0)",
            "CREATE INDEX presenceseen ON presence(seen)",
            "CREATE TABLE sceneavatar(identity TEXT PRIMARY KEY, appearance INTEGER NOT NULL)",
        ],
    },
    Migration {
        version: 17,
        statements: &[
            "ALTER TABLE sceneavatar ADD COLUMN updated INTEGER NOT NULL DEFAULT 0",
            "UPDATE sceneavatar SET updated = CAST(strftime('%s', 'now') AS INTEGER)",
            "CREATE INDEX sceneavatarupdated ON sceneavatar(updated)",
        ],
    },
    Migration {
        version: 18,
        statements: &[
            "CREATE TABLE event(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, created INTEGER NOT NULL, \
             source TEXT NOT NULL, project TEXT NOT NULL DEFAULT '', agent TEXT NOT NULL DEFAULT '', \
             session TEXT NOT NULL DEFAULT '', level TEXT NOT NULL \
             CHECK(level IN ('trace','debug','info','warn','error')), \
             kind TEXT NOT NULL, message TEXT NOT NULL, fields TEXT NOT NULL DEFAULT '{}', \
             runid TEXT NOT NULL DEFAULT '', traceid TEXT NOT NULL DEFAULT '')",
            "CREATE INDEX eventcreated ON event(created DESC,id DESC)",
            "CREATE INDEX eventproject ON event(project,id DESC)",
            "CREATE INDEX eventrun ON event(runid,id) WHERE runid != ''",
            "CREATE TABLE run(\
             id TEXT PRIMARY KEY, project TEXT NOT NULL DEFAULT '', harness TEXT NOT NULL DEFAULT '', \
             status TEXT NOT NULL CHECK(status IN ('queued','running','waiting','succeeded','failed','cancelled')), \
             input TEXT NOT NULL DEFAULT '{}', output TEXT NOT NULL DEFAULT '', error TEXT NOT NULL DEFAULT '', \
             replayof TEXT NOT NULL DEFAULT '', leaseowner TEXT NOT NULL DEFAULT '', \
             leaseuntil INTEGER NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0, \
             maxattempts INTEGER NOT NULL DEFAULT 3, created INTEGER NOT NULL, updated INTEGER NOT NULL)",
            "CREATE INDEX runupdated ON run(updated DESC,id DESC)",
            "CREATE INDEX runproject ON run(project,updated DESC)",
            "CREATE TABLE runstep(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, runid TEXT NOT NULL REFERENCES run(id) ON DELETE CASCADE, \
             name TEXT NOT NULL, status TEXT NOT NULL \
             CHECK(status IN ('queued','running','succeeded','failed','cancelled')), \
             input TEXT NOT NULL DEFAULT '{}', output TEXT NOT NULL DEFAULT '', error TEXT NOT NULL DEFAULT '', \
             started INTEGER NOT NULL DEFAULT 0, ended INTEGER NOT NULL DEFAULT 0)",
            "CREATE INDEX runsteprun ON runstep(runid,id)",
            "CREATE TABLE artifact(\
             digest TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT NOT NULL, media TEXT NOT NULL, \
             path TEXT NOT NULL, size INTEGER NOT NULL, created INTEGER NOT NULL)",
            "CREATE TABLE runartifact(\
             runid TEXT NOT NULL REFERENCES run(id) ON DELETE CASCADE, \
             digest TEXT NOT NULL REFERENCES artifact(digest) ON DELETE RESTRICT, role TEXT NOT NULL, \
             PRIMARY KEY(runid,digest,role))",
            "CREATE TABLE capability(\
             subject TEXT NOT NULL, kind TEXT NOT NULL, resource TEXT NOT NULL, \
             decision TEXT NOT NULL CHECK(decision IN ('allow','deny')), digest TEXT NOT NULL DEFAULT '', \
             updated INTEGER NOT NULL, PRIMARY KEY(subject,kind,resource))",
            "CREATE TABLE trigger(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, \
             kind TEXT NOT NULL CHECK(kind IN ('schedule','event','dependency')), spec TEXT NOT NULL, \
             enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)), \
             next INTEGER NOT NULL DEFAULT 0, lastrun INTEGER NOT NULL DEFAULT 0, \
             created INTEGER NOT NULL, updated INTEGER NOT NULL)",
            "CREATE INDEX triggerdue ON trigger(enabled,next) WHERE enabled = 1",
            "CREATE TABLE route(\
             name TEXT PRIMARY KEY, endpoint TEXT NOT NULL, model TEXT NOT NULL DEFAULT '', \
             priority INTEGER NOT NULL DEFAULT 100, local INTEGER NOT NULL DEFAULT 1 CHECK(local IN (0,1)), \
             enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)), \
             created INTEGER NOT NULL, updated INTEGER NOT NULL)",
            "CREATE INDEX routechoice ON route(enabled,priority,name)",
            "CREATE TABLE evaluation(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, runid TEXT NOT NULL REFERENCES run(id) ON DELETE CASCADE, \
             expected TEXT NOT NULL, actual TEXT NOT NULL, score REAL NOT NULL, note TEXT NOT NULL DEFAULT '', \
             created INTEGER NOT NULL)",
            "CREATE INDEX evaluationrun ON evaluation(runid,id)",
            "DROP TABLE sceneavatar",
        ],
    },
    Migration {
        version: 19,
        statements: &["ALTER TABLE trigger ADD COLUMN claimed INTEGER NOT NULL DEFAULT 0"],
    },
    Migration {
        version: 20,
        statements: &[
            "ALTER TABLE run ADD COLUMN parent TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE run ADD COLUMN title TEXT NOT NULL DEFAULT ''",
            "CREATE INDEX runparent ON run(parent,created) WHERE parent != ''",
            "CREATE TABLE runchange(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, \
             runid TEXT NOT NULL REFERENCES run(id) ON DELETE CASCADE, \
             stepid INTEGER REFERENCES runstep(id) ON DELETE SET NULL, \
             path TEXT NOT NULL, operation TEXT NOT NULL \
             CHECK(operation IN ('create','modify','delete','rename')), \
             previouspath TEXT NOT NULL DEFAULT '', beforedigest TEXT NOT NULL DEFAULT '', \
             afterdigest TEXT NOT NULL DEFAULT '', summary TEXT NOT NULL DEFAULT '', \
             created INTEGER NOT NULL)",
            "CREATE INDEX runchangerun ON runchange(runid,id)",
            "CREATE TABLE runcheckpoint(\
             id TEXT PRIMARY KEY, runid TEXT NOT NULL REFERENCES run(id) ON DELETE CASCADE, \
             parent TEXT NOT NULL DEFAULT '', label TEXT NOT NULL DEFAULT '', \
             root TEXT NOT NULL, manifest TEXT NOT NULL REFERENCES artifact(digest) ON DELETE RESTRICT, \
             state TEXT NOT NULL DEFAULT '{}', restored INTEGER NOT NULL DEFAULT 0, \
             created INTEGER NOT NULL)",
            "CREATE INDEX runcheckpointrun ON runcheckpoint(runid,created,id)",
            "CREATE TABLE runworkspace(\
             id TEXT PRIMARY KEY, runid TEXT NOT NULL UNIQUE REFERENCES run(id) ON DELETE CASCADE, \
             root TEXT NOT NULL, path TEXT NOT NULL, branch TEXT NOT NULL DEFAULT '', \
             base TEXT NOT NULL DEFAULT '', status TEXT NOT NULL DEFAULT 'ready' \
             CHECK(status IN ('creating','ready','merging','merged','failed','removed')), \
             created INTEGER NOT NULL, updated INTEGER NOT NULL)",
            "CREATE INDEX runworkspacestatus ON runworkspace(status,updated)",
            "CREATE TABLE runreview(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, \
             runid TEXT NOT NULL REFERENCES run(id) ON DELETE CASCADE, reviewer TEXT NOT NULL DEFAULT '', \
             verdict TEXT NOT NULL DEFAULT 'pending' \
             CHECK(verdict IN ('pending','approved','changes')), \
             summary TEXT NOT NULL DEFAULT '', checks TEXT NOT NULL DEFAULT '[]', \
             reasoning TEXT NOT NULL DEFAULT '', concerns TEXT NOT NULL DEFAULT '[]', \
             created INTEGER NOT NULL, updated INTEGER NOT NULL)",
            "CREATE INDEX runreviewrun ON runreview(runid,id)",
            "CREATE TABLE runcomment(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, \
             runid TEXT NOT NULL REFERENCES run(id) ON DELETE CASCADE, \
             reviewid INTEGER REFERENCES runreview(id) ON DELETE CASCADE, \
             author TEXT NOT NULL DEFAULT '', targetkind TEXT NOT NULL \
             CHECK(targetkind IN ('run','event','step','artifact','change','file')), \
             target TEXT NOT NULL DEFAULT '', line INTEGER NOT NULL DEFAULT 0, \
             body TEXT NOT NULL, parent INTEGER REFERENCES runcomment(id) ON DELETE CASCADE, \
             resolved INTEGER NOT NULL DEFAULT 0 CHECK(resolved IN (0,1)), \
             created INTEGER NOT NULL, updated INTEGER NOT NULL)",
            "CREATE INDEX runcommentrun ON runcomment(runid,id)",
            "CREATE INDEX runcommentreview ON runcomment(reviewid,id) WHERE reviewid IS NOT NULL",
            "CREATE TABLE runner(\
             id TEXT PRIMARY KEY, name TEXT NOT NULL, endpoint TEXT NOT NULL DEFAULT '', \
             capabilities TEXT NOT NULL DEFAULT '[]', status TEXT NOT NULL DEFAULT 'offline' \
             CHECK(status IN ('online','busy','draining','offline')), local INTEGER NOT NULL DEFAULT 1 \
             CHECK(local IN (0,1)), lastseen INTEGER NOT NULL DEFAULT 0, \
             created INTEGER NOT NULL, updated INTEGER NOT NULL)",
            "CREATE INDEX runnerstatus ON runner(status,lastseen DESC)",
            "CREATE TABLE runpreview(\
             id TEXT PRIMARY KEY, runid TEXT NOT NULL REFERENCES run(id) ON DELETE CASCADE, \
             runnerid TEXT NOT NULL REFERENCES runner(id) ON DELETE CASCADE, \
             url TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'starting' \
             CHECK(status IN ('starting','ready','stopped','failed','expired')), \
             expires INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL, updated INTEGER NOT NULL)",
            "CREATE INDEX runpreviewrun ON runpreview(runid,updated DESC)",
        ],
    },
    Migration {
        version: 21,
        statements: &[
            "CREATE INDEX eventlevelcreated ON event(level,created DESC)",
            "CREATE INDEX runstatusupdated ON run(status,updated DESC,id DESC)",
            "CREATE INDEX runcommentopen ON runcomment(runid,resolved,id DESC)",
        ],
    },
    Migration {
        version: 22,
        statements: &[
            // Local policy observations. These hold names and bounded numeric outcomes, never
            // prompts or output. The policy may rank an already eligible choice; it cannot make
            // one eligible.
            "CREATE TABLE policydecision(\
             id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, context TEXT NOT NULL, \
             baseline TEXT NOT NULL, selected TEXT NOT NULL, recommendation TEXT NOT NULL, \
             mode TEXT NOT NULL CHECK(mode IN ('baseline','shadow','explore','learned','observed')), \
             confidence REAL NOT NULL DEFAULT 0, reason TEXT NOT NULL DEFAULT '', \
             runid TEXT NOT NULL DEFAULT '', reward REAL, duration INTEGER NOT NULL DEFAULT 0, \
             created INTEGER NOT NULL, updated INTEGER NOT NULL)",
            "CREATE INDEX policydecisioncontext ON policydecision(kind,context,id DESC)",
            "CREATE INDEX policydecisionrun ON policydecision(runid,id DESC) WHERE runid != ''",
            "CREATE INDEX policydecisioncreated ON policydecision(created)",
            "CREATE TABLE policyarm(\
             kind TEXT NOT NULL, context TEXT NOT NULL, action TEXT NOT NULL, \
             trials INTEGER NOT NULL DEFAULT 0, reward REAL NOT NULL DEFAULT 0, \
             duration INTEGER NOT NULL DEFAULT 0, updated INTEGER NOT NULL, \
             PRIMARY KEY(kind,context,action))",
            "CREATE INDEX policyarmupdated ON policyarm(updated)",
            "CREATE TABLE policystate(\
             kind TEXT NOT NULL, context TEXT NOT NULL, version INTEGER NOT NULL DEFAULT 1, \
             enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)), \
             disableduntil INTEGER NOT NULL DEFAULT 0, regressions INTEGER NOT NULL DEFAULT 0, \
             baselinetrials INTEGER NOT NULL DEFAULT 0, baselinereward REAL NOT NULL DEFAULT 0, \
             learnedtrials INTEGER NOT NULL DEFAULT 0, learnedreward REAL NOT NULL DEFAULT 0, \
             updated INTEGER NOT NULL, PRIMARY KEY(kind,context))",
        ],
    },
    Migration {
        version: 23,
        statements: &[
            // Optional evidence for implementation-derived project memory. The wire format stays
            // untouched: these hashes describe this checkout and are deliberately local.
            "CREATE TABLE memoryevidence(\
             memoryid INTEGER NOT NULL REFERENCES memorymeta(memoryid) ON DELETE CASCADE, \
             path TEXT NOT NULL, digest TEXT NOT NULL, PRIMARY KEY(memoryid,path))",
            "CREATE INDEX memoryevidencepath ON memoryevidence(path)",
        ],
    },
    Migration {
        version: 24,
        statements: &[
            "CREATE TABLE memorysyncdirty(\
             memoryid INTEGER PRIMARY KEY REFERENCES memorymeta(memoryid) ON DELETE CASCADE)",
            "CREATE TABLE memorysyncapplying(slot INTEGER PRIMARY KEY CHECK(slot = 1))",
            "UPDATE memorymeta SET superseded = 0 WHERE superseded = memoryid",
            "INSERT INTO memorysyncdirty SELECT memoryid FROM memorymeta WHERE superseded != 0",
            "CREATE INDEX memorymetareplacement ON memorymeta(superseded) WHERE superseded != 0",
            "CREATE TRIGGER memorysyncsuperseded AFTER UPDATE OF superseded ON memorymeta \
             WHEN old.superseded != new.superseded \
               AND NOT EXISTS (SELECT 1 FROM memorysyncapplying) BEGIN \
               INSERT OR IGNORE INTO memorysyncdirty VALUES (new.memoryid); \
             END",
            "CREATE TRIGGER memorysyncrestore AFTER DELETE ON memorymeta BEGIN \
               UPDATE memorymeta SET superseded = 0 \
                 WHERE superseded = old.memoryid AND superseded != 0; \
             END",
            "CREATE TABLE memorysynccorrection(\
             source TEXT PRIMARY KEY, replacement TEXT, revision INTEGER NOT NULL, \
             changeid TEXT NOT NULL, pushed INTEGER NOT NULL CHECK(pushed IN (0, 1)), \
             orphan INTEGER NOT NULL CHECK(orphan IN (0, 1)))",
            "CREATE INDEX memorysynccorrectiontarget ON memorysynccorrection(replacement) \
             WHERE replacement IS NOT NULL",
            "CREATE INDEX memorysynccorrectionpending ON memorysynccorrection(pushed) \
             WHERE pushed = 0",
            "CREATE INDEX memorysynccorrectionorphans ON memorysynccorrection(orphan) \
             WHERE orphan = 1",
            "CREATE TRIGGER memorysyncsourcegone AFTER DELETE ON memorysync BEGIN \
               UPDATE memorysynccorrection SET orphan = 1 WHERE source = old.opid; \
             END",
            "CREATE TRIGGER memorysyncsourcechanged AFTER UPDATE OF opid ON memorysync \
             WHEN old.opid != new.opid BEGIN \
               UPDATE memorysynccorrection SET orphan = 1 WHERE source = old.opid; \
               UPDATE memorysynccorrection SET orphan = 0 WHERE source = new.opid; \
             END",
        ],
    },
    Migration {
        version: 25,
        statements: &[
            // Which process table a stored process id belongs to. Containers
            // sharing one data volume each number their own processes, so an
            // id alone cannot be asked about. Empty is a row from before, and
            // reads as local, which it was.
            "ALTER TABLE meshworker ADD COLUMN host TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE presence ADD COLUMN host TEXT NOT NULL DEFAULT ''",
        ],
    },
];

/// `vault.db`. One row per secret, holding a sealed envelope and nothing else:
/// the account name is already in `brain.db`, and repeating it here is what
/// lets the envelope authenticate the name it was sealed under.
const VAULTMIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    statements: &["CREATE TABLE IF NOT EXISTS secretvalue(\
         account TEXT PRIMARY KEY, envelope BLOB NOT NULL, updated INTEGER NOT NULL)"],
}];

pub async fn run(pool: &SqlitePool, path: &Path, existed: bool, schema: Schema) -> Result<()> {
    let (migrations, latest) = match schema {
        Schema::Brain => (MIGRATIONS, LATEST),
        Schema::Vault => (VAULTMIGRATIONS, VAULTLATEST),
    };
    let current = version(pool).await?;
    // Name the way out. This is the one error a person cannot reason their way
    // through from the message alone: the store is fine, nothing is corrupt,
    // and the fix is to upgrade the thing reporting it — but "version 12 is
    // newer than this release supports" reads like a broken database and
    // sends people looking for a backup to restore. It happens whenever a
    // newer Synapse has opened the same folder: a development build, or an app
    // upgraded on one machine and syncing to another that was not.
    anyhow::ensure!(
        current <= latest,
        "this store is at schema {current} and Synapse {} only understands {latest}. \
         Something newer has opened it — upgrade Synapse and try again. \
         Your memory is intact, and a pre-migration copy is in the `backups` folder.",
        env!("CARGO_PKG_VERSION")
    );
    if current == latest {
        return Ok(());
    }
    if existed {
        backup::create(pool, path, &format!("v{current}"))
            .await
            .context("could not create the pre-migration backup")?;
    }

    let mut transaction = pool.begin().await?;
    let current = sqlx::query_scalar::<_, i64>("PRAGMA user_version")
        .fetch_one(&mut *transaction)
        .await?;
    for migration in migrations.iter().filter(|item| item.version > current) {
        for statement in migration.statements {
            sqlx::query(statement).execute(&mut *transaction).await?;
        }
        sqlx::query(&format!("PRAGMA user_version = {}", migration.version))
            .execute(&mut *transaction)
            .await?;
    }
    transaction
        .commit()
        .await
        .context("could not commit database migrations")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;

    async fn oldstore(path: &Path, version: i64) -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .connect_with(
                SqliteConnectOptions::from_str("sqlite://test")
                    .unwrap()
                    .filename(path)
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        for migration in MIGRATIONS.iter().filter(|item| item.version <= version) {
            for statement in migration.statements {
                sqlx::query(statement).execute(&pool).await.unwrap();
            }
        }
        sqlx::query(&format!("PRAGMA user_version = {version}"))
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    /// A machine that stored secrets before the encrypted vault existed has to
    /// keep resolving them, and one that stored none has no reason to be sent
    /// to a Keychain it may not have.
    #[tokio::test]
    async fn only_a_store_that_already_holds_secrets_is_pinned_to_the_keychain() {
        let directory = tempfile::tempdir().unwrap();

        let existing = directory.path().join("existing.db");
        let pool = oldstore(&existing, 10).await;
        sqlx::query("INSERT INTO vault(name, created) VALUES ('work', 1)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO secret(vaultid, name, env, account, created) \
             VALUES (1, 'token', 'TOKEN', 'work.token', 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        run(&pool, &existing, true, Schema::Brain).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT value FROM setting WHERE key = 'vault.backend'"
            )
            .fetch_optional(&pool)
            .await
            .unwrap()
            .as_deref(),
            Some("keychain")
        );

        let empty = directory.path().join("empty.db");
        let pool = oldstore(&empty, 10).await;
        run(&pool, &empty, true, Schema::Brain).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT value FROM setting WHERE key = 'vault.backend'"
            )
            .fetch_optional(&pool)
            .await
            .unwrap(),
            None
        );
    }

    /// Every shipped migration has to survive being applied to a store that
    /// stopped at the version before it. Creating a fresh database only proves
    /// the statements parse; this proves they run against data somebody has.
    ///
    /// It is written against `LATEST - 1` rather than a fixed number, so it
    /// keeps testing the newest migration without being edited.
    #[tokio::test]
    async fn a_store_from_the_previous_release_migrates_with_its_memories_intact() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("brain.db");
        let pool = SqlitePoolOptions::new()
            .connect_with(
                SqliteConnectOptions::from_str("sqlite://test")
                    .unwrap()
                    .filename(&path)
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        let previous = LATEST - 1;
        for migration in MIGRATIONS.iter().filter(|item| item.version <= previous) {
            for statement in migration.statements {
                sqlx::query(statement).execute(&pool).await.unwrap();
            }
        }
        sqlx::query(&format!("PRAGMA user_version = {previous}"))
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO memory(body, source, created) VALUES ('older', 'test', 1)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO memorymeta(memoryid, scope, project, native, created) \
             VALUES (1, 'global', '', 1, 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        run(&pool, &path, false, Schema::Brain).await.unwrap();

        assert_eq!(version(&pool).await.unwrap(), LATEST);
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT body FROM memory WHERE rowid = 1")
                .fetch_one(&pool)
                .await
                .unwrap(),
            "older"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT superseded FROM memorymeta WHERE memoryid = 1")
                .fetch_one(&pool)
                .await
                .unwrap(),
            0,
            "a memory written before the column existed still stands"
        );
        let scene: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='sceneavatar'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(scene, 0, "the retired graphics table is removed");
    }
}
