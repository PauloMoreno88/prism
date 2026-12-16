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
    /// Unix seconds (UTC) when the PR was opened.
    pub created_at: i64,
    /// Unix seconds (UTC) of the PR's last update.
    pub updated_at: i64,
    pub is_draft: bool,
    /// Unresolved review threads relevant to the section (0 when not applicable).
    pub open_threads: u32,
    /// Review decision; only fetched for the user's own PRs and the ones they reviewed.
    pub decision: Decision,
    /// Merge conflict with the base branch; fetched like `decision`.
    pub conflict: bool,
    /// Head branch name (task links, L1).
    pub branch: String,
    /// Already merged (only in `Snapshot::merged`).
    pub merged: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Decision {
    /// No decision yet (or not fetched).
    #[default]
    Pending,
    Approved,
    ChangesRequested,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// R1: open PRs authored by the user.
    pub mine: Vec<PullRequest>,
    /// R2: open PRs with review requested from the user.
    pub review_requested: Vec<PullRequest>,
    /// R3a: the user's PRs with unresolved review threads (any author).
    pub threads_on_mine: Vec<PullRequest>,
    /// R3b: other people's PRs with unresolved threads started by the user.
    pub threads_started: Vec<PullRequest>,
    /// R11a: the user's non-draft PRs reviewed by someone else, with no unresolved thread.
    pub ready_mine: Vec<PullRequest>,
    /// R11b/R11c: other people's non-draft PRs with no unresolved thread that the user reviewed,
    /// or whose review is requested from the user and someone else already reviewed; R11d: any
    /// PR the user approved (removed from `review_requested` and `threads_started`).
    pub ready_reviewed: Vec<PullRequest>,
    /// PRs merged in the last 30 days that the user authored or reviewed, plus the team's
    /// (SPEC-team T5); task links only.
    pub merged: Vec<PullRequest>,
    /// Open PRs of anyone in the selected repos' owners (SPEC-team T5); task links only.
    pub team_open: Vec<PullRequest>,
    /// Unix seconds when fetched.
    pub fetched_at: i64,
    /// Login of the authenticated user (repos owned by it are grouped as "mine").
    pub viewer: String,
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
    /// GitHub only (the timer and `SetConfig` refresh both sides).
    Refresh,
    RefreshTasks,
    /// ClickUp workspaces the stored token can see.
    LoadTeams,
    LoadRepos,
    /// New repo selection / refresh interval; worker re-filters and refetches.
    SetConfig(Box<crate::config::Config>),
    /// Which of these PR urls are merged/closed (to forget their AI reviews).
    CheckClosed(Vec<String>),
    /// ClickUp tasks by custom id that are not in the user's list (task links, L11).
    LookupTasks(Vec<String>),
    /// Full data of the PRs shown in a PR popup (SPEC-links L17).
    PrDetails(Vec<String>),
}

/// Worker -> UI.
#[derive(Debug, Clone)]
pub enum Event {
    Loading,
    Snapshot(Snapshot),
    Repos(Vec<RepoInfo>),
    /// Answer to `CheckClosed`.
    Closed(Vec<String>),
    /// User-facing message (pt-BR). Must never contain the token (S2).
    Error(String),
    TasksLoading,
    Tasks(crate::clickup::Tasks),
    /// Same rules as `Error` (CS1, CS5).
    TasksError(String),
    Teams(Result<Vec<crate::clickup::Team>, String>),
    /// The team's PRs (SPEC-team T5): (open, merged in the last 30 days), filtered by repo.
    TeamPrs(Vec<PullRequest>, Vec<PullRequest>),
    /// Current sprint cards (SPEC-team); errors never touch the user's own tasks (T8).
    Sprint(Result<crate::clickup::Sprint, String>),
    /// Answer to `PrDetails`.
    PrDetails(Vec<PullRequest>),
    /// Answer to `LookupTasks`: (key, task if found).
    TaskLookup(Vec<(String, Option<crate::clickup::Task>)>),
}

pub type RepoSet = BTreeSet<String>;
