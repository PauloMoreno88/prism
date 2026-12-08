//! Shared types between the GitHub worker and the UI.

use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    /// "owner/name"
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    /// Unix seconds (UTC) of the PR's last update.
    pub updated_at: i64,
    pub is_draft: bool,
    /// Unresolved review threads relevant to the section (0 when not applicable).
    pub open_threads: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// R1: open PRs authored by the user.
    pub mine: Vec<PullRequest>,
    /// R2: open PRs with review requested from the user.
    pub review_requested: Vec<PullRequest>,
    /// R3a + R3b: PRs with unresolved threads (on user's PRs, or started by the user on others').
    pub with_threads: Vec<PullRequest>,
    /// Unix seconds when fetched.
    pub fetched_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoInfo {
    /// "owner/name"
    pub name_with_owner: String,
    pub is_private: bool,
}

/// UI -> worker.
#[derive(Debug, Clone)]
pub enum Command {
    Refresh,
    LoadRepos,
    /// New repo selection / refresh interval; worker re-filters and refetches.
    SetConfig(crate::config::Config),
}

/// Worker -> UI.
#[derive(Debug, Clone)]
pub enum Event {
    Loading,
    Snapshot(Snapshot),
    Repos(Vec<RepoInfo>),
    /// User-facing message (pt-BR). Must never contain the token (S2).
    Error(String),
}

pub type RepoSet = BTreeSet<String>;
