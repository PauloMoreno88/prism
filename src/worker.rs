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
            // ClickUp list id -> folder id, to find the sprint folders (SPEC-team).
            let mut folders: HashMap<String, String> = HashMap::new();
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
                    // Best effort: the popup keeps the data it already has on failure.
                    Some(Command::PrDetails(urls)) => {
                        if let Ok(prs) = client().and_then(|c| c.pr_details(&urls)) {
                            send(Event::PrDetails(prs));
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
                        refresh_tasks(&config, &mut parents, &mut folders, &send);
                    }
                    Some(Command::Refresh) => refresh_github(&config, &send),
                    Some(Command::RefreshTasks) => refresh_tasks(&config, &mut parents, &mut folders, &send),
                    None => {
                        refresh_github(&config, &send);
                        refresh_tasks(&config, &mut parents, &mut folders, &send);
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
    let c = match client() {
        Ok(c) => c,
        Err(e) => return send(Event::Error(e)),
    };
    match c.fetch_snapshot() {
        Ok(s) => send(Event::Snapshot(github::filter_snapshot(s, &config.repos))),
        Err(e) => return send(Event::Error(e)),
    }
    // After the tabs (several seconds of paging); best effort (SPEC-team T5).
    let mut owners: Vec<String> = config.repos.iter().filter_map(|r| r.split_once('/').map(|(o, _)| o.to_owned())).collect();
    owners.dedup();
    if let Ok((open, merged)) = c.fetch_team_prs(&owners) {
        let keep = |v: Vec<crate::model::PullRequest>| v.into_iter().filter(|p| config.repos.contains(&p.repo)).collect();
        send(Event::TeamPrs(keep(open), keep(merged)));
    }
}

/// Without a token nothing is requested (CA8).
fn refresh_tasks(
    config: &Config,
    parents: &mut HashMap<String, String>,
    folders: &mut HashMap<String, String>,
    send: &impl Fn(Event),
) {
    let Some(c) = clickup_client() else { return };
    send(Event::TasksLoading);
    match c.fetch(&config.clickup, parents) {
        Ok(t) => {
            let locations = t.locations.clone();
            send(Event::Tasks(t));
            // The current sprint comes after the user's own tasks, which never wait for it.
            let now_ms = github::now_unix() * 1000;
            send(Event::Sprint(c.fetch_sprint(&config.clickup, &locations, folders, now_ms)));
        }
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
