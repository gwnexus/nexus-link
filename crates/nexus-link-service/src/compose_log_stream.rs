//! Live log stream of the compose stack without `docker compose`.
//!
//! Like `compose_logs`, this finds the containers by label and never opens
//! the compose directory. Each container is followed by its own
//! `docker logs --follow`; the lines are merged in order of arrival.
//!
//! `docker logs --follow` ends when its container stops. The running
//! containers are therefore listed again at an interval, and restarted,
//! recreated or new ones are followed from where the stream left off.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::{Instant, MissedTickBehavior, interval_at, timeout};
use tokio_stream::Stream;
use tracing::warn;

use crate::compose_logs::{DOCKER, MAX_ERROR_LEN, StackContainer, find_containers, truncate_str};

/// How often the running containers are listed again.
const RELIST_INTERVAL: Duration = Duration::from_secs(5);
/// Timeout for one container listing.
const LIST_TIMEOUT: Duration = Duration::from_secs(10);
/// Lines buffered for a slow client before the followers have to wait.
const BUFFERED_LINES: usize = 256;
/// Listings in a row without a running container that end the stream. More
/// than one, so that a restart of the whole stack does not end it.
const MAX_IDLE_LISTINGS: u32 = 2;

pub struct FollowRequest {
    program: String,
    compose_dir: PathBuf,
    service: Option<String>,
    tail: u32,
    relist_interval: Duration,
}

impl FollowRequest {
    /// `service` must have passed `compose_logs::valid_service_name`.
    pub fn new(compose_dir: PathBuf, service: Option<String>, tail: u32) -> Self {
        Self {
            program: DOCKER.to_string(),
            compose_dir,
            service,
            tail,
            relist_interval: RELIST_INTERVAL,
        }
    }

    async fn containers(&self, all: bool) -> Result<Vec<StackContainer>, String> {
        let find = find_containers(
            &self.program,
            &self.compose_dir,
            self.service.as_deref(),
            all,
        );
        timeout(LIST_TIMEOUT, find)
            .await
            .unwrap_or_else(|_| Err("Timeout listing containers".to_string()))
    }
}

/// Where a follower starts reading.
enum Start {
    /// The last n lines.
    Tail(u32),
    /// Lines newer than this `docker logs` timestamp.
    After(String),
}

/// How a follower ended.
struct Ended {
    container: String,
    /// Newest timestamp that was read.
    last: Option<String>,
    error: Option<String>,
}

enum Step {
    Line(String),
    Ended(Ended),
    Relist,
}

/// Follow the logs of the stack. Yields `<service> | <timestamp> <message>`
/// lines, and `error: <message>` for failures. Dropping the stream stops all
/// `docker logs` processes.
pub fn follow(req: FollowRequest) -> impl Stream<Item = String> + Send {
    async_stream::stream! {
        let started = Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true);
        let containers = match req.containers(true).await {
            Ok(found) => found,
            Err(e) => {
                warn!(error = %e, "Log stream failed");
                yield format!("error: {e}");
                return;
            }
        };
        if containers.is_empty() {
            yield match &req.service {
                Some(service) => format!("error: no containers found for service '{service}'"),
                None => "error: no containers found for the compose stack".to_string(),
            };
            return;
        }

        let width = containers.iter().map(|c| c.service.len()).max().unwrap_or(0);
        // `tx` stays alive here, so `rx.recv()` never returns `None`.
        let (tx, mut rx) = mpsc::channel(BUFFERED_LINES);
        let mut followers = JoinSet::new();
        let mut active = HashSet::new();
        let mut resume_after: HashMap<String, String> = HashMap::new();
        let mut reported: HashMap<String, String> = HashMap::new();
        let mut idle_listings = 0;

        for c in containers {
            active.insert(c.name.clone());
            let start = Start::Tail(req.tail);
            followers.spawn(follow_container(req.program.clone(), c, width, start, tx.clone()));
        }

        let mut relist = interval_at(Instant::now() + req.relist_interval, req.relist_interval);
        relist.set_missed_tick_behavior(MissedTickBehavior::Delay);

        loop {
            let step = tokio::select! {
                Some(line) = rx.recv() => Step::Line(line),
                Some(Ok(ended)) = followers.join_next() => Step::Ended(ended),
                _ = relist.tick() => Step::Relist,
            };
            match step {
                Step::Line(line) => yield line,
                Step::Ended(ended) => {
                    active.remove(&ended.container);
                    if let Some(last) = ended.last {
                        resume_after.insert(ended.container.clone(), last);
                    }
                    // A follower that keeps failing is retried, but the same
                    // error is reported only once.
                    if let Some(e) = ended.error
                        && reported.get(&ended.container) != Some(&e)
                    {
                        warn!(container = %ended.container, error = %e, "Log follower failed");
                        yield format!("error: {e}");
                        reported.insert(ended.container, e);
                    }
                }
                Step::Relist => {
                    match req.containers(false).await {
                        Ok(running) => {
                            for c in running {
                                if !active.insert(c.name.clone()) {
                                    continue;
                                }
                                let after = resume_after.get(&c.name).unwrap_or(&started);
                                let start = Start::After(after.clone());
                                followers.spawn(follow_container(
                                    req.program.clone(), c, width, start, tx.clone(),
                                ));
                            }
                        }
                        Err(e) => warn!(error = %e, "Log stream cannot list containers"),
                    }
                    if active.is_empty() && rx.is_empty() {
                        idle_listings += 1;
                        if idle_listings >= MAX_IDLE_LISTINGS {
                            return;
                        }
                    } else {
                        idle_listings = 0;
                    }
                }
            }
        }
    }
}

/// Run `docker logs --follow` for one container and send its lines to `tx`.
async fn follow_container(
    program: String,
    container: StackContainer,
    width: usize,
    start: Start,
    tx: mpsc::Sender<String>,
) -> Ended {
    let mut last = None;
    let error = read_logs(&program, &container, width, &start, &tx, &mut last)
        .await
        .err()
        .map(|e| {
            let msg = format!("docker logs for service '{}' {e}", container.service);
            truncate_str(&msg, MAX_ERROR_LEN)
        });
    Ended {
        container: container.name,
        last,
        error,
    }
}

async fn read_logs(
    program: &str,
    container: &StackContainer,
    width: usize,
    start: &Start,
    tx: &mpsc::Sender<String>,
    last: &mut Option<String>,
) -> Result<(), String> {
    let (option, value) = match start {
        Start::Tail(n) => ("--tail", n.to_string()),
        Start::After(ts) => ("--since", ts.clone()),
    };
    let mut child = Command::new(program)
        .args(["logs", "--follow", "--timestamps", option, &value])
        .arg(&container.name)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("could not be started: {e}"))?;

    let mut stdout = BufReader::new(child.stdout.take().ok_or("has no stdout")?);
    let mut stderr = BufReader::new(child.stderr.take().ok_or("has no stderr")?);
    let (mut out_buf, mut err_buf) = (Vec::new(), Vec::new());
    let (mut out_open, mut err_open) = (true, true);
    let mut docker_message = String::new();

    while out_open || err_open {
        // A cancelled read keeps its partial line in the buffer.
        let (line, from_stderr) = tokio::select! {
            line = next_line(&mut stdout, &mut out_buf), if out_open => (line, false),
            line = next_line(&mut stderr, &mut err_buf), if err_open => (line, true),
        };
        let Some(line) = line.map_err(|e| format!("could not be read: {e}"))? else {
            if from_stderr {
                err_open = false;
            } else {
                out_open = false;
            }
            continue;
        };

        match timestamp(&line) {
            Some(ts) => {
                // `--since` includes the given time; skip what was sent.
                if matches!(start, Start::After(after) if ts <= after.as_str()) {
                    continue;
                }
                if last.as_deref().is_none_or(|l| l < ts) {
                    *last = Some(ts.to_string());
                }
            }
            // Container output always has a timestamp, so this is a message
            // of the docker CLI itself.
            None if from_stderr => {
                docker_message = line;
                continue;
            }
            None => {}
        }
        let service = &container.service;
        if tx
            .send(format!("{service:<width$} | {line}"))
            .await
            .is_err()
        {
            return Ok(());
        }
    }

    let status = child
        .wait()
        .await
        .map_err(|e| format!("could not be awaited: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("failed ({status}): {docker_message}"))
    }
}

/// Longest line sent, in bytes; the rest of a longer line is dropped.
pub const MAX_LINE_BYTES: usize = 64 * 1024;

/// Marker appended to a line cut at [`MAX_LINE_BYTES`].
const TRUNCATED: &str = " [truncated]";

/// Next line without its line break; `None` at the end. Bytes that are not
/// UTF-8 are replaced; a line longer than [`MAX_LINE_BYTES`] is cut. Cancel
/// safe as long as `buf` is kept.
async fn next_line<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    buf: &mut Vec<u8>,
) -> std::io::Result<Option<String>> {
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        let newline = available.iter().position(|&b| b == b'\n');
        let used = newline.map_or(available.len(), |i| i + 1);
        // Keep one byte past the limit, to know the line was cut.
        let room = (MAX_LINE_BYTES + 1).saturating_sub(buf.len());
        buf.extend_from_slice(&available[..used.min(room)]);
        reader.consume(used);
        if newline.is_some() {
            break;
        }
    }
    let cut = buf.len() > MAX_LINE_BYTES;
    buf.truncate(MAX_LINE_BYTES);
    let mut line = String::from_utf8_lossy(buf)
        .trim_end_matches(['\n', '\r'])
        .to_string();
    if cut {
        line.push_str(TRUNCATED);
    }
    buf.clear();
    Ok(Some(line))
}

/// The leading timestamp of a `docker logs --timestamps` line. Docker writes
/// them in UTC with a fixed width, so they sort lexically.
fn timestamp(line: &str) -> Option<&str> {
    let ts = line.split(' ').next()?;
    DateTime::parse_from_rfc3339(ts).ok().map(|_| ts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use tokio_stream::StreamExt;

    /// A compose directory for `testdata/fake-docker.sh`.
    struct FakeStack(tempfile::TempDir);

    impl FakeStack {
        fn new() -> Self {
            let stack = Self(tempfile::tempdir().unwrap());
            stack.write("ps-all", "");
            stack.write("ps-running", "");
            stack
        }

        fn write(&self, name: &str, content: &str) {
            std::fs::write(self.0.path().join(name), content).unwrap();
        }

        /// List `services` in `file`; the container name is the path of the
        /// script that plays its `docker logs`.
        fn list(&self, file: &str, services: &[&str]) {
            let dir = self.0.path().display();
            let rows: String = services
                .iter()
                .map(|s| format!("{s}\t{dir}/{s}\n"))
                .collect();
            self.write(file, &rows);
        }

        fn request(&self, service: Option<&str>) -> FollowRequest {
            FollowRequest {
                program: concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/fake-docker.sh").into(),
                relist_interval: Duration::from_millis(200),
                ..FollowRequest::new(self.0.path().into(), service.map(Into::into), 7)
            }
        }

        async fn lines(&self, service: Option<&str>) -> Vec<String> {
            let all = follow(self.request(service)).collect();
            timeout(Duration::from_secs(20), all)
                .await
                .expect("stream ends when nothing is running")
        }
    }

    #[tokio::test]
    async fn merges_stdout_and_stderr_of_all_containers() {
        let stack = FakeStack::new();
        stack.list("ps-all", &["vllm", "db"]);
        stack.write(
            "vllm",
            "echo '2026-12-28T05:00:01.000000000Z out'; echo '2026-12-28T05:00:02.000000000Z err' >&2",
        );
        stack.write("db", "echo \"2026-12-28T05:00:03.000000000Z $*\"");

        let mut lines = stack.lines(None).await;
        lines.sort();
        let db = stack.0.path().join("db");
        assert_eq!(
            lines,
            vec![
                format!(
                    "db   | 2026-12-28T05:00:03.000000000Z --follow --timestamps --tail 7 {}",
                    db.display()
                ),
                "vllm | 2026-12-28T05:00:01.000000000Z out".to_string(),
                "vllm | 2026-12-28T05:00:02.000000000Z err".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn service_filter_follows_only_that_service() {
        let stack = FakeStack::new();
        stack.list("ps-all", &["vllm", "db"]);
        stack.write("vllm", "echo '2026-12-28T05:00:01.000000000Z no'");
        stack.write("db", "echo '2026-12-28T05:00:02.000000000Z yes'");
        assert_eq!(
            stack.lines(Some("db")).await,
            vec!["db | 2026-12-28T05:00:02.000000000Z yes"]
        );
        assert_eq!(
            stack.lines(Some("web")).await,
            vec!["error: no containers found for service 'web'"]
        );
    }

    #[tokio::test]
    async fn restarted_container_continues_without_duplicates() {
        let stack = FakeStack::new();
        stack.list("ps-all", &["db"]);
        stack.list("ps-running", &["db"]);
        stack.write(
            "db",
            "echo '2026-12-28T05:00:01.000000000Z one'
             case \"$*\" in *--since*)
                 echo '2026-12-28T05:00:02.000000000Z two'
                 : > \"$(dirname \"$0\")/ps-running\" ;;
             esac",
        );
        assert_eq!(
            stack.lines(None).await,
            vec![
                "db | 2026-12-28T05:00:01.000000000Z one",
                "db | 2026-12-28T05:00:02.000000000Z two",
            ]
        );
    }

    #[tokio::test]
    async fn repeated_failure_is_reported_once() {
        let stack = FakeStack::new();
        stack.list("ps-all", &["db"]);
        stack.list("ps-running", &["db"]);
        stack.write(
            "db",
            "case \"$*\" in *--since*) : > \"$(dirname \"$0\")/ps-running\" ;; esac
             echo 'Error response from daemon: no logs' >&2; exit 1",
        );
        assert_eq!(
            stack.lines(None).await,
            vec![
                "error: docker logs for service 'db' failed (exit status: 1): \
                 Error response from daemon: no logs"
            ]
        );
    }

    #[tokio::test]
    async fn missing_docker_is_reported() {
        let mut req = FollowRequest::new("/nonexistent".into(), None, 1);
        req.program = "/nonexistent/docker".into();
        let lines: Vec<String> = follow(req).collect().await;
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("error: Failed to run docker ps"));
    }

    #[tokio::test]
    async fn dropping_the_stream_stops_docker_logs() {
        let stack = FakeStack::new();
        stack.list("ps-all", &["db"]);
        stack.write(
            "db",
            "echo \"2026-12-28T05:00:01.000000000Z $$\"; exec sleep 60",
        );
        let mut stream = Box::pin(follow(stack.request(None)));
        let line = stream.next().await.unwrap();
        let pid = line.rsplit(' ').next().unwrap().to_string();
        let alive = || {
            std::process::Command::new("kill")
                .args(["-0", &pid])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        assert!(alive());
        drop(stream);
        for _ in 0..100 {
            if !alive() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("docker logs still runs after the stream was dropped");
    }

    /// Runs against a live compose stack with a service `worker` that logs
    /// at least once per second:
    /// `NEXUS_LINK_TEST_COMPOSE_DIR=<dir> cargo test -p nexus-link-service -- --ignored`
    #[tokio::test]
    #[ignore = "needs docker and a running compose stack"]
    async fn live_stream_without_reading_env() {
        let dir =
            std::env::var("NEXUS_LINK_TEST_COMPOSE_DIR").expect("set NEXUS_LINK_TEST_COMPOSE_DIR");
        let req = FollowRequest::new(Path::new(&dir).into(), Some("worker".into()), 2);
        let lines: Vec<String> = timeout(Duration::from_secs(15), follow(req).take(6).collect())
            .await
            .expect("six lines");
        println!("{lines:#?}");
        assert!(lines.iter().all(|l| l.starts_with("worker | ")));
    }

    #[tokio::test]
    async fn next_line_splits_lines_and_cuts_long_ones() {
        let long = "x".repeat(MAX_LINE_BYTES + 10);
        let data = format!("short\r\n{long}\nnext\nlast");
        // A small buffer makes lines span several reads.
        let mut reader = BufReader::with_capacity(7, data.as_bytes());
        let mut buf = Vec::new();

        let mut lines = Vec::new();
        while let Some(line) = next_line(&mut reader, &mut buf).await.unwrap() {
            lines.push(line);
        }

        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], "short");
        assert_eq!(
            lines[1],
            format!("{}{TRUNCATED}", "x".repeat(MAX_LINE_BYTES))
        );
        assert_eq!(lines[2], "next");
        assert_eq!(lines[3], "last");
    }
}
