//! The data-file worker: one thread that does every read.
//!
//! - **Latest revision wins.** The server keeps, for each open document, only the read it
//!   wants now. A read that a later revision replaced before it began is never made, so
//!   what waits behind a slow file system is bounded by the open documents.
//! - **A short wait.** After asking, the server waits a little for the answer, so a quick
//!   file system gives one publication per revision. If the worker is still busy with an
//!   earlier read, it does not wait at all.
//! - **Fair.** Of the reads wanted, the worker makes the one whose document has waited
//!   longest, so a document edited without pause does not keep the others waiting.
//! - **Polling.** Every so often the worker checks the stamps of the files it has read and
//!   reads again those that changed, since a client does not report every change (shared
//!   data is often outside its workspace).
//!
//! Every answer carries the identity of the read it answers; the server applies only those
//! that still match its document.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use lsp_types::Uri;
use nonmem_analysis::{DataFacts, DataPlan, DataStatus};

use super::{FileSystem, MAX_READ_BYTES, Read, Stamp, climbs, lexical};

/// Which read an answer is for. An answer applies only while all three still match the
/// document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Identity {
    /// Bumped by every open, so a close and a reopen at the same version differ.
    pub open_generation: u64,
    /// The text version.
    pub version: i32,
    /// Bumped by every read asked for, so a save or a watcher event during one version
    /// makes earlier answers stale.
    pub data_generation: u64,
}

/// One read to make.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub identity: Identity,
    pub plan: DataPlan,
    /// The control stream's own file.
    pub document: PathBuf,
    /// The data file, as the plan's path joined to the document's directory.
    pub target: PathBuf,
}

/// What a read found.
#[derive(Debug, Clone)]
pub(crate) struct Answer {
    pub uri: Uri,
    pub identity: Identity,
    /// `None` when the document is not a saved file: nothing can be said about a path
    /// relative to it.
    pub facts: Option<DataFacts>,
    /// Where the file system takes a target with `..`, when that is not where its text says.
    pub located: Option<PathBuf>,
    /// The request this answers. The worker also answers on its own after a poll.
    ticket: Option<u64>,
}

/// The read wanted for a document.
struct Want {
    ticket: u64,
    /// The ticket of the first read asked for this document that the worker has not begun:
    /// how long the document has waited.
    since: u64,
    begun: bool,
    job: Job,
}

type Wanted = Arc<Mutex<HashMap<Uri, Want>>>;

fn locked(wanted: &Wanted) -> MutexGuard<'_, HashMap<Uri, Want>> {
    // Nothing is left half-done under this lock, so what a panicking thread left is good.
    wanted.lock().unwrap_or_else(PoisonError::into_inner)
}

/// More answers than this never wait for the server: the worker waits instead.
const ANSWERS_WAITING: usize = 64;

/// The server's side of the worker.
pub(crate) struct DataWorker {
    wanted: Wanted,
    wake: Sender<()>,
    answers: Receiver<Answer>,
    tickets: u64,
    /// Reads asked for and not answered yet, by document.
    unanswered: HashMap<Uri, u64>,
}

impl DataWorker {
    /// Start the worker. `poll` is how often it checks the files it has read; zero turns
    /// polling off.
    pub fn start(fs: Arc<dyn FileSystem>, poll: Duration) -> std::io::Result<DataWorker> {
        let wanted = Wanted::default();
        let (wake, woken) = bounded(1);
        let (answer, answers) = bounded(ANSWERS_WAITING);
        let theirs = wanted.clone();
        std::thread::Builder::new()
            .name("nonmem-data-files".into())
            .spawn(move || work(&*fs, &theirs, &woken, &answer, poll))?;
        Ok(DataWorker {
            wanted,
            wake,
            answers,
            tickets: 0,
            unanswered: HashMap::new(),
        })
    }

    /// The channel answers arrive on. Pass each one taken from it to [`DataWorker::received`].
    pub fn answers(&self) -> Receiver<Answer> {
        self.answers.clone()
    }

    pub fn received(&mut self, answer: &Answer) {
        if answer.ticket.is_some() && self.unanswered.get(&answer.uri) == answer.ticket.as_ref() {
            self.unanswered.remove(&answer.uri);
        }
    }

    /// The document is closed or has no data file: nothing is wanted for it any more.
    pub fn forget(&mut self, uri: &Uri) {
        locked(&self.wanted).remove(uri);
        self.unanswered.remove(uri);
    }

    /// Ask for a read, and wait up to `wait` for its answer. Gives every answer that came
    /// meanwhile, in order, which may include answers for other documents and may lack
    /// this one: answers that come later arrive on [`DataWorker::answers`].
    pub fn ask(&mut self, uri: Uri, job: Job, wait: Duration) -> Vec<Answer> {
        // The worker has not answered an earlier read: it is slow or held, and waiting
        // behind it would hold the server too.
        let behind = !self.unanswered.is_empty();
        self.tickets += 1;
        let ticket = self.tickets;
        self.unanswered.insert(uri.clone(), ticket);
        {
            let mut wanted = locked(&self.wanted);
            // A read not yet begun keeps its place in the order when a later one replaces it.
            let since = wanted
                .get(&uri)
                .filter(|w| !w.begun)
                .map_or(ticket, |w| w.since);
            wanted.insert(
                uri.clone(),
                Want {
                    ticket,
                    since,
                    begun: false,
                    job,
                },
            );
        }
        // One token is enough: the worker reads everything wanted each time it wakes.
        let _ = self.wake.try_send(());
        let mut arrived = Vec::new();
        if behind {
            return arrived;
        }
        let deadline = Instant::now() + wait;
        while self.unanswered.get(&uri) == Some(&ticket) {
            let Ok(answer) = self.answers.recv_deadline(deadline) else {
                break;
            };
            self.received(&answer);
            arrived.push(answer);
        }
        arrived
    }
}

/// A read the worker made, kept to notice when its file changes.
struct Made {
    ticket: u64,
    job: Job,
    stamp: Stamp,
}

// A `Uri` hashes and compares by its text, which never changes; what is mutable inside it
// is a cache of its parsed parts.
#[allow(clippy::mutable_key_type)]
fn work(
    fs: &dyn FileSystem,
    wanted: &Wanted,
    woken: &Receiver<()>,
    answers: &Sender<Answer>,
    poll: Duration,
) {
    let mut made: HashMap<Uri, Made> = HashMap::new();
    let mut next_poll = Instant::now() + poll;
    loop {
        if !poll.is_zero() && Instant::now() >= next_poll {
            // Polls come before the next wanted read, so reads for one document cannot put
            // off noticing changes for the others.
            let uris: Vec<Uri> = made.keys().cloned().collect();
            for uri in uris {
                let current = locked(wanted).get(&uri).map(|w| w.ticket);
                let Some(m) = made.get_mut(&uri).filter(|m| Some(m.ticket) == current) else {
                    continue;
                };
                let stamp = fs.stamp(&m.job.target);
                if stamp == m.stamp {
                    continue;
                }
                m.stamp = stamp;
                log::debug!("{} changed; reading it again", m.job.target.display());
                let answer = look(fs, uri, &m.job, None);
                if answers.send(answer).is_err() {
                    return;
                }
            }
            next_poll = Instant::now() + poll;
        }
        // What is wanted is read again each time, so a read replaced meanwhile is not made,
        // and a closed document is no longer polled.
        let next = {
            let mut wanted = locked(wanted);
            made.retain(|uri, _| wanted.contains_key(uri));
            wanted
                .iter_mut()
                .filter(|(_, w)| !w.begun)
                .min_by_key(|(_, w)| w.since)
                .map(|(uri, w)| {
                    w.begun = true;
                    (uri.clone(), w.ticket, w.job.clone())
                })
        };
        if let Some((uri, ticket, job)) = next {
            // The stamp first: a change during the read is then noticed at the next poll.
            let stamp = fs.stamp(&job.target);
            let answer = look(fs, uri.clone(), &job, Some(ticket));
            made.insert(uri, Made { ticket, job, stamp });
            if answers.send(answer).is_err() {
                return;
            }
            continue;
        }
        let gone = if poll.is_zero() {
            woken.recv().is_err()
        } else {
            woken.recv_deadline(next_poll) == Err(RecvTimeoutError::Disconnected)
        };
        if gone {
            return;
        }
    }
}

/// Read a job's file. A failure while reading is reported as the file being unreadable,
/// and the worker lives on.
fn look(fs: &dyn FileSystem, uri: Uri, job: &Job, ticket: Option<u64>) -> Answer {
    let (facts, located) = catch_unwind(AssertUnwindSafe(|| read(fs, job))).unwrap_or_else(|_| {
        log::error!("reading {} failed", job.target.display());
        let status = DataStatus::Unreadable("the server failed while reading the file".into());
        (
            Some(DataFacts::without_file(job.plan.clone(), status)),
            None,
        )
    });
    Answer {
        uri,
        identity: job.identity,
        facts,
        located,
        ticket,
    }
}

fn read(fs: &dyn FileSystem, job: &Job) -> (Option<DataFacts>, Option<PathBuf>) {
    if !fs.is_file(&job.document) {
        return (None, None);
    }
    let located = if climbs(&job.target) {
        fs.locate(&job.target)
            .filter(|place| *place != lexical(&job.target))
    } else {
        None
    };
    let plan = &job.plan;
    let mut enough = |bytes: &[u8]| known(plan, bytes);
    let facts = match fs.read(&job.target, MAX_READ_BYTES, &mut enough) {
        Read::Missing => DataFacts::without_file(plan.clone(), DataStatus::Missing),
        Read::NotAFile => DataFacts::without_file(plan.clone(), DataStatus::NotAFile),
        Read::Unreadable(why) => DataFacts::without_file(plan.clone(), DataStatus::Unreadable(why)),
        Read::Bytes(bytes) => DataFacts::read(plan.clone(), &bytes),
    };
    (Some(facts), located)
}

/// Whether the complete lines read so far already give the facts: they hold the first
/// line that is not skipped.
fn known(plan: &DataPlan, bytes: &[u8]) -> bool {
    bytes.iter().rposition(|&b| b == b'\n').is_some_and(|end| {
        DataFacts::read(plan.clone(), &bytes[..end])
            .columns
            .is_some()
    })
}
