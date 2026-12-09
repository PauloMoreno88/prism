//! Background thread: owns network access, refreshes periodically.

use crate::config::Config;
use crate::github;
use crate::model::{Command, Event};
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
            let mut cmd = Some(Command::Refresh);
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
                    Some(Command::SetConfig(c)) => {
                        config = c;
                        cmd = Some(Command::Refresh);
                        continue;
                    }
                    Some(Command::Refresh) | None => {
                        send(Event::Loading);
                        match client().and_then(|c| c.fetch_snapshot()) {
                            Ok(s) => send(Event::Snapshot(github::filter_snapshot(s, &config.repos))),
                            Err(e) => send(Event::Error(e)),
                        }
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

/// Token is fetched per cycle from `gh` and never stored (S2).
fn client() -> Result<github::Client, String> {
    github::get_token().map(github::Client::new)
}
