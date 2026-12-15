//! Task ↔ PR links (docs/SPEC-links.md): pure functions over the GitHub snapshot and the
//! ClickUp tasks. Built again whenever either side refreshes.

use crate::clickup::{Task, norm};
use crate::model::{Decision, PullRequest, Snapshot};
use std::collections::{HashMap, HashSet};

/// State of a linked PR (L2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrState {
    Draft,
    Open,
    Approved,
    Merged,
}

impl PrState {
    fn of(pr: &PullRequest) -> Self {
        match () {
            _ if pr.merged => Self::Merged,
            _ if pr.is_draft => Self::Draft,
            _ if pr.decision == Decision::Approved => Self::Approved,
            _ => Self::Open,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Open => "aberto",
            Self::Approved => "aprovado",
            Self::Merged => "mergeado",
        }
    }
}

/// A PR as seen from a task card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrLink {
    pub number: u64,
    pub state: PrState,
    /// Opens the PR (L14).
    pub url: String,
    /// The PR itself, for the PR popup on task cards (L15).
    pub pr: PullRequest,
}

/// A task as seen from a PR card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskLink {
    pub key: String,
    pub stage: Option<String>,
    /// Opens the task (ClickUp).
    pub url: String,
    /// The task is already in a merge stage while this PR is still open (L12).
    pub ahead: bool,
    /// The task itself, for the card popup on PR cards (L18).
    pub task: Task,
}

/// Stage and PR disagree (L4, L5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alert {
    /// Every linked PR is merged but the task is before the merge stage.
    MoveCard,
    /// The task is at/after the merge stage with a PR still open.
    StillOpen,
}

impl Alert {
    pub fn label(self) -> &'static str {
        match self {
            Self::MoveCard => "PR mergeado · mover card",
            Self::StillOpen => "PR ainda aberto",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Links {
    /// Task id -> linked PRs (open first, then merged; newest first inside each).
    by_task: HashMap<String, Vec<PrLink>>,
    /// PR url -> linked tasks.
    by_pr: HashMap<String, Vec<TaskLink>>,
    /// Task id -> alert.
    alerts: HashMap<String, Alert>,
}

impl Links {
    /// `merge_stages`: stages where the PR should already be merged (setting, may be empty);
    /// `others`: tasks outside the user's list, looked up by key (PR side only, L11).
    pub fn build<'a>(
        snap: Option<&Snapshot>,
        tasks: &[Task],
        others: impl IntoIterator<Item = &'a Task>,
        merge_stages: &[String],
    ) -> Self {
        let Some(snap) = snap else { return Self::default() };
        let mut seen = HashSet::new();
        let mut prs: Vec<&PullRequest> = [
            &snap.mine,
            &snap.review_requested,
            &snap.threads_on_mine,
            &snap.threads_started,
            &snap.ready_mine,
            &snap.ready_reviewed,
            &snap.team_open,
            &snap.merged,
        ]
        .into_iter()
        .flatten()
        .filter(|p| seen.insert(p.url.as_str()))
        .collect();
        prs.sort_by_key(|p| (p.merged, std::cmp::Reverse(p.updated_at)));

        let mut links = Self::default();
        for t in tasks {
            let needle = t.key.trim_start_matches('#');
            let linked: Vec<&PullRequest> =
                prs.iter().copied().filter(|p| mentions(&p.title, needle) || mentions(&p.branch, needle)).collect();
            if linked.is_empty() {
                continue;
            }
            for p in &linked {
                links.by_pr.entry(p.url.clone()).or_default().push(task_link(t, p, merge_stages));
            }
            if let Some(a) = alert(t, &linked, merge_stages) {
                links.alerts.insert(t.id.clone(), a);
            }
            let v = linked
                .iter()
                .map(|p| PrLink { number: p.number, state: PrState::of(p), url: p.url.clone(), pr: (*p).clone() })
                .collect();
            links.by_task.insert(t.id.clone(), v);
        }
        for t in others {
            for p in prs.iter().filter(|p| mentions(&p.title, &t.key) || mentions(&p.branch, &t.key)) {
                let v = links.by_pr.entry(p.url.clone()).or_default();
                if !v.iter().any(|x| x.key.eq_ignore_ascii_case(&t.key)) {
                    v.push(task_link(t, p, merge_stages));
                }
            }
        }
        links
    }

    pub fn prs_of(&self, task_id: &str) -> &[PrLink] {
        self.by_task.get(task_id).map_or(&[], Vec::as_slice)
    }

    pub fn tasks_of(&self, pr_url: &str) -> &[TaskLink] {
        self.by_pr.get(pr_url).map_or(&[], Vec::as_slice)
    }

    pub fn alert_of(&self, task_id: &str) -> Option<Alert> {
        self.alerts.get(task_id).copied()
    }

    /// Tasks with an alert (Home tile `mover`, L8).
    pub fn alert_count(&self) -> usize {
        self.alerts.len()
    }
}

/// Whether `hay` contains `needle` (case-insensitive) as a whole token: no letter or digit right
/// before or after it (L1).
pub fn mentions(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let (hay, needle) = (hay.to_lowercase(), needle.to_lowercase());
    let alnum = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    hay.match_indices(&needle).any(|(i, m)| !alnum(hay[..i].chars().next_back()) && !alnum(hay[i + m.len()..].chars().next()))
}

/// Task-like ids (`AB-123`: 2–6 letters, `-`, digits, as a whole token) mentioned by the titles
/// or branches of the open PRs the GitHub side lists, that are not among `tasks` (L11).
/// Uppercase, sorted, unique. Merged PRs are left out: only open ones show task pills.
pub fn missing_keys(snap: &Snapshot, tasks: &[Task]) -> Vec<String> {
    let known: HashSet<String> = tasks.iter().map(|t| t.key.to_uppercase()).collect();
    let mut out: Vec<String> = [
        &snap.mine,
        &snap.review_requested,
        &snap.threads_on_mine,
        &snap.threads_started,
        &snap.ready_mine,
        &snap.ready_reviewed,
    ]
    .into_iter()
    .flatten()
    .flat_map(|p| [task_ids(&p.title), task_ids(&p.branch)])
    .flatten()
    .filter(|k| !known.contains(k))
    .collect();
    out.sort();
    out.dedup();
    out
}

/// Every `AB-123`-like token in `text`, uppercased.
fn task_ids(text: &str) -> Vec<String> {
    let b = text.to_ascii_uppercase().into_bytes();
    let mut out = Vec::new();
    for i in 0..b.len() {
        if i > 0 && b[i - 1].is_ascii_alphanumeric() {
            continue;
        }
        let letters = b[i..].iter().take_while(|c| c.is_ascii_uppercase()).count();
        if !(2..=6).contains(&letters) || b.get(i + letters) != Some(&b'-') {
            continue;
        }
        let d0 = i + letters + 1;
        let digits = b[d0..].iter().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && !b.get(d0 + digits).is_some_and(u8::is_ascii_alphanumeric) {
            out.push(String::from_utf8_lossy(&b[i..d0 + digits]).into_owned());
        }
    }
    out
}

/// L4/L5 for one task and its linked PRs.
fn in_merge_stage(t: &Task, merge_stages: &[String]) -> bool {
    t.stage.as_deref().is_some_and(|s| merge_stages.iter().any(|m| norm(m) == norm(s)))
}

fn task_link(t: &Task, pr: &PullRequest, merge_stages: &[String]) -> TaskLink {
    TaskLink {
        key: t.key.clone(),
        stage: t.stage.clone(),
        url: t.url.clone(),
        ahead: !pr.merged && in_merge_stage(t, merge_stages),
        task: t.clone(),
    }
}

fn alert(t: &Task, prs: &[&PullRequest], merge_stages: &[String]) -> Option<Alert> {
    let past_merge = in_merge_stage(t, merge_stages);
    if prs.iter().all(|p| p.merged) {
        (!past_merge).then_some(Alert::MoveCard)
    } else {
        past_merge.then_some(Alert::StillOpen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(n: u64, title: &str, branch: &str, merged: bool) -> PullRequest {
        PullRequest {
            repo: "o/r".into(),
            number: n,
            title: title.into(),
            url: format!("https://github.com/o/r/pull/{n}"),
            author: "me".into(),
            created_at: 0,
            updated_at: n as i64,
            is_draft: false,
            open_threads: 0,
            decision: Decision::Pending,
            conflict: false,
            branch: branch.into(),
            merged,
        }
    }

    fn task(key: &str, stage: Option<&str>) -> Task {
        let mut t = Task::for_test(stage.map(Into::into), None);
        t.key = key.into();
        t.id = key.into();
        t
    }

    #[test]
    fn whole_token_matching() {
        assert!(mentions("feat/AB-12-login", "AB-12"));
        assert!(mentions("[ab-12] Corrige login", "AB-12"));
        assert!(mentions("AB-12", "ab-12"));
        assert!(mentions("CU-86abc_fix", "86abc"));
        assert!(!mentions("AB-123 Corrige", "AB-12"));
        assert!(!mentions("XAB-12", "AB-12"));
        assert!(!mentions("anything", ""));
        // A later whole occurrence counts even after a partial one.
        assert!(mentions("AB-123 e AB-12", "AB-12"));
    }

    #[test]
    fn links_both_ways_by_title_or_branch() {
        let snap = Snapshot {
            mine: vec![pr(1, "Corrige login", "feat/AB-12-login", false), pr(2, "AB-123 outra", "x", false)],
            merged: vec![pr(3, "[AB-12] parte 1", "y", true)],
            ..Snapshot::default()
        };
        let tasks = [task("AB-12", Some("Em andamento")), task("AB-123", None)];
        let l = Links::build(Some(&snap), &tasks, [], &[]);
        let nums = |id: &str| l.prs_of(id).iter().map(|p| (p.number, p.state)).collect::<Vec<_>>();
        assert_eq!(nums("AB-12"), vec![(1, PrState::Open), (3, PrState::Merged)]);
        assert_eq!(nums("AB-123"), vec![(2, PrState::Open)]);
        let t = l.tasks_of("https://github.com/o/r/pull/1");
        assert_eq!((t.len(), t[0].key.as_str(), t[0].stage.as_deref(), t[0].ahead), (1, "AB-12", Some("Em andamento"), false));
        assert_eq!(t[0].url, "https://app.clickup.com/t/t");
        assert!(Links::build(None, &tasks, [], &[]).prs_of("AB-12").is_empty());
    }

    #[test]
    fn pr_states() {
        let mut p = pr(1, "", "", false);
        assert_eq!(PrState::of(&p), PrState::Open);
        p.decision = Decision::Approved;
        assert_eq!(PrState::of(&p), PrState::Approved);
        p.is_draft = true;
        assert_eq!(PrState::of(&p), PrState::Draft);
        p.merged = true;
        assert_eq!(PrState::of(&p), PrState::Merged);
    }

    #[test]
    fn alerts_with_merge_stages() {
        let (m, o) = (pr(1, "", "", true), pr(2, "", "", false));
        // Any marked stage counts, whatever the board order.
        let s = [" homologação ".to_string(), "A fazer".to_string()];
        let a = |stage: Option<&str>, prs: &[&PullRequest]| alert(&task("K", stage), prs, &s);
        assert_eq!(a(Some("a fazer"), &[&m]), None);
        assert_eq!(a(Some("Code review"), &[&m]), Some(Alert::MoveCard));
        assert_eq!(a(None, &[&m]), Some(Alert::MoveCard));
        assert_eq!(a(Some("Homologação"), &[&m]), None);
        assert_eq!(a(Some("Homologação"), &[&m, &o]), Some(Alert::StillOpen));
        assert_eq!(a(Some("Code review"), &[&m, &o]), None); // CA5
        assert_eq!(a(Some("Code review"), &[&o]), None);
    }

    #[test]
    fn alerts_without_merge_stages() {
        let (m, o) = (pr(1, "", "", true), pr(2, "", "", false));
        for merge in [vec![], vec!["Etapa que não existe".to_string()]] {
            assert_eq!(alert(&task("K", Some("Homologação")), &[&m], &merge), Some(Alert::MoveCard));
            assert_eq!(alert(&task("K", Some("Homologação")), &[&o], &merge), None); // CA6
        }
    }

    #[test]
    fn legacy_single_merge_stage_is_read() {
        let mut c = crate::clickup::ClickUpConfig { merge_stage: " X ".into(), ..Default::default() };
        assert_eq!(c.merged_stages(), ["X"]);
        c.merge_stages = vec!["Y".into()];
        assert_eq!(c.merged_stages(), ["Y"]);
    }

    #[test]
    fn missing_keys_any_prefix_open_prs_only() {
        let snap = Snapshot {
            mine: vec![
                pr(1, "feat(docs): x", "feat/AG-4953", false),
                pr(2, "AG-12 e ag-77", "reg-2276", false),
                pr(3, "bump protobufjs-7.6.6", "dependabot/AG-5x", false),
                pr(4, "1AG-9 e ABCDEFG-1", "AG-", false),
            ],
            merged: vec![pr(5, "REG-1", "x", true)],
            ..Snapshot::default()
        };
        let tasks = [task("AG-12", None), task("#abc", None)];
        assert_eq!(missing_keys(&snap, &tasks), ["AG-4953", "AG-77", "REG-2276"]);
        assert_eq!(task_ids("[REG-2304] e (ST-07)"), ["REG-2304", "ST-07"]);
    }

    #[test]
    fn others_link_only_on_the_pr_side() {
        let snap = Snapshot { mine: vec![pr(1, "x", "feat/AG-4953", false)], ..Snapshot::default() };
        let other = task("AG-4953", Some("Produção"));
        let l = Links::build(Some(&snap), &[], [&other], &["produção".to_string()]);
        let url = "https://github.com/o/r/pull/1";
        let t = &l.tasks_of(url)[0];
        assert_eq!((t.key.as_str(), t.stage.as_deref()), ("AG-4953", Some("Produção")));
        assert!(t.ahead, "open PR, task already in a merge stage");
        assert_eq!(l.alert_count(), 0);
        assert!(l.prs_of("AG-4953").is_empty());
    }

    #[test]
    fn alert_count_for_home() {
        let snap = Snapshot { merged: vec![pr(3, "AB-1", "", true)], ..Snapshot::default() };
        let tasks = [task("AB-1", Some("Code review")), task("AB-2", Some("Code review"))];
        let l = Links::build(Some(&snap), &tasks, [], &["Homologação".to_string()]);
        assert_eq!(l.alert_count(), 1);
        assert_eq!(l.alert_of("AB-1"), Some(Alert::MoveCard));
        assert_eq!(l.alert_of("AB-2"), None);
    }
}

