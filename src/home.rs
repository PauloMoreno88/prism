//! Home dashboards (docs/SPEC-home.md): what matters most in each system, as pure functions
//! over the data the app already has. Times are unix seconds; `now` is passed in.

use crate::clickup::Task;
use crate::model::{Decision, PullRequest, Snapshot};
use std::collections::HashSet;

/// GitHub tiles (H5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GhCounts {
    /// Review requests that are not drafts.
    pub review: usize,
    /// My PRs with changes requested.
    pub changes: usize,
    /// My PRs with a merge conflict.
    pub conflicts: usize,
    /// Unresolved threads on my PRs + started by me.
    pub threads: usize,
}

pub fn gh_counts(s: &Snapshot) -> GhCounts {
    GhCounts {
        review: s.review_requested.iter().filter(|p| !p.is_draft).count(),
        changes: s.mine.iter().filter(|p| p.decision == Decision::ChangesRequested).count(),
        conflicts: s.mine.iter().filter(|p| p.conflict).count(),
        threads: s.threads_on_mine.len() + s.threads_started.len(),
    }
}

/// Up to `n` PRs waiting for the user (H5): review requests (not drafts) oldest first, then
/// my PRs with changes requested or a conflict, least recently updated first.
pub fn urgent_prs(s: &Snapshot, n: usize) -> Vec<&PullRequest> {
    let mut review: Vec<&PullRequest> = s.review_requested.iter().filter(|p| !p.is_draft).collect();
    review.sort_by_key(|p| p.created_at);
    let mut mine: Vec<&PullRequest> =
        s.mine.iter().filter(|p| p.decision == Decision::ChangesRequested || p.conflict).collect();
    mine.sort_by_key(|p| p.updated_at);
    let mut seen = HashSet::new();
    review.into_iter().chain(mine).filter(|p| seen.insert(p.url.as_str())).take(n).collect()
}

/// ClickUp tiles (H6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DueCounts {
    /// Due before now.
    pub overdue: usize,
    /// Due from now until the end of today.
    pub today: usize,
    /// Due after today, within 7 days from now.
    pub week: usize,
}

/// `day_end` = the next local midnight (see [`day_end`]).
pub fn due_counts(tasks: &[Task], now: i64, day_end: i64) -> DueCounts {
    let mut c = DueCounts::default();
    for due in tasks.iter().filter_map(|t| t.due_at) {
        if due < now {
            c.overdue += 1;
        } else if due < day_end {
            c.today += 1;
        } else if due <= now + 7 * 86_400 {
            c.week += 1;
        }
    }
    c
}

/// Next local midnight, from `now` and the local wall-clock time `HH:MM` at `now`.
pub fn day_end(now: i64, local_hhmm: &str) -> i64 {
    let mut it = local_hhmm.split(':').map(|x| x.trim().parse::<i64>().unwrap_or(0));
    let (h, m) = (it.next().unwrap_or(0), it.next().unwrap_or(0));
    now - (h * 3600 + m * 60 + now.rem_euclid(60)) + 86_400
}

/// Tasks per stage for the bar (H6): board order, then other stages by name, no stage ("") last.
pub fn stage_bar(tasks: &[Task], stages: &[String]) -> Vec<(String, usize)> {
    let mut bar: Vec<(String, usize)> = Vec::new();
    for t in tasks {
        let k = t.stage.clone().unwrap_or_default();
        match bar.iter_mut().find(|(s, _)| *s == k) {
            Some((_, n)) => *n += 1,
            None => bar.push((k, 1)),
        }
    }
    bar.sort_by_key(|(k, _)| (k.is_empty(), stages.iter().position(|s| s == k).unwrap_or(usize::MAX), k.to_lowercase()));
    bar
}

/// Up to `n` tasks with a due date, earliest first (H6).
pub fn urgent_tasks(tasks: &[Task], n: usize) -> Vec<&Task> {
    let mut v: Vec<&Task> = tasks.iter().filter(|t| t.due_at.is_some()).collect();
    v.sort_by_key(|t| t.due_at);
    v.truncate(n);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn pr(url: &str, created: i64, updated: i64) -> PullRequest {
        PullRequest {
            repo: "o/r".into(),
            number: 1,
            title: url.into(),
            url: url.into(),
            author: "a".into(),
            created_at: created,
            updated_at: updated,
            is_draft: false,
            open_threads: 0,
            decision: Decision::Pending,
            conflict: false,
            branch: String::new(),
            merged: false,
        }
    }

    fn task(stage: Option<&str>, due: Option<i64>) -> Task {
        Task::for_test(stage.map(Into::into), due)
    }

    #[test]
    fn github_counts_and_urgent_order() {
        let mut draft = pr("draft", 1, 1);
        draft.is_draft = true;
        let mut changes = pr("changes", 5, 50);
        changes.decision = Decision::ChangesRequested;
        let mut conflict = pr("conflict", 6, 40);
        conflict.conflict = true;
        let s = Snapshot {
            review_requested: vec![pr("new", 30, 30), draft, pr("old", 10, 99)],
            mine: vec![changes, conflict, pr("fine", 1, 1)],
            threads_on_mine: vec![pr("t1", 1, 1)],
            threads_started: vec![pr("t2", 1, 1), pr("t3", 1, 1)],
            ..Default::default()
        };
        assert_eq!(gh_counts(&s), GhCounts { review: 2, changes: 1, conflicts: 1, threads: 3 });
        let urls: Vec<&str> = urgent_prs(&s, 3).iter().map(|p| p.url.as_str()).collect();
        assert_eq!(urls, ["old", "new", "conflict"]);
        assert_eq!(urgent_prs(&s, 10).len(), 4);
    }

    #[test]
    fn due_buckets_around_midnight_and_week_edge() {
        // 22:30 local -> midnight in 1h30.
        let end = day_end(NOW, "22:30");
        assert_eq!(end - NOW, 90 * 60 - NOW.rem_euclid(60));
        let tasks = [
            task(None, Some(NOW - 1)),              // overdue
            task(None, Some(end - 1)),              // today
            task(None, Some(end)),                  // tomorrow -> week
            task(None, Some(NOW + 7 * 86_400)),     // week edge
            task(None, Some(NOW + 7 * 86_400 + 1)), // beyond
            task(None, None),
        ];
        assert_eq!(due_counts(&tasks, NOW, end), DueCounts { overdue: 1, today: 1, week: 2 });
    }

    #[test]
    fn stage_bar_board_order_no_stage_last() {
        let tasks = [task(None, None), task(Some("Done?"), None), task(Some("Doing"), None), task(Some("To do"), None), task(Some("Doing"), None)];
        let stages = vec!["To do".to_string(), "Doing".to_string()];
        assert_eq!(
            stage_bar(&tasks, &stages),
            vec![("To do".into(), 1), ("Doing".into(), 2), ("Done?".into(), 1), (String::new(), 1)]
        );
    }

    #[test]
    fn urgent_tasks_earliest_due_first() {
        let tasks = [task(None, Some(30)), task(None, None), task(None, Some(10)), task(None, Some(20))];
        let due: Vec<Option<i64>> = urgent_tasks(&tasks, 2).iter().map(|t| t.due_at).collect();
        assert_eq!(due, [Some(10), Some(20)]);
    }
}
