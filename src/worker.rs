//! Background thread: owns network access, refreshes periodically.

use crate::config::Config;
use crate::model::{Command, Event};
use crate::{clickup, github, platform};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};

/// `notify` wakes the UI after each event (e.g. `ctx.request_repaint()`).
pub fn spawn(
    mut config: Config,
    rx: Receiver<Command>,
    tx: Sender<Event>,
    notify: impl Fn() + Send + 'static,
) {
    std::thread::Builder::new()
        .name("gh-worker".into())
        .spawn(move || {
            let send = |e: Event| {
                let _ = tx.send(e);
                notify();
            };
            // ClickUp parent task names (id -> name), kept for the session.
            let mut parents: HashMap<String, String> = HashMap::new();
            // None = periodic refresh of both sides (also the first one).
            let mut cmd: Option<Command> = None;
            loop {
                match cmd.take() {
                    Some(Command::LoadRepos) => match client().and_then(|c| c.list_repos()) {
                        Ok(r) => send(Event::Repos(r)),
                        Err(e) => send(Event::Error(e)),
                    },
                    // Best effort: on failure it is simply asked again after the next refresh.
                    Some(Command::CheckClosed(urls)) => {
                        if let Ok(closed) = client().and_then(|c| c.closed_prs(&urls)) {
                            send(Event::Closed(closed));
                        }
                    }
                    Some(Command::LookupTasks(keys)) => {
                        let found = clickup_client().map(|c| c.lookup(&config.clickup, &keys)).unwrap_or_default();
                        send(Event::TaskLookup(found));
                    }
                    Some(Command::LoadTeams) => match clickup_client() {
                        Some(c) => send(Event::Teams(c.teams())),
                        None => send(Event::Teams(Ok(Vec::new()))),
                    },
                    Some(Command::SetConfig(c)) => {
                        config = *c;
                        refresh_github(&config, &send);
                        refresh_tasks(&config, &mut parents, &send);
                    }
                    Some(Command::Refresh) => refresh_github(&config, &send),
                    Some(Command::RefreshTasks) => refresh_tasks(&config, &mut parents, &send),
                    None => {
                        refresh_github(&config, &send);
                        refresh_tasks(&config, &mut parents, &send);
                    }
                }
                match rx.recv_timeout(config.refresh_interval()) {
                    Ok(c) => cmd = Some(c),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        })
        .expect("spawn worker");
}

fn refresh_github(config: &Config, send: &impl Fn(Event)) {
    send(Event::Loading);
    match client().and_then(|c| c.fetch_snapshot()) {
        Ok(s) => send(Event::Snapshot(github::filter_snapshot(s, &config.repos))),
        Err(e) => send(Event::Error(e)),
    }
}

/// Without a token nothing is requested (CA8).
fn refresh_tasks(config: &Config, parents: &mut HashMap<String, String>, send: &impl Fn(Event)) {
    let Some(c) = clickup_client() else { return };
    send(Event::TasksLoading);
    match c.fetch(&config.clickup, parents) {
        Ok(t) => send(Event::Tasks(t)),
        Err(e) => send(Event::TasksError(e)),
    }
}

/// Read per cycle from the Credential Manager, never kept beyond the request (CS1).
fn clickup_client() -> Option<clickup::Client> {
    platform::read_secret(clickup::CRED_TARGET).map(clickup::Client::new)
}

/// Token is fetched per cycle from `gh` and never stored (S2).
fn client() -> Result<github::Client, String> {
    github::get_token().map(github::Client::new)
}
