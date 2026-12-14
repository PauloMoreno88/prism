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
}

/// A task as seen from a PR card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskLink {
    pub key: String,
    pub stage: Option<String>,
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
    /// `stages`: board order of the stage field; `merge_stage`: setting (may be empty);
    /// `others`: tasks outside the user's list, looked up by key (PR side only, L11).
    pub fn build<'a>(
        snap: Option<&Snapshot>,
        tasks: &[Task],
        others: impl IntoIterator<Item = &'a Task>,
        stages: &[String],
        merge_stage: &str,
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
                links.by_pr.entry(p.url.clone()).or_default().push(TaskLink { key: t.key.clone(), stage: t.stage.clone() });
            }
            if let Some(a) = alert(t, &linked, stages, merge_stage) {
                links.alerts.insert(t.id.clone(), a);
            }
            let v = linked.iter().map(|p| PrLink { number: p.number, state: PrState::of(p) }).collect();
            links.by_task.insert(t.id.clone(), v);
        }
        for t in others {
            for p in prs.iter().filter(|p| mentions(&p.title, &t.key) || mentions(&p.branch, &t.key)) {
                let v = links.by_pr.entry(p.url.clone()).or_default();
                if !v.iter().any(|x| x.key.eq_ignore_ascii_case(&t.key)) {
                    v.push(TaskLink { key: t.key.clone(), stage: t.stage.clone() });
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

/// Keys like `AB-123` mentioned by the snapshot's PRs (title or branch) that are not among
/// `tasks`, for the prefixes the user's own custom ids use (`AB-`). Uppercase, sorted, unique.
pub fn missing_keys(snap: &Snapshot, tasks: &[Task]) -> Vec<String> {
    let known: HashSet<String> = tasks.iter().map(|t| t.key.to_uppercase()).collect();
    let prefixes: HashSet<String> = tasks
        .iter()
        .filter_map(|t| t.key.rsplit_once('-'))
        .filter(|(p, n)| !p.is_empty() && !p.starts_with('#') && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .map(|(p, _)| format!("{}-", p.to_uppercase()))
        .collect();
    let mut out: Vec<String> = [
        &snap.mine,
        &snap.review_requested,
        &snap.threads_on_mine,
        &snap.threads_started,
        &snap.ready_mine,
        &snap.ready_reviewed,
        &snap.merged,
    ]
    .into_iter()
    .flatten()
    .flat_map(|p| [p.title.to_uppercase(), p.branch.to_uppercase()])
    .flat_map(|text| {
        let mut found = Vec::new();
        for pre in &prefixes {
            for (i, _) in text.match_indices(pre.as_str()) {
                let digits: String = text[i + pre.len()..].chars().take_while(char::is_ascii_digit).collect();
                let before = text[..i].chars().next_back().is_some_and(char::is_alphanumeric);
                let after = text[i + pre.len() + digits.len()..].chars().next().is_some_and(char::is_alphanumeric);
                if !digits.is_empty() && !before && !after {
                    found.push(format!("{pre}{digits}"));
                }
            }
        }
        found
    })
    .filter(|k| !known.contains(k))
    .collect();
    out.sort();
    out.dedup();
    out
}

/// L4/L5 for one task and its linked PRs.
fn alert(t: &Task, prs: &[&PullRequest], stages: &[String], merge_stage: &str) -> Option<Alert> {
    let pos = |s: &str| stages.iter().position(|x| norm(x) == norm(s));
    let merge = Some(merge_stage).filter(|s| !s.trim().is_empty()).and_then(pos);
    let at = t.stage.as_deref().and_then(pos);
    let past_merge = matches!((at, merge), (Some(a), Some(m)) if a >= m);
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

    fn stages() -> Vec<String> {
        ["A fazer", "Em andamento", "Code review", "Homologação"].map(String::from).to_vec()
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
        let l = Links::build(Some(&snap), &tasks, [], &stages(), "");
        let nums = |id: &str| l.prs_of(id).iter().map(|p| (p.number, p.state)).collect::<Vec<_>>();
        assert_eq!(nums("AB-12"), vec![(1, PrState::Open), (3, PrState::Merged)]);
        assert_eq!(nums("AB-123"), vec![(2, PrState::Open)]);
        let t = l.tasks_of("https://github.com/o/r/pull/1");
        assert_eq!(t, [TaskLink { key: "AB-12".into(), stage: Some("Em andamento".into()) }]);
        assert!(Links::build(None, &tasks, [], &stages(), "").prs_of("AB-12").is_empty());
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
    fn alerts_with_merge_stage() {
        let (m, o) = (pr(1, "", "", true), pr(2, "", "", false));
        let s = stages();
        let a = |stage: Option<&str>, prs: &[&PullRequest]| alert(&task("K", stage), prs, &s, " homologação ");
        assert_eq!(a(Some("Code review"), &[&m]), Some(Alert::MoveCard));
        assert_eq!(a(None, &[&m]), Some(Alert::MoveCard));
        assert_eq!(a(Some("Homologação"), &[&m]), None);
        assert_eq!(a(Some("Homologação"), &[&m, &o]), Some(Alert::StillOpen));
        assert_eq!(a(Some("Code review"), &[&m, &o]), None); // CA5
        assert_eq!(a(Some("Code review"), &[&o]), None);
    }

    #[test]
    fn alerts_without_merge_stage() {
        let (m, o) = (pr(1, "", "", true), pr(2, "", "", false));
        let s = stages();
        for merge in ["", "Etapa que não existe"] {
            assert_eq!(alert(&task("K", Some("Homologação")), &[&m], &s, merge), Some(Alert::MoveCard));
            assert_eq!(alert(&task("K", Some("Homologação")), &[&o], &s, merge), None); // CA6
        }
    }

    #[test]
    fn missing_keys_by_known_prefixes() {
        let snap = Snapshot {
            mine: vec![
                pr(1, "feat(docs): x", "feat/AG-4953", false),
                pr(2, "AG-12 e ag-77", "x", false),
                pr(3, "bump protobufjs-7.6.6", "dependabot/AG-5x", false),
                pr(4, "XAG-9", "AG-", false),
            ],
            ..Snapshot::default()
        };
        let tasks = [task("AG-12", None), task("#abc", None)];
        assert_eq!(missing_keys(&snap, &tasks), ["AG-4953", "AG-77"]);
        assert!(missing_keys(&snap, &[task("#abc", None)]).is_empty());
    }

    #[test]
    fn others_link_only_on_the_pr_side() {
        let snap = Snapshot { mine: vec![pr(1, "x", "feat/AG-4953", false)], ..Snapshot::default() };
        let other = task("AG-4953", Some("Produção"));
        let l = Links::build(Some(&snap), &[], [&other], &stages(), "");
        let url = "https://github.com/o/r/pull/1";
        assert_eq!(l.tasks_of(url), [TaskLink { key: "AG-4953".into(), stage: Some("Produção".into()) }]);
        assert_eq!(l.alert_count(), 0);
        assert!(l.prs_of("AG-4953").is_empty());
    }

    #[test]
    fn alert_count_for_home() {
        let snap = Snapshot { merged: vec![pr(3, "AB-1", "", true)], ..Snapshot::default() };
        let tasks = [task("AB-1", Some("Code review")), task("AB-2", Some("Code review"))];
        let l = Links::build(Some(&snap), &tasks, [], &stages(), "Homologação");
        assert_eq!(l.alert_count(), 1);
        assert_eq!(l.alert_of("AB-1"), Some(Alert::MoveCard));
        assert_eq!(l.alert_of("AB-2"), None);
    }
}
