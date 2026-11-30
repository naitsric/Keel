//! Localhost, which a project keeps closed to its check and builder until a person opens it.
//!
//! Whether a command failed because the sandbox refused it a port or a server there (#123). Only
//! what Node, Python, Go, Java, Gradle and Turbopack print when that happens counts: a refused
//! connection elsewhere has nothing to do with it. A check that needed it says so, so the person
//! knows where to look.
//!
//! And what Keel does when a step that builds can't go on with it closed: it waits for the person,
//! who opens it to the project, goes on without it or stops the step, as with a domain it lacks
//! (see `network`). Keel finds out from what the builder says it lacked, in its structured answer,
//! and from its last command, if that failed to open a local port.

use std::net::IpAddr;

use keel_core::{AttemptState, Reason, WorkflowStep};
use keel_store::{Attempt, Retry};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::skipped_tests::without_colours;
use crate::{Engine, Error, Inner, Result, is_trial, locked, network, workflows};

/// How far below Java's error the call that failed is named.
const JAVA_FRAMES: usize = 3;

/// Whether what a check printed says a server on localhost was refused.
pub fn refused(text: &str) -> bool {
    says_refused(text, Counted::Localhost)
}

/// Whether what a command printed says it couldn't open a local port: what a builder waits for.
/// Failing to reach one isn't that, and neither is a Unix socket, which localhost doesn't open.
fn refused_a_port(text: &str) -> bool {
    says_refused(text, Counted::PortsOpened)
}

/// Which refusals count.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Counted {
    /// A server or a port refused, and a connection to localhost.
    Localhost,
    /// Only a port that couldn't be opened.
    PortsOpened,
}

/// Whether any line says what is `counted`, by itself or with the lines around it.
fn says_refused(text: &str, counted: Counted) -> bool {
    let ports_only = counted == Counted::PortsOpened;
    // A tool may colour any part of what it prints, an address included.
    let lines: Vec<String> = text
        .lines()
        .map(|line| without_colours(line).to_ascii_lowercase())
        .collect();
    // Python names the call before the error: the line the failing call is on, and in 3.11 and
    // later the marks under it.
    let mut bind_before = false;
    for (at, line) in lines.iter().enumerate() {
        let on_its_own = match counted {
            Counted::Localhost => {
                port_refused_in(line)
                    // Node, reaching one: `connect EPERM 127.0.0.1:5432`. Anywhere else isn't
                    // localhost.
                    || line.split("connect eperm ").skip(1).any(loopback)
            }
            Counted::PortsOpened => port_refused_in(line) && !names_unix_socket(line),
        };
        if on_its_own
            || turbopack_refused(&lines[at..])
            || (bind_before && python_refused(line))
            || (java_refused(line)
                // The binding call closest to the error is the one that failed.
                && lines[at + 1..]
                    .iter()
                    .take(JAVA_FRAMES)
                    .find(|frame| java_binds(frame))
                    .is_some_and(|frame| !(ports_only && java_unix_socket(frame))))
        {
            return true;
        }
        let marks = line.trim();
        if marks.is_empty() || !marks.chars().all(|c| matches!(c, '^' | '~')) {
            bind_before = line.contains(".bind(") && !(ports_only && python_binds_a_path(line));
        }
    }
    false
}

/// One line, in lower case, that says on its own that a port couldn't be opened.
fn port_refused_in(line: &str) -> bool {
    // Node, starting a server: `listen EPERM: operation not permitted 127.0.0.1`.
    line.contains("listen eperm")
        || line.contains("bind eperm")
        // Python's asyncio, and what's built on it, such as uvicorn.
        || (line.contains("error while attempting to bind on address")
            && line.contains("operation not permitted"))
        // Go: `listen tcp 127.0.0.1:0: bind: operation not permitted`.
        || line.contains("bind: operation not permitted")
        // Gradle, which needs a socket on localhost to start at all.
        || line.contains("could not create service of type filelockcontentionhandler")
}

/// Whether a line, in lower case, says what was refused is a Unix socket, as Go and Node do.
fn names_unix_socket(line: &str) -> bool {
    // Go: `listen unix /tmp/app.sock: bind: operation not permitted`. What comes before `bind`
    // is the address, and anything but a host and a port is a path.
    line.contains("listen unix ")
        || line.contains("listen unixgram ")
        || line
            .split_once(": bind: operation not permitted")
            .and_then(|(before, _)| before.split_whitespace().next_back())
            .is_some_and(|address| !is_host_and_port(address))
        // Node names what it couldn't listen on after the error: an address, or else a path.
        // Only what is clearly a path counts, as an address can come with more around it.
        || line
            .split_once("listen eperm: operation not permitted ")
            .and_then(|(_, after)| {
                after
                    .trim_start()
                    .split(|c: char| c.is_whitespace() || "'\",;()\\".contains(c))
                    .next()
            })
            .map(|named| named.trim_end_matches(['.', ']', '}', ':']))
            .is_some_and(is_path)
}

/// A TCP address as Go writes it: an IP address, `localhost` or nothing, and then a port.
fn is_host_and_port(text: &str) -> bool {
    text.rsplit_once(':').is_some_and(|(host, port)| {
        // What follows `%` names the interface.
        let host = host.trim_matches(['[', ']']);
        let ip = host.split('%').next().unwrap_or_default();
        port.parse::<u16>().is_ok()
            && (host.is_empty() || ip == "localhost" || ip.parse::<IpAddr>().is_ok())
    })
}

/// A path from the root, from the home folder or from where a command runs, or a socket's file.
fn is_path(text: &str) -> bool {
    ["/", "./", "../", "~"]
        .iter()
        .any(|start| text.starts_with(start))
        || text.ends_with(".sock")
}

/// Python binds a port to a tuple, and a Unix socket to its path: a string.
fn python_binds_a_path(line: &str) -> bool {
    line.split_once(".bind(").is_some_and(|(_, argument)| {
        let argument = argument.trim_start();
        // A string may have letters before its quote, such as `f` or `rb`.
        argument.starts_with("str(")
            || argument
                .trim_start_matches(['b', 'f', 'r', 'u'])
                .starts_with(['"', '\''])
    })
}

/// Turbopack, which Next 16 builds with, runs PostCSS in a process of its own and talks to it on
/// a local port. It names what it was doing, `binding to a port`, and the error that stopped it
/// on the same line or as the next one. `lines` start where the first would be.
fn turbopack_refused(lines: &[String]) -> bool {
    let Some((_, after)) = lines
        .first()
        .and_then(|line| line.split_once("binding to a port"))
    else {
        return false;
    };
    let refusal = "operation not permitted";
    after.contains(refusal)
        || lines[1..]
            .iter()
            .find(|line| !line.trim().is_empty())
            .is_some_and(|cause| cause.contains(refusal))
}

/// Java's error, which says nothing of where: the call under it does.
fn java_refused(line: &str) -> bool {
    ["java.net.socketexception", "java.net.bindexception"]
        .iter()
        .any(|error| line.contains(&format!("{error}: operation not permitted")))
}

/// A call that binds a socket, which is always on this Mac.
fn java_binds(frame: &str) -> bool {
    let frame = frame.trim_start();
    frame.starts_with("at ") && (frame.contains(".bind0(") || frame.contains(".bind("))
}

/// A frame of a class for Unix sockets: Java's own, or a library's such as junixsocket.
fn java_unix_socket(frame: &str) -> bool {
    ["sun.nio.ch.unix", "unixdomainsocket", "unixsocket"]
        .iter()
        .any(|class| frame.contains(class))
}

fn loopback(address: &str) -> bool {
    ["127.", "::1", "localhost"]
        .iter()
        .any(|start| address.starts_with(start))
}

/// Python's own error, with no file after it: a file it couldn't open would be named.
fn python_refused(line: &str) -> bool {
    line.trim_end()
        .ends_with("permissionerror: [errno 1] operation not permitted")
}

/// What a person says to a step waiting for localhost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LocalhostAnswer {
    /// The project has it open from now on, and the step starts over.
    Open,
    /// The run goes on as it would have without asking.
    GoWithout,
    /// The step stops here, for the person to try again or close the run.
    Stop,
}

/// Whether an attempt is one that runs commands with localhost closed to them, as was written down
/// when it was set going: a step that builds, or a check. Setup never has it, whatever the
/// project says, and a step with no commands has nothing to open it for.
pub(crate) fn closed_to(attempt: &Attempt) -> bool {
    match attempt.kind.as_str() {
        "check" => attempt.settings["localhost"] != true,
        _ => {
            network::builds(&attempt.kind, &attempt.role, &attempt.tools)
                && attempt.settings["sandbox"]["network"]["allowLocalBinding"] != true
        }
    }
}

/// Whether a step waits for the person to say whether the project opens localhost.
pub(crate) fn waits(attempt: &Attempt) -> bool {
    attempt.state == AttemptState::Blocked.as_str()
        && attempt
            .reason
            .as_ref()
            .is_some_and(|reason| reason["code"] == "localhostNeeded")
}

/// What a builder says it needed localhost for, if it says it needed it: the reason it gave, if
/// it gave one.
fn declared(answer: &Value) -> Option<Option<String>> {
    let needed = &answer["neededLocalhost"];
    (needed["needed"] == true).then(|| needed["why"].as_str().and_then(network::said_why))
}

impl Inner {
    /// Why a step that builds should wait for localhost, if it should: it ran with it closed, and
    /// either said in `answer` that it needed it, or its last command couldn't open a local port.
    /// Not once the person chose to go on without it in this run.
    pub(crate) fn lacks_localhost(
        &self,
        attempt_id: &str,
        answer: Option<&Value>,
    ) -> Result<Option<Reason>> {
        let attempt = self.store.attempt(attempt_id)?;
        if !network::builds(&attempt.kind, &attempt.role, &attempt.tools) || !closed_to(&attempt) {
            return Ok(None);
        }
        let run = self.store.run(&attempt.run_id)?;
        if run.finished_at.is_some() || is_trial(&run) {
            return Ok(None);
        }
        let declared = answer.and_then(declared);
        let events = self.store.events(attempt_id, 0)?;
        let seen = network::last_command_failure(&events).is_some_and(refused_a_port);
        if declared.is_none() && !seen {
            return Ok(None);
        }
        if !self
            .store
            .run_events(&run.id, "localhostDeclined")?
            .is_empty()
        {
            return Ok(None);
        }
        Ok(Some(Reason::LocalhostNeeded {
            why: declared.flatten(),
            seen,
        }))
    }

    /// As a step ends, before its state is on the record: if it couldn't go on with localhost
    /// closed (see `lacks_localhost`), it waits for the person, as `waits_for_network` says for a
    /// domain. Anything that can't be read leaves it to end as it would, and is written to the
    /// log.
    pub(crate) fn waits_for_localhost(
        &self,
        attempt_id: &str,
        state: &mut AttemptState,
        reason: &mut Option<Reason>,
        answer: Option<&Value>,
    ) -> bool {
        if *state != AttemptState::Succeeded {
            return false;
        }
        let found = self.lacks_localhost(attempt_id, answer);
        let Some(waits) = self
            .noted(
                "looking for whether a step lacked localhost",
                attempt_id,
                found,
            )
            .flatten()
        else {
            return false;
        };
        self.wait_unless_stopped(attempt_id, state, reason, waits)
    }
}

impl Engine {
    /// A person answers a step that waits to know whether the project opens localhost. Only they
    /// do: no MCP tool reaches this. Opening it changes the project, for its check and its
    /// builder, and starts the step over in the same round. If it can't start, localhost stays
    /// open, the error says so, and the step still waits. Going without ends the step as it would
    /// have ended without asking.
    pub fn answer_localhost(&self, attempt_id: &str, answer: LocalhostAnswer) -> Result<()> {
        self.answer_localhost_as(attempt_id, answer, None)
    }

    pub(crate) fn answer_localhost_as(
        &self,
        attempt_id: &str,
        answer: LocalhostAnswer,
        by: Option<&str>,
    ) -> Result<()> {
        let inner = &self.inner;
        let store = &inner.store;
        // Held from looking until it's on the record, so only one answer goes through.
        let guard = locked(&inner.advancing);
        let attempt = store.attempt(attempt_id)?;
        let run = store.run(&attempt.run_id)?;
        let attempts = store.attempts_of_run(&attempt.run_id)?;
        if !waits(&attempt)
            || run.finished_at.is_some()
            || !workflows::is_latest_of_its_step(&attempts, &attempt)
        {
            return Err(Error::InvalidState);
        }
        let finished = |state: AttemptState| {
            store.append_event(attempt_id, "finished", &json!({ "state": state.as_str() }))
        };
        let moves_on = match answer {
            LocalhostAnswer::Open => {
                if store.project_is_removed(&run.project_id)? {
                    return Err(Error::Blocked(Reason::ProjectRemoved));
                }
                if inner.copy_freed(&run) {
                    return Err(Error::Blocked(Reason::CopyFreed));
                }
                let steps: Vec<WorkflowStep> =
                    serde_json::from_value(run.workflow.clone()).unwrap_or_default();
                let step =
                    workflows::find_step(&steps, &attempt.step_id).ok_or(Error::InvalidState)?;
                // Before the step starts, which reads what the project opens.
                store.open_localhost(&run.project_id)?;
                let retry = Retry {
                    run_id: &attempt.run_id,
                    retried: attempt_id,
                    found: AttemptState::Blocked,
                    requested: None,
                    reopens: false,
                    commands: None,
                    put_off: None,
                    allowed: None,
                    localhost_opened: true,
                };
                let number = workflows::next_number(&attempts, &attempt.step_id);
                let started =
                    inner.start_step_with(&attempt.run_id, &step, number, None, Some(&retry), None);
                if let Err(error) = started {
                    // The project has it open all the same, which the person has to know.
                    drop(guard);
                    inner.changed("");
                    return Err(Error::Blocked(Reason::LocalhostOpenedNotStarted {
                        detail: error.to_string(),
                    }));
                }
                false
            }
            LocalhostAnswer::GoWithout => {
                if !store.change_state(
                    attempt_id,
                    AttemptState::Blocked,
                    AttemptState::Succeeded,
                )? {
                    return Err(Error::InvalidState);
                }
                // On the record only once the step has gone on: it's what keeps the run from
                // asking again.
                store.append_event(attempt_id, "localhostDeclined", &json!({}))?;
                finished(AttemptState::Succeeded)?;
                true
            }
            LocalhostAnswer::Stop => {
                if !store.change_state(attempt_id, AttemptState::Blocked, AttemptState::Stopped)? {
                    return Err(Error::InvalidState);
                }
                let data = match by {
                    Some(by) => json!({ "by": by }),
                    None => json!({}),
                };
                store.append_event(attempt_id, "stopRequested", &data)?;
                finished(AttemptState::Stopped)?;
                false
            }
        };
        drop(guard);
        if moves_on {
            inner.advance(&attempt.run_id)?;
        }
        inner.changed(&attempt.run_id);
        if answer == LocalhostAnswer::Open {
            // The project changed too.
            inner.changed("");
        }
        Ok(())
    }
}

#[cfg(test)]
mod waiting_tests {
    use std::time::Duration;

    use keel_core::{AttemptState, Reason};
    use keel_store::{Attempt, ProjectSettings};
    use serde_json::{Value, json};

    use super::LocalhostAnswer;
    use crate::network::NetworkAnswer;
    use crate::network::tests::{Recorded, recorded_project};
    use crate::{Error, locked};

    const TURBOPACK: &str = "Exit code 1\nCaused by:\n- creating new process\n- binding to a port\n- Operation not permitted (os error 1)";
    const NODE: &str = "Exit code 1\nError: listen EPERM: operation not permitted 127.0.0.1";
    /// What the settings of a builder with localhost open say.
    const OPEN: &str = r#"{"sandbox":{"network":{"allowLocalBinding":true}}}"#;

    /// What a builder printed: its commands, each with whether it failed, and its answer.
    fn stream(commands: &[(bool, &str)], answer: Value) -> String {
        let mut lines = Vec::new();
        for (number, (failed, output)) in commands.iter().enumerate() {
            let id = format!("t{number}");
            lines.push(json!({ "type": "assistant", "message": { "content": [
                { "type": "tool_use", "id": id, "name": "Bash", "input": { "command": "pnpm build" } },
            ]}}));
            lines.push(json!({ "type": "user", "message": { "content": [
                { "type": "tool_result", "tool_use_id": id, "is_error": failed, "content": output },
            ]}}));
        }
        lines.push(json!({ "type": "result", "subtype": "success", "is_error": false, "result": "", "num_turns": 1, "structured_output": answer }));
        lines.iter().map(|line| format!("{line}\n")).collect()
    }

    fn needs_localhost(why: &str) -> Value {
        json!({ "message": "Built it.", "neededDomains": [], "neededLocalhost": { "needed": true, "why": why } })
    }

    fn lacked_nothing() -> Value {
        json!({ "message": "Built it.", "neededDomains": [], "neededLocalhost": { "needed": false, "why": "" } })
    }

    /// A builder's try that ended while the app was away, with what it printed: reopening closes
    /// it as any step closes, and moves the run on if it may.
    fn closed(
        w: &Recorded,
        run: &str,
        number: i64,
        settings: &str,
        commands: &[(bool, &str)],
        answer: Value,
    ) -> Attempt {
        let attempt = w.attempt(run, "builder", 0, number, AttemptState::Running, settings);
        std::fs::write(&attempt.raw_path, stream(commands, answer)).unwrap();
        w.engine.recover().unwrap();
        w.store.attempt(&attempt.id).unwrap()
    }

    fn reason(attempt: &Attempt) -> Option<Reason> {
        attempt
            .reason
            .clone()
            .map(|reason| serde_json::from_value(reason).unwrap())
    }

    fn tries(w: &Recorded, run: &str, step: &str) -> Vec<Attempt> {
        let all = w.store.attempts_of_run(run).unwrap();
        all.into_iter().filter(|a| a.step_id == step).collect()
    }

    /// A builder that waits for localhost, as it ended.
    fn waiting(w: &Recorded, run: &str) -> Attempt {
        w.run(run);
        let attempt = closed(w, run, 1, "{}", &[], needs_localhost("to run next build"));
        assert_eq!(attempt.state, "blocked", "{:?}", attempt.reason);
        attempt
    }

    /// What a stalled step is told about: whether it was set going with localhost closed.
    #[test]
    fn only_a_builder_or_a_check_set_going_with_localhost_closed_runs_closed_to_it() {
        let w = recorded_project();
        w.run("a");
        let ran = |step: &str, number: i64, settings: &str| {
            super::closed_to(&w.attempt("a", step, 0, number, AttemptState::Running, settings))
        };
        assert!(ran("builder", 1, "{}"));
        assert!(!ran("builder", 2, OPEN));
        // A check's record says so whoever opened it: the project, or the run a person is trying.
        assert!(ran("check", 3, r#"{"localhost":false}"#));
        assert!(!ran("check", 4, r#"{"localhost":true}"#));
        // Setup never has it, and an agent with no commands has nothing to open it for.
        let mut other = w.attempt("a", "builder", 0, 5, AttemptState::Running, "{}");
        other.kind = "setup".into();
        assert!(!super::closed_to(&other));
        other.kind = "agent".into();
        other.tools = "readOnly".into();
        assert!(!super::closed_to(&other));
    }

    #[test]
    fn a_builder_that_says_it_needed_localhost_waits_and_the_run_goes_no_further() {
        let w = recorded_project();
        w.run("a");
        let why = format!("  to run next build {}", "x".repeat(1000));

        let built = closed(&w, "a", 1, "{}", &[], needs_localhost(&why));

        assert_eq!(built.state, "blocked");
        let Some(Reason::LocalhostNeeded { why, seen }) = reason(&built) else {
            panic!("not waiting for localhost: {:?}", built.reason);
        };
        let why = why.unwrap();
        assert!(why.starts_with("to run next build "), "{why}");
        assert_eq!(why.chars().count(), 300);
        assert!(!seen);
        assert!(tries(&w, "a", "check").is_empty());
        assert_eq!(w.store.run("a").unwrap().round, 0);
        assert!(w.store.run("a").unwrap().finished_at.is_none());
        assert!(!w.store.project("p").unwrap().allow_localhost);
    }

    #[test]
    fn a_builder_whose_last_command_could_not_open_a_port_waits_though_it_says_nothing() {
        for printed in [TURBOPACK, NODE] {
            for answer in [
                lacked_nothing(),
                json!({ "message": "x", "neededDomains": [] }),
            ] {
                let w = recorded_project();
                w.run("a");

                let built = closed(&w, "a", 1, "{}", &[(true, printed)], answer);

                assert_eq!(
                    reason(&built),
                    Some(Reason::LocalhostNeeded {
                        why: None,
                        seen: true
                    }),
                    "{printed}"
                );
                assert!(tries(&w, "a", "check").is_empty());
            }
        }
    }

    #[test]
    fn a_builder_with_localhost_open_or_that_got_past_it_goes_on() {
        let refused = "Exit code 1\nconnect EPERM 127.0.0.1:5432";
        for (settings, commands, answer) in [
            (OPEN, vec![(true, NODE)], needs_localhost("x")),
            ("{}", vec![(true, NODE), (false, "ok")], lacked_nothing()),
            ("{}", vec![(false, NODE)], lacked_nothing()),
            ("{}", vec![(true, refused)], lacked_nothing()),
            ("{}", vec![], lacked_nothing()),
        ] {
            let w = recorded_project();
            w.run("a");

            let built = closed(&w, "a", 1, settings, &commands, answer);

            assert_eq!(built.state, "succeeded", "{settings} {commands:?}");
            assert_eq!(tries(&w, "a", "check").len(), 1);
        }
    }

    #[test]
    fn opening_localhost_opens_it_for_the_project_and_repeats_the_step_with_it() {
        let w = recorded_project();
        let waited = waiting(&w, "a");

        w.engine
            .answer_localhost(&waited.id, LocalhostAnswer::Open)
            .unwrap();

        let project = w.store.project("p").unwrap();
        assert!(project.allow_localhost);
        // Localhost and nothing else.
        assert!(project.allowed_domains.is_empty());
        assert!(project.services.is_empty());
        let again = &tries(&w, "a", "builder")[1];
        assert_eq!((again.number, again.round), (2, 0));
        assert_eq!(again.resumed_from, None, "from the beginning");
        assert_eq!(
            again.settings["sandbox"]["network"]["allowLocalBinding"],
            true
        );
        assert!(w.kinds(&waited).contains(&"localhostAllowed".to_owned()));
        // Answered once.
        assert!(matches!(
            w.engine.answer_localhost(&waited.id, LocalhostAnswer::Open),
            Err(Error::InvalidState)
        ));
    }

    #[test]
    fn going_on_without_localhost_moves_on_and_the_run_is_not_asked_again() {
        let w = recorded_project();
        let waited = waiting(&w, "a");

        w.engine
            .answer_localhost(&waited.id, LocalhostAnswer::GoWithout)
            .unwrap();

        assert_eq!(w.state(&waited), "succeeded");
        assert!(w.store.attempt(&waited.id).unwrap().reason.is_none());
        assert_eq!(tries(&w, "a", "builder").len(), 1);
        assert_eq!(tries(&w, "a", "check").len(), 1);
        assert!(!w.store.project("p").unwrap().allow_localhost);
        let kinds = w.kinds(&waited);
        assert!(kinds.contains(&"localhostDeclined".to_owned()), "{kinds:?}");
        // A later builder of the run isn't asked about it again, and one of another run is.
        let later = closed(&w, "a", 5, "{}", &[(true, NODE)], needs_localhost("x"));
        assert_eq!(later.state, "succeeded");
        w.run("b");
        let other = closed(&w, "b", 1, "{}", &[], needs_localhost("x"));
        assert_eq!(other.state, "blocked");
    }

    #[test]
    fn stopping_a_wait_for_localhost_stops_the_step_and_opens_nothing() {
        for by in [None, Some("Runner")] {
            let w = recorded_project();
            let waited = waiting(&w, "a");

            match by {
                // What an MCP client that may stop runs does.
                Some(by) => w.engine.stop_waiting_by(&waited.id, by).unwrap(),
                None => w
                    .engine
                    .answer_localhost(&waited.id, LocalhostAnswer::Stop)
                    .unwrap(),
            }

            assert_eq!(w.state(&waited), "stopped");
            assert!(tries(&w, "a", "check").is_empty());
            assert!(!w.store.project("p").unwrap().allow_localhost);
            let events = w.store.events(&waited.id, 0).unwrap();
            let asked = events.iter().find(|e| e.kind == "stopRequested").unwrap();
            assert_eq!(asked.data["by"].as_str(), by);
            let kinds = w.kinds(&waited);
            assert!(!kinds.contains(&"localhostAllowed".to_owned()));
            assert!(!kinds.contains(&"localhostDeclined".to_owned()));
        }
    }

    /// The person goes on without a domain while an MCP client's stop waits for its turn, and
    /// the step then waits for localhost.
    #[test]
    fn a_wait_that_turned_from_a_domain_into_localhost_while_being_stopped_stops() {
        let w = recorded_project();
        w.run("a");
        let waited = w.waiting("a", 1, &["registry.npmjs.org"]);
        let held = locked(&w.engine.inner.advancing);
        let (engine, id) = (w.engine.clone(), waited.id.clone());
        let stopping = std::thread::spawn(move || engine.stop_waiting_by(&id, "bot"));
        // Long enough for it to have seen the wait for a domain, if it looks before its turn.
        std::thread::sleep(Duration::from_millis(300));
        let local = Reason::LocalhostNeeded {
            why: None,
            seen: true,
        };
        w.store
            .set_state(&waited.id, AttemptState::Blocked, Some(&local))
            .unwrap();
        drop(held);

        stopping.join().unwrap().unwrap();

        assert_eq!(w.state(&waited), "stopped");
        let events = w.store.events(&waited.id, 0).unwrap();
        let asked = events.iter().find(|e| e.kind == "stopRequested").unwrap();
        assert_eq!(asked.data["by"], "bot");
        assert!(!w.store.project("p").unwrap().allow_localhost);
    }

    #[test]
    fn not_being_able_to_tell_whether_localhost_was_lacked_does_not_hold_up_going_without_a_domain()
    {
        let w = recorded_project();
        w.run("a");
        let earlier = w.builder("a", 0, 1, AttemptState::Failed);
        let answer = json!({ "message": "x",
            "neededDomains": [{ "domain": "registry.npmjs.org", "why": "to install" }],
            "neededLocalhost": { "needed": true, "why": "to build" } });
        let built = closed(&w, "a", 2, "{}", &[], answer);
        assert!(matches!(reason(&built), Some(Reason::NetworkNeeded { .. })));
        // Whether the run went on without localhost before can't be read.
        rusqlite::Connection::open(w.dir.path().join("keel.db"))
            .unwrap()
            .execute(
                "insert into event (attempt_id, at, kind, data) values (?1, '', 'localhostDeclined', x'00')",
                [&earlier.id],
            )
            .unwrap();
        assert!(w.store.run_events("a", "localhostDeclined").is_err());

        w.engine
            .answer_network(&built.id, NetworkAnswer::GoWithout)
            .unwrap();

        assert_eq!(w.state(&built), "succeeded");
        assert!(w.kinds(&built).contains(&"networkDeclined".to_owned()));
        assert_eq!(tries(&w, "a", "check").len(), 1);
        let log = std::fs::read_to_string(w.dir.path().join("data/keel.log")).unwrap();
        assert!(
            log.contains("looking for whether a step lacked localhost"),
            "{log}"
        );
    }

    #[test]
    fn a_record_that_cannot_be_read_does_not_hold_up_going_without_a_domain() {
        let w = recorded_project();
        w.run("a");
        let answer = json!({ "message": "x",
            "neededDomains": [{ "domain": "registry.npmjs.org", "why": "to install" }],
            "neededLocalhost": { "needed": true, "why": "to build" } });
        let built = closed(&w, "a", 1, "{}", &[], answer);
        assert!(matches!(reason(&built), Some(Reason::NetworkNeeded { .. })));
        rusqlite::Connection::open(w.dir.path().join("keel.db"))
            .unwrap()
            .execute(
                "insert into event (attempt_id, at, kind, data) values (?1, '', 'text', x'00')",
                [&built.id],
            )
            .unwrap();
        assert!(w.store.events(&built.id, 0).is_err());

        w.engine
            .answer_network(&built.id, NetworkAnswer::GoWithout)
            .unwrap();

        assert_eq!(w.state(&built), "succeeded");
        assert_eq!(tries(&w, "a", "check").len(), 1);
        let log = std::fs::read_to_string(w.dir.path().join("data/keel.log")).unwrap();
        assert!(
            log.contains("looking for whether a step lacked localhost"),
            "{log}"
        );
    }

    #[test]
    fn each_wait_takes_only_its_own_answer() {
        let w = recorded_project();
        let local = waiting(&w, "a");
        w.run("b");
        let network = w.waiting("b", 1, &["registry.npmjs.org"]);

        assert!(matches!(
            w.engine.answer_network(&local.id, NetworkAnswer::Allow),
            Err(Error::InvalidState)
        ));
        assert!(matches!(
            w.engine
                .answer_localhost(&network.id, LocalhostAnswer::Open),
            Err(Error::InvalidState)
        ));
        assert!(!w.store.project("p").unwrap().allow_localhost);
    }

    #[test]
    fn a_builder_that_lacked_a_domain_too_asks_for_it_first_and_then_for_localhost() {
        let w = recorded_project();
        w.run("a");
        let answer = json!({ "message": "x",
            "neededDomains": [{ "domain": "registry.npmjs.org", "why": "to install" }],
            "neededLocalhost": { "needed": true, "why": "to build" } });
        let built = closed(&w, "a", 1, "{}", &[], answer);
        assert!(matches!(reason(&built), Some(Reason::NetworkNeeded { .. })));

        w.engine
            .answer_network(&built.id, NetworkAnswer::GoWithout)
            .unwrap();

        let now = w.store.attempt(&built.id).unwrap();
        assert_eq!(now.state, "blocked");
        assert_eq!(
            reason(&now),
            Some(Reason::LocalhostNeeded {
                why: Some("to build".into()),
                seen: false
            })
        );
        assert!(w.kinds(&built).contains(&"networkDeclined".to_owned()));
        assert!(tries(&w, "a", "check").is_empty());
    }

    #[test]
    fn a_stop_asked_for_while_the_step_closes_wins_over_waiting_for_localhost() {
        let w = recorded_project();
        w.run("a");
        let built = w.builder("a", 0, 1, AttemptState::Running);
        w.engine.stop(&built.id).unwrap();
        let (mut state, mut reason) = (AttemptState::Succeeded, None);

        let waits = w.engine.inner.waits_for_localhost(
            &built.id,
            &mut state,
            &mut reason,
            Some(&needs_localhost("x")),
        );

        assert!(!waits);
        assert_eq!((state, reason), (AttemptState::Stopped, None));
        assert_eq!(w.state(&built), "running", "nothing says it waits");
    }

    #[test]
    fn an_answer_that_comes_while_the_step_is_still_closing_is_not_undone() {
        let w = recorded_project();
        w.run("a");
        let engine = w.engine.clone();
        *locked(&w.engine.inner.once_it_waits) = Some(Box::new(move |attempt| {
            engine.stop_waiting_by(attempt, "bot").unwrap();
        }));

        let built = closed(&w, "a", 1, "{}", &[], needs_localhost("x"));

        assert_eq!(built.state, "stopped");
        assert!(built.reason.is_none());
    }

    #[test]
    fn opening_localhost_for_a_step_that_cannot_start_says_it_was_opened_and_leaves_it_waiting() {
        let w = recorded_project();
        let waited = waiting(&w, "a");
        // Where the run keeps its files there's a file, so no step of it can start.
        let files = w.dir.path().join("data/runs/a");
        if files.is_dir() {
            std::fs::remove_dir_all(&files).unwrap();
        }
        std::fs::create_dir_all(files.parent().unwrap()).unwrap();
        std::fs::write(&files, "").unwrap();

        let refused = w.engine.answer_localhost(&waited.id, LocalhostAnswer::Open);

        let Err(Error::Blocked(Reason::LocalhostOpenedNotStarted { detail })) = refused else {
            panic!("it started, or didn't say: {refused:?}");
        };
        assert!(!detail.is_empty());
        assert!(w.store.project("p").unwrap().allow_localhost);
        assert_eq!(w.state(&waited), "blocked");
        assert!(!w.kinds(&waited).contains(&"localhostAllowed".to_owned()));
        assert_eq!(tries(&w, "a", "builder").len(), 1);
    }

    #[test]
    fn a_project_saved_closed_again_stays_closed() {
        let w = recorded_project();
        let waited = waiting(&w, "a");
        w.engine
            .answer_localhost(&waited.id, LocalhostAnswer::Open)
            .unwrap();

        w.engine
            .update_project("p", &ProjectSettings::default())
            .unwrap();

        assert!(!w.store.project("p").unwrap().allow_localhost);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `node --test` printed in a check, starting a server on a port the system picks.
    const NODE_LISTEN: &str = "✖ a server the test starts on localhost answers it (2.307459ms)
  Error: listen EPERM: operation not permitted 127.0.0.1
      at Server.setupListenHandle [as _listen2] (node:net:2368:21)
      at listenInCluster (node:net:2499:12)
    code: 'EPERM',
    errno: -1,
    syscall: 'listen',
    address: '127.0.0.1'
";

    #[test]
    fn a_server_node_was_refused_on_localhost() {
        assert!(refused(NODE_LISTEN));
        for line in [
            "Error: listen EPERM: operation not permitted ::1",
            "Error: listen EPERM: operation not permitted 0.0.0.0",
            "Error: bind EPERM 0.0.0.0",
            "  [cause]: Error: connect EPERM 127.0.0.1:5432 - Local (0.0.0.0:0)",
            "TypeError: fetch failed connect EPERM ::1:3000 - Local (:::0)",
            "Error: connect EPERM localhost:8080",
        ] {
            assert!(refused(line), "{line}");
        }
    }

    #[test]
    fn a_server_python_was_refused_on_localhost() {
        // asyncio, and what's built on it, such as uvicorn.
        assert!(refused(
            "PermissionError: [Errno 1] error while attempting to bind on address ('127.0.0.1', 0): operation not permitted"
        ));
        // `socketserver`, `http.server` and what's built on them, as Python and pytest print it.
        for text in [
            "  File \"/lib/python3.9/socketserver.py\", line 466, in server_bind\n    self.socket.bind(self.server_address)\nPermissionError: [Errno 1] Operation not permitted\n",
            ">       s.bind((\"127.0.0.1\", 0))\nE       PermissionError: [Errno 1] Operation not permitted\n\ntest_server.py:7: PermissionError\n",
            "    s.bind((\"127.0.0.1\", 0))\n    ~~~~~~^^^^^^^^^^^^^^^^^^\nPermissionError: [Errno 1] Operation not permitted\n",
        ] {
            assert!(refused(text), "{text}");
        }
    }

    /// Gradle, which can't start without a socket on localhost, and a server Java starts: what it
    /// binds is always on this Mac.
    #[test]
    fn gradle_and_a_server_java_were_refused_on_localhost() {
        for text in [
            "* What went wrong:\nGradle could not start your build.\n> Could not create service of type FileLockContentionHandler using BasicGlobalScopeServices.createFileLockContentionHandler().\n   > java.net.SocketException: Operation not permitted\n",
            "Caused by: java.net.SocketException: Operation not permitted\n\tat java.base/sun.nio.ch.Net.bind0(Native Method)\n\tat java.base/sun.nio.ch.Net.bind(Net.java:525)\n",
            "java.net.BindException: Operation not permitted\n    at java.base/sun.nio.ch.Net.bind0(Native Method)\n",
        ] {
            assert!(refused(text), "{text}");
        }
    }

    /// Next 16: Turbopack runs PostCSS in a process of its own and talks to it on a local port.
    /// It names the call and its error on the same line or one under the other.
    #[test]
    fn turbopack_was_refused_a_port() {
        for text in [
            "Caused by:\n- creating new process\n- binding to a port\n- Operation not permitted (os error 1)\n",
            "Caused by:\n    0: creating new process\n    1: binding to a port\n    2: Operation not permitted (os error 1)\n",
            "binding to a port → Operation not permitted (os error 1)",
            "TurbopackInternalError: binding to a port: Operation not permitted (os error 1)",
            "- binding to a port\n\n- Operation not permitted (os error 1)\n",
        ] {
            assert!(refused(text), "{text}");
            assert!(refused_a_port(text), "{text}");
        }
        for text in [
            "- binding to a port\n- Address already in use (os error 48)\n",
            "- binding to a port\n- Address already in use (os error 48)\n- Operation not permitted (os error 1)\n",
            "- reading a file\n- Operation not permitted (os error 1)\n",
            "Operation not permitted (os error 1)\nbinding to a port\n",
            "binding to a port",
        ] {
            assert!(!refused(text), "{text}");
        }
    }

    /// What a builder waits for: a port it couldn't open. One it couldn't connect to, or a Unix
    /// socket, which localhost doesn't open, isn't one.
    #[test]
    fn only_a_port_that_could_not_be_opened_makes_a_builder_wait() {
        for text in [
            NODE_LISTEN,
            "Error: listen EPERM: operation not permitted ::1",
            "Error: listen EPERM: operation not permitted 0.0.0.0:3000",
            "Error: listen EPERM: operation not permitted :::3000",
            "Error: listen EPERM: operation not permitted ::1:3000",
            "Error: listen EPERM: operation not permitted fe80::1%lo0:3000",
            "  message: 'listen EPERM: operation not permitted 127.0.0.1',",
            "{\"stack\":\"Error: listen EPERM: operation not permitted 127.0.0.1\\n    at Server\"}",
            "Error: bind EPERM 0.0.0.0",
            "server_test.go:12: listen tcp 127.0.0.1:0: bind: operation not permitted",
            "listen tcp [::1]:8080: bind: operation not permitted",
            "listen tcp :8080: bind: operation not permitted",
            // Node's address with what the record around it puts after, or coloured.
            "[Error: listen EPERM: operation not permitted 127.0.0.1:3000] {",
            "listen EPERM: operation not permitted 127.0.0.1:3000:",
            "listen EPERM: operation not permitted \u{1b}[31m127.0.0.1:3000\u{1b}[39m:",
            "listen EPERM: operation not permitted \u{1b}[31m127.0.0.1:3000\u{1b}[39m",
            "/src/server_test.go:12: listen tcp4 0.0.0.0:80: bind: operation not permitted",
            "PermissionError: [Errno 1] error while attempting to bind on address ('127.0.0.1', 0): operation not permitted",
            "    s.bind((\"127.0.0.1\", 0))\nPermissionError: [Errno 1] Operation not permitted\n",
            "    s.bind((str(host), 0))\nPermissionError: [Errno 1] Operation not permitted\n",
            "    self.socket.bind(self.server_address)\nPermissionError: [Errno 1] Operation not permitted\n",
            "java.net.BindException: Operation not permitted\n    at java.base/sun.nio.ch.Net.bind0(Native Method)\n",
            // A Unix socket refused as well takes nothing from the port.
            "listen unix /tmp/app.sock: bind: operation not permitted\nlisten tcp 127.0.0.1:0: bind: operation not permitted",
        ] {
            assert!(refused_a_port(text), "{text}");
        }
        for text in [
            "  [cause]: Error: connect EPERM 127.0.0.1:5432 - Local (0.0.0.0:0)",
            // Node, on a Unix socket, by its path from the root or from where it runs.
            "Error: listen EPERM: operation not permitted /private/tmp/app.sock",
            "Error: listen EPERM: operation not permitted app.sock",
            "Error: listen EPERM: operation not permitted ./run/app.sock",
            "Error: listen EPERM: operation not permitted tmp/app.sock",
            "  message: 'listen EPERM: operation not permitted app.sock',",
            // Go, which names the network, or else only the path.
            "listen unix /tmp/app.sock: bind: operation not permitted",
            "listen unix app.sock: bind: operation not permitted",
            "listen unix /Users/me/Library/Application Support/My App.sock: bind: operation not permitted",
            "listen unixgram /tmp/app.sock: bind: operation not permitted",
            "listen unixgram app.sock: bind: operation not permitted",
            "listen unixpacket /tmp/app.sock: bind: operation not permitted",
            "listen unixpacket app.sock: bind: operation not permitted",
            "serving /tmp/app.sock: bind: operation not permitted",
            "serving app.sock: bind: operation not permitted",
            // Python binds a Unix socket to a path, and a port to a tuple.
            "    s.bind(\"/tmp/app.sock\")\nPermissionError: [Errno 1] Operation not permitted\n",
            ">       s.bind('app.sock')\nE       PermissionError: [Errno 1] Operation not permitted\n",
            "    s.bind(f\"{folder}/app.sock\")\n    ~~~~~~^^^^^^^^^^^^^^^^^^^^^^^\nPermissionError: [Errno 1] Operation not permitted\n",
            "    s.bind(str(tmp_path / \"app.sock\"))\nPermissionError: [Errno 1] Operation not permitted\n",
            // Java's own Unix sockets, and a library's.
            "java.net.BindException: Operation not permitted\n\tat java.base/sun.nio.ch.UnixDomainSockets.bind0(Native Method)\n\tat java.base/sun.nio.ch.UnixDomainSockets.bind(UnixDomainSockets.java:172)\n\tat java.base/sun.nio.ch.ServerSocketChannelImpl.bind(ServerSocketChannelImpl.java:295)\n",
            "java.net.SocketException: Operation not permitted\n\tat java.base/sun.nio.ch.UnixDispatcher.bind(UnixDispatcher.java:10)\n",
            "java.net.SocketException: Operation not permitted\n\tat org.newsclub.net.unix.NativeUnixSocket.bind(Native Method)\n",
            "Error: listen EADDRINUSE: address already in use 127.0.0.1:3000",
            "test result: FAILED. 3 passed; 1 failed",
        ] {
            assert!(!refused_a_port(text), "{text}");
        }
    }

    #[test]
    fn a_server_go_was_refused_on_localhost() {
        assert!(refused(
            "--- FAIL: TestServer (0.00s)\n    server_test.go:12: listen tcp 127.0.0.1:0: bind: operation not permitted\n"
        ));
    }

    /// Everything else a sandbox refuses, a server out on the internet included, has nothing to do
    /// with the setting, so it mustn't be pointed at.
    #[test]
    fn nothing_else_the_sandbox_refuses_counts() {
        for text in [
            "Error: connect EPERM 93.184.216.34:443 - Local (0.0.0.0:0)",
            "Error: listen EADDRINUSE: address already in use 127.0.0.1:3000",
            "cat: /Users/me/.ssh/id_ed25519: Operation not permitted",
            "    with open(path) as f:\nPermissionError: [Errno 1] Operation not permitted: '/Users/me/.npmrc'\n",
            // A connection Python was refused could be to anywhere.
            "    sock.connect(sa)\nPermissionError: [Errno 1] Operation not permitted\n",
            "s.bind((\"127.0.0.1\", 0))\nall fine\nPermissionError: [Errno 1] Operation not permitted\n",
            "npm error code ENOTCACHED",
            // A connection Java was refused could be to anywhere too.
            "java.net.SocketException: Operation not permitted\n\tat java.base/sun.nio.ch.Net.connect0(Native Method)\n\tat java.base/sun.nio.ch.Net.connect(Net.java:589)\n",
            "java.net.UnknownHostException: repo.maven.apache.org",
            "test result: FAILED. 3 passed; 1 failed",
            "",
        ] {
            assert!(!refused(text), "{text}");
        }
    }
}
