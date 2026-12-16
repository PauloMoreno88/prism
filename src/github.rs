//! GitHub access: token from `gh`, read-only GraphQL queries (S1), pure parsers.
//!
//! The token is never stored beyond a `Client` and never placed in an error message (S2).

use crate::model::{Decision, PullRequest, RepoInfo, RepoSet, Snapshot};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const GRAPHQL_URL: &str = "https://api.github.com/graphql";
const MSG_NO_AUTH: &str = "GitHub CLI não autenticado. Rode `gh auth login`.";
const MSG_BAD_TOKEN: &str = "Token inválido. Rode `gh auth login`.";
const MSG_RATE_LIMIT: &str = "Limite de requisições do GitHub atingido. Tente novamente mais tarde.";
const MAX_REPO_PAGES: usize = 20;
/// How far back merged PRs are fetched for task links.
const MERGED_DAYS: i64 = 30;
/// Pages of 100 per team PR search (GitHub search stops at 1000 results).
const TEAM_PAGES: usize = 10;

/// Runs `gh auth token` (no console window); falls back to env GITHUB_TOKEN.
pub fn get_token() -> Result<String, String> {
    if let Some(t) = gh_token() {
        return Ok(t);
    }
    token_from(std::env::var("GITHUB_TOKEN").ok())
}

fn gh_token() -> Option<String> {
    let mut cmd = std::process::Command::new("gh");
    cmd.args(["auth", "token"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let t = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// Fallback step of `get_token`, separated for tests.
fn token_from(env: Option<String>) -> Result<String, String> {
    match env.map(|t| t.trim().to_string()) {
        Some(t) if !t.is_empty() => Ok(t),
        _ => Err(MSG_NO_AUTH.to_string()),
    }
}

pub struct Client {
    token: String,
}

impl Client {
    pub fn new(token: String) -> Self {
        Self { token }
    }

    /// All open PRs for R1/R2/R3a/R3b/R11, plus recently merged ones (task links), unfiltered.
    pub fn fetch_snapshot(&self) -> Result<Snapshot, String> {
        let since = iso_date(now_unix() - MERGED_DAYS * 86_400);
        let vars = json!({
            "mergedMine": format!("is:pr is:merged author:@me merged:>={since} archived:false"),
            "mergedReviewed": format!("is:pr is:merged reviewed-by:@me -author:@me merged:>={since} archived:false"),
        });
        let data = self.graphql(SNAPSHOT_QUERY, vars)?;
        let mut s = parse_snapshot(&data)?;
        s.fetched_at = now_unix();
        Ok(s)
    }

    /// Full card data of these PRs (at most 20), for the PR popup on task cards (L17): review
    /// decision, conflict and every unresolved thread, whoever the author.
    pub fn pr_details(&self, urls: &[String]) -> Result<Vec<PullRequest>, String> {
        let urls = &urls[..urls.len().min(20)];
        if urls.is_empty() {
            return Ok(Vec::new());
        }
        let defs: Vec<String> = (0..urls.len()).map(|i| format!("$u{i}: URI!")).collect();
        let fields: Vec<String> = (0..urls.len()).map(|i| format!("r{i}: resource(url: $u{i}) {{ ...Full }}")).collect();
        let query = format!(
            "query({}) {{ {} }} {DETAILS_FRAGMENT}",
            defs.join(", "),
            fields.join(" ")
        );
        let vars: serde_json::Map<String, Value> = urls.iter().enumerate().map(|(i, u)| (format!("u{i}"), json!(u))).collect();
        let data = self.graphql(&query, Value::Object(vars))?;
        Ok(parse_details(&data, urls.len()))
    }

    /// The team's PRs in `owners` (users or orgs) for task links (SPEC-team T5): open ones and
    /// those merged in the last `MERGED_DAYS`, any author, at most 1000 each.
    pub fn fetch_team_prs(&self, owners: &[String]) -> Result<(Vec<PullRequest>, Vec<PullRequest>), String> {
        if owners.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let scope: Vec<String> = owners.iter().map(|o| format!("user:{o}")).collect();
        let scope = scope.join(" ");
        let since = iso_date(now_unix() - MERGED_DAYS * 86_400);
        let open = self.search_all(&format!("is:pr is:open archived:false {scope} sort:updated-desc"))?;
        let merged = self.search_all(&format!("is:pr is:merged merged:>={since} {scope} sort:updated-desc"))?;
        Ok((open, merged))
    }

    fn search_all(&self, q: &str) -> Result<Vec<PullRequest>, String> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..TEAM_PAGES {
            let data = self.graphql(TEAM_QUERY, json!({ "q": q, "cursor": cursor }))?;
            let (mut page, next) = parse_search_page(&data);
            out.append(&mut page);
            match next {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }
        Ok(out)
    }

    /// Repos the user can access (owner, collaborator, org member), sorted.
    pub fn list_repos(&self) -> Result<Vec<RepoInfo>, String> {
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_REPO_PAGES {
            let data = self.graphql(REPOS_QUERY, json!({ "cursor": cursor }))?;
            let (mut page, next) = parse_repos_page(&data)?;
            all.append(&mut page);
            match next {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }
        all.sort_by(|a, b| {
            a.name_with_owner
                .to_lowercase()
                .cmp(&b.name_with_owner.to_lowercase())
        });
        all.dedup_by(|a, b| a.name_with_owner == b.name_with_owner);
        Ok(all)
    }

    /// POSTs a read-only GraphQL query and returns its `data` object.
    /// Of `urls` (at most 50 are checked), those whose PR is merged, closed or gone.
    pub fn closed_prs(&self, urls: &[String]) -> Result<Vec<String>, String> {
        let urls = &urls[..urls.len().min(50)];
        if urls.is_empty() {
            return Ok(Vec::new());
        }
        let defs: Vec<String> = (0..urls.len()).map(|i| format!("$u{i}: URI!")).collect();
        let fields: Vec<String> = (0..urls.len())
            .map(|i| format!("r{i}: resource(url: $u{i}) {{ ... on PullRequest {{ state }} }}"))
            .collect();
        let query = format!("query({}) {{ {} }}", defs.join(", "), fields.join(" "));
        let vars: serde_json::Map<String, Value> =
            urls.iter().enumerate().map(|(i, u)| (format!("u{i}"), json!(u))).collect();
        let data = self.graphql(&query, Value::Object(vars))?;
        Ok(parse_closed(&data, urls))
    }

    fn graphql(&self, query: &str, variables: Value) -> Result<Value, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build()
            .into();
        let mut resp = agent
            .post(GRAPHQL_URL)
            .header("Authorization", &format!("bearer {}", self.token))
            .header("User-Agent", "Prism")
            .header("Accept", "application/json")
            .send_json(json!({ "query": query, "variables": variables }))
            .map_err(net_error)?;

        let status = resp.status().as_u16();
        let rate_exhausted = resp
            .headers()
            .get("x-ratelimit-remaining")
            .and_then(|v| v.to_str().ok())
            == Some("0");
        if status != 200 {
            let body = resp
                .body_mut()
                .with_config()
                .limit(64 * 1024)
                .read_to_string()
                .unwrap_or_default();
            return Err(status_error(status, rate_exhausted, &body));
        }
        let body: Value = resp
            .body_mut()
            .read_json()
            .map_err(|_| "Resposta inválida do GitHub.".to_string())?;
        extract_data(body)
    }
}

/// R4: keep only PRs whose repo is in `repos`.
pub fn filter_snapshot(s: Snapshot, repos: &RepoSet) -> Snapshot {
    let keep = |v: Vec<PullRequest>| -> Vec<PullRequest> {
        v.into_iter().filter(|p| repos.contains(&p.repo)).collect()
    };
    Snapshot {
        mine: keep(s.mine),
        review_requested: keep(s.review_requested),
        threads_on_mine: keep(s.threads_on_mine),
        threads_started: keep(s.threads_started),
        ready_mine: keep(s.ready_mine),
        ready_reviewed: keep(s.ready_reviewed),
        merged: keep(s.merged),
        team_open: keep(s.team_open),
        fetched_at: s.fetched_at,
        viewer: s.viewer,
    }
}

// ---------------------------------------------------------------------------
// Queries (S1: queries only, never mutations)
// ---------------------------------------------------------------------------

const SNAPSHOT_QUERY: &str = r#"
query($mergedMine: String!, $mergedReviewed: String!) {
  viewer { login }
  mergedMine: search(type: ISSUE, first: 50, query: $mergedMine) {
    nodes { ...Pr }
  }
  mergedReviewed: search(type: ISSUE, first: 50, query: $mergedReviewed) {
    nodes { ...Pr }
  }
  mine: search(type: ISSUE, first: 50, query: "is:pr is:open author:@me archived:false") {
    nodes { ...PrThreads ...BotSummary ... on PullRequest { reviewDecision mergeable latestReviews(first: 20) { nodes { author { login } } } } }
  }
  review: search(type: ISSUE, first: 50, query: "is:pr is:open review-requested:@me archived:false") {
    nodes { ...PrThreads ...BotSummary ... on PullRequest { reviewDecision mergeable latestReviews(first: 20) { nodes { author { login } state } } } }
  }
  reviewed: search(type: ISSUE, first: 50, query: "is:pr is:open reviewed-by:@me -author:@me archived:false") {
    nodes { ...PrThreads ... on PullRequest { reviewDecision mergeable latestReviews(first: 20) { nodes { author { login } state } } } }
  }
}
fragment Pr on PullRequest {
  number title url isDraft createdAt updatedAt headRefName merged
  author { login }
  repository { nameWithOwner }
}
fragment BotSummary on PullRequest {
  headRefOid
  comments(last: 5) { nodes { author { __typename } body } }
}
fragment PrThreads on PullRequest {
  ...Pr
  reviewThreads(first: 100) {
    nodes { isResolved comments(first: 1) { nodes { author { login } } } }
  }
}
"#;

/// Fields of a PR popup card (L17).
const DETAILS_FRAGMENT: &str = r#"
fragment Full on PullRequest {
  number title url isDraft createdAt updatedAt headRefName merged reviewDecision mergeable
  author { login }
  repository { nameWithOwner }
  reviewThreads(first: 100) { nodes { isResolved } }
}
"#;

/// One page of a PR search for the team's PRs (SPEC-team T5): light fields only
/// (`reviewDecision` alone makes a page ~6x slower).
const TEAM_QUERY: &str = r#"
query($q: String!, $cursor: String) {
  search(type: ISSUE, first: 100, after: $cursor, query: $q) {
    pageInfo { hasNextPage endCursor }
    nodes { ...Pr }
  }
}
fragment Pr on PullRequest {
  number title url isDraft createdAt updatedAt headRefName merged
  author { login }
  repository { nameWithOwner }
}
"#;

const REPOS_QUERY: &str = r#"
query($cursor: String) {
  viewer {
    repositories(first: 100, after: $cursor,
      affiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER],
      ownerAffiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER],
      isArchived: false, orderBy: {field: NAME, direction: ASC}) {
      pageInfo { hasNextPage endCursor }
      nodes { nameWithOwner isPrivate }
    }
  }
}
"#;

// ---------------------------------------------------------------------------
// Error mapping (never includes the token)
// ---------------------------------------------------------------------------

fn net_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => "Tempo esgotado ao contatar o GitHub.".to_string(),
        ureq::Error::Io(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => {
            "Sem conexão com o GitHub.".to_string()
        }
        _ => "Falha de rede ao contatar o GitHub.".to_string(),
    }
}

fn status_error(status: u16, rate_exhausted: bool, body: &str) -> String {
    match status {
        401 => MSG_BAD_TOKEN.to_string(),
        429 => MSG_RATE_LIMIT.to_string(),
        403 if rate_exhausted || body.to_lowercase().contains("rate limit") => {
            MSG_RATE_LIMIT.to_string()
        }
        403 => "Acesso negado pelo GitHub (HTTP 403).".to_string(),
        s if s >= 500 => format!("GitHub indisponível (HTTP {s})."),
        s => format!("Erro do GitHub (HTTP {s})."),
    }
}

/// Returns `data` from a GraphQL response body. Partial data (e.g. some org
/// blocked by SAML) is accepted; errors only fail when there is no data.
fn extract_data(body: Value) -> Result<Value, String> {
    match body.get("data") {
        Some(d) if d.is_object() => Ok(d.clone()),
        _ => Err(graphql_error(&body)),
    }
}

fn graphql_error(body: &Value) -> String {
    let first = body.get("errors").and_then(|e| e.get(0));
    let kind = first.and_then(|e| e.get("type")).and_then(Value::as_str);
    if kind == Some("RATE_LIMITED") {
        return MSG_RATE_LIMIT.to_string();
    }
    match first.and_then(|e| e.get("message")).and_then(Value::as_str) {
        Some(m) => {
            let m: String = m.chars().take(160).collect();
            format!("Erro na consulta ao GitHub: {m}")
        }
        None => "Resposta inválida do GitHub.".to_string(),
    }
}

// ---------------------------------------------------------------------------
// Pure parsers
// ---------------------------------------------------------------------------

/// Parses the `data` object of SNAPSHOT_QUERY. `fetched_at` is left at 0.
pub fn parse_snapshot(data: &Value) -> Result<Snapshot, String> {
    let viewer = data
        .pointer("/viewer/login")
        .and_then(Value::as_str)
        .ok_or("Resposta inválida do GitHub (viewer).")?;

    let nodes = |alias: &str| -> Result<&Vec<Value>, String> {
        data.get(alias)
            .and_then(|s| s.get("nodes"))
            .and_then(Value::as_array)
            .ok_or_else(|| format!("Resposta inválida do GitHub ({alias})."))
    };

    let mut mine = Vec::new();
    let mut threads_on_mine = Vec::new();
    let mut ready_mine = Vec::new();
    for n in nodes("mine")? {
        if let Some(pr) = parse_pr(n) {
            // R3a: user's PR with any unresolved thread.
            let open = count_threads(n, |_| true);
            if open > 0 {
                threads_on_mine.push(PullRequest { open_threads: open, ..pr.clone() });
            } else if !pr.is_draft && (reviewed_by_other(n, &pr.author) || bot_reviewed_head(n)) {
                // R11a: reviewed by someone else and nothing left open.
                ready_mine.push(pr.clone());
            }
            mine.push(pr);
        }
    }

    let mut review_requested = Vec::new();
    let mut ready_reviewed = Vec::new();
    for n in nodes("review")? {
        if let Some(pr) = parse_pr(n) {
            // R11d: already approved by the viewer -> only "Prontos".
            if pr.author != viewer && approved_by(n, viewer) {
                ready_reviewed.push(pr);
                continue;
            }
            // R11c: waiting for the viewer's review, but someone else already reviewed it and
            // nothing is left open: only approval and merge remain.
            let reviewed = reviewed_by_other(n, &pr.author) || bot_reviewed_head(n);
            if !pr.is_draft && pr.author != viewer && reviewed && count_threads(n, |_| true) == 0 {
                ready_reviewed.push(pr.clone());
            }
            review_requested.push(pr);
        }
    }

    let mut threads_started = Vec::new();
    for n in nodes("reviewed")? {
        if let Some(pr) = parse_pr(n) {
            if pr.author == viewer {
                continue;
            }
            // R11d: approved by the viewer -> only "Prontos", even with threads still open.
            if approved_by(n, viewer) {
                ready_reviewed.push(pr);
                continue;
            }
            // R3b: unresolved threads started by the viewer on someone else's PR.
            let open = count_threads(n, |starter| starter == Some(viewer));
            if open > 0 {
                threads_started.push(PullRequest { open_threads: open, ..pr });
            } else if !pr.is_draft && count_threads(n, |_| true) == 0 {
                // R11b: reviewed by the viewer and no thread open, by anyone.
                ready_reviewed.push(pr);
            }
        }
    }

    // Task links: optional sections (older fixtures and partial responses lack them).
    let mut merged: Vec<PullRequest> = ["mergedMine", "mergedReviewed"]
        .iter()
        .filter_map(|a| data.pointer(&format!("/{a}/nodes")).and_then(Value::as_array))
        .flatten()
        .filter_map(parse_pr)
        .collect();
    for v in [&mut threads_started, &mut ready_reviewed, &mut merged] {
        let mut seen = HashSet::new();
        v.retain(|p| seen.insert(p.url.clone()));
    }

    let mut s = Snapshot {
        mine,
        review_requested,
        threads_on_mine,
        threads_started,
        ready_mine,
        ready_reviewed,
        merged,
        team_open: Vec::new(),
        fetched_at: 0,
        viewer: viewer.to_string(),
    };
    for v in [
        &mut s.mine,
        &mut s.review_requested,
        &mut s.threads_on_mine,
        &mut s.threads_started,
        &mut s.ready_mine,
        &mut s.ready_reviewed,
    ] {
        // Ready for review before drafts; newest opened first within each.
        v.sort_by_key(|p| (p.is_draft, std::cmp::Reverse(p.created_at)));
    }
    Ok(s)
}

/// Whether a bot posted a review summary comment (`<!-- pr-review-summary -->`, e.g. Claude's
/// GitHub review) for the PR's current head commit: such bots review through a plain comment
/// plus threads, never a formal review (R11a/R11c).
fn bot_reviewed_head(pr: &Value) -> bool {
    let Some(head) = pr.get("headRefOid").and_then(Value::as_str).filter(|h| !h.is_empty()) else {
        return false;
    };
    let marker = format!("\"reviewed_head\":\"{head}\"");
    pr.pointer("/comments/nodes").and_then(Value::as_array).is_some_and(|cs| {
        cs.iter().any(|c| {
            let body = c.get("body").and_then(Value::as_str).unwrap_or_default();
            c.pointer("/author/__typename").and_then(Value::as_str) == Some("Bot")
                && body.contains("<!-- pr-review-summary -->")
                && body.contains(&marker)
        })
    })
}

/// Whether `login`'s latest review on the PR is an approval.
fn approved_by(pr: &Value, login: &str) -> bool {
    pr.pointer("/latestReviews/nodes").and_then(Value::as_array).is_some_and(|rs| {
        rs.iter().any(|r| {
            r.pointer("/author/login").and_then(Value::as_str) == Some(login)
                && r.get("state").and_then(Value::as_str) == Some("APPROVED")
        })
    })
}

/// Whether someone other than `author` (the PR's author) left a review (any state) on the PR.
fn reviewed_by_other(pr: &Value, author: &str) -> bool {
    pr.pointer("/latestReviews/nodes").and_then(Value::as_array).is_some_and(|rs| {
        rs.iter().any(|r| r.pointer("/author/login").and_then(Value::as_str).is_some_and(|a| a != author))
    })
}

/// Counts unresolved review threads whose first comment author passes `pred`.
fn count_threads(pr: &Value, pred: impl Fn(Option<&str>) -> bool) -> u32 {
    let Some(threads) = pr.pointer("/reviewThreads/nodes").and_then(Value::as_array) else {
        return 0;
    };
    threads
        .iter()
        .filter(|t| t.get("isResolved").and_then(Value::as_bool) == Some(false))
        .filter(|t| {
            pred(
                t.pointer("/comments/nodes/0/author/login")
                    .and_then(Value::as_str),
            )
        })
        .count() as u32
}

/// Parses one search node; non-PR nodes (empty objects) yield `None`.
fn parse_pr(n: &Value) -> Option<PullRequest> {
    let s = |p: &str| n.pointer(p).and_then(Value::as_str);
    Some(PullRequest {
        repo: s("/repository/nameWithOwner")?.to_string(),
        number: n.get("number")?.as_u64()?,
        title: s("/title").unwrap_or_default().to_string(),
        url: s("/url")?.to_string(),
        author: s("/author/login").unwrap_or("ghost").to_string(),
        created_at: s("/createdAt").and_then(parse_iso8601).unwrap_or(0),
        updated_at: s("/updatedAt").and_then(parse_iso8601).unwrap_or(0),
        is_draft: n.get("isDraft").and_then(Value::as_bool).unwrap_or(false),
        open_threads: 0,
        decision: match s("/reviewDecision") {
            Some("APPROVED") => Decision::Approved,
            Some("CHANGES_REQUESTED") => Decision::ChangesRequested,
            _ => Decision::Pending,
        },
        conflict: s("/mergeable") == Some("CONFLICTING"),
        branch: s("/headRefName").unwrap_or_default().to_string(),
        merged: n.get("merged").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// Parses a `pr_details` answer (`r0`, `r1`…): each PR with all its unresolved threads counted.
fn parse_details(data: &Value, n: usize) -> Vec<PullRequest> {
    (0..n)
        .filter_map(|i| {
            let node = data.get(format!("r{i}"))?;
            let pr = parse_pr(node)?;
            Some(PullRequest { open_threads: count_threads(node, |_| true), ..pr })
        })
        .collect()
}

/// Parses one TEAM_QUERY page: (PRs, next cursor if more pages).
fn parse_search_page(data: &Value) -> (Vec<PullRequest>, Option<String>) {
    let prs = data.pointer("/search/nodes").and_then(Value::as_array).into_iter().flatten().filter_map(parse_pr).collect();
    let next = (data.pointer("/search/pageInfo/hasNextPage").and_then(Value::as_bool) == Some(true))
        .then(|| data.pointer("/search/pageInfo/endCursor").and_then(Value::as_str).map(str::to_owned))
        .flatten();
    (prs, next)
}

/// Parses the `data` object of REPOS_QUERY: (repos, next cursor if more pages).
/// `rN` = null (gone / no access) or a non-OPEN state -> closed. Missing keys are kept.
pub fn parse_closed(data: &Value, urls: &[String]) -> Vec<String> {
    urls.iter()
        .enumerate()
        .filter(|(i, _)| match data.get(format!("r{i}")) {
            Some(Value::Null) => true,
            Some(v) => v.get("state").and_then(Value::as_str).is_some_and(|s| s != "OPEN"),
            None => false,
        })
        .map(|(_, u)| u.clone())
        .collect()
}

pub fn parse_repos_page(data: &Value) -> Result<(Vec<RepoInfo>, Option<String>), String> {
    let r = data
        .pointer("/viewer/repositories")
        .ok_or("Resposta inválida do GitHub (repositories).")?;
    let repos = r
        .get("nodes")
        .and_then(Value::as_array)
        .map(|ns| {
            ns.iter()
                .filter_map(|n| {
                    Some(RepoInfo {
                        name_with_owner: n.get("nameWithOwner")?.as_str()?.to_string(),
                        is_private: n.get("isPrivate").and_then(Value::as_bool).unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let more = r.pointer("/pageInfo/hasNextPage").and_then(Value::as_bool) == Some(true);
    let next = r
        .pointer("/pageInfo/endCursor")
        .and_then(Value::as_str)
        .filter(|_| more)
        .map(str::to_string);
    Ok((repos, next))
}

// ---------------------------------------------------------------------------
// Time
// ---------------------------------------------------------------------------

/// `YYYY-MM-DD` (UTC) of a unix time, for search qualifiers.
fn iso_date(unix: i64) -> String {
    let (y, m, d) = crate::platform::civil_from_days(unix.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// "YYYY-MM-DDTHH:MM:SSZ" (fractional seconds tolerated) -> unix seconds UTC.
pub fn parse_iso8601(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    if !s.ends_with('Z') {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, se) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    Some(days_from_civil(y, mo, d) * 86_400 + h * 3_600 + mi * 60 + se)
}

/// Howard Hinnant's days_from_civil: days since 1970-01-01.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(resolved: bool, starter: Option<&str>) -> Value {
        let author = starter.map(|l| json!({ "login": l })).unwrap_or(Value::Null);
        json!({ "isResolved": resolved, "comments": { "nodes": [ { "author": author } ] } })
    }

    fn pr(repo: &str, n: u64, author: &str, updated: &str, threads: Vec<Value>) -> Value {
        json!({
            "number": n,
            "title": format!("PR {n}"),
            "url": format!("https://github.com/{repo}/pull/{n}"),
            "isDraft": n.is_multiple_of(2),
            "createdAt": updated,
            "updatedAt": updated,
            "author": { "login": author },
            "repository": { "nameWithOwner": repo },
            "reviewThreads": { "nodes": threads }
        })
    }

    fn fixture() -> Value {
        json!({
            "viewer": { "login": "me" },
            "mine": { "nodes": [
                pr("me/a", 1, "me", "2024-01-01T00:00:00Z", vec![]),
                pr("me/a", 2, "me", "2024-03-01T00:00:00Z",
                   vec![thread(false, Some("bob")), thread(false, Some("me")), thread(true, Some("bob"))]),
                pr("org/b", 3, "me", "2024-02-01T00:00:00Z", vec![thread(true, Some("bob"))]),
                {}
            ]},
            "review": { "nodes": [
                pr("org/b", 10, "bob", "2024-01-05T00:00:00Z", vec![]),
                pr("org/c", 11, "ann", "2024-01-06T00:00:00Z", vec![])
            ]},
            "reviewed": { "nodes": [
                // 2 unresolved by me, 1 resolved by me, 1 unresolved by bob -> 2
                pr("org/c", 20, "ann", "2024-02-15T00:00:00Z",
                   vec![thread(false, Some("me")), thread(false, Some("me")),
                        thread(true, Some("me")), thread(false, Some("bob"))]),
                // only others' / resolved threads -> excluded
                pr("org/c", 21, "ann", "2024-04-01T00:00:00Z",
                   vec![thread(false, Some("bob")), thread(true, Some("me")), thread(false, None)]),
                // duplicate of mine #2 by url (defensive dedupe)
                pr("me/a", 2, "me", "2024-03-01T00:00:00Z", vec![thread(false, Some("me"))])
            ]}
        })
    }

    #[test]
    fn review_decision_and_conflict_parsed() {
        let mut a = pr("me/a", 1, "me", "2024-01-01T00:00:00Z", vec![]);
        a["reviewDecision"] = json!("APPROVED");
        a["mergeable"] = json!("CONFLICTING");
        let p = parse_pr(&a).unwrap();
        assert_eq!((p.decision, p.conflict), (Decision::Approved, true));

        let mut b = a.clone();
        b["reviewDecision"] = json!("CHANGES_REQUESTED");
        b["mergeable"] = json!("UNKNOWN");
        let p = parse_pr(&b).unwrap();
        assert_eq!((p.decision, p.conflict), (Decision::ChangesRequested, false));

        for d in [json!("REVIEW_REQUIRED"), Value::Null] {
            b["reviewDecision"] = d;
            assert_eq!(parse_pr(&b).unwrap().decision, Decision::Pending);
        }
        let p = parse_pr(&pr("me/a", 1, "me", "2024-01-01T00:00:00Z", vec![])).unwrap();
        assert_eq!((p.decision, p.conflict), (Decision::Pending, false));
    }

    #[test]
    fn parses_three_sections_ready_first_newest_first() {
        let s = parse_snapshot(&fixture()).unwrap();
        let nums = |v: &Vec<PullRequest>| v.iter().map(|p| p.number).collect::<Vec<_>>();
        // ready (odd) first, newest opened first; drafts (even) last
        assert_eq!(nums(&s.mine), vec![3, 1, 2]);
        assert_eq!(nums(&s.review_requested), vec![11, 10]);
        assert_eq!(nums(&s.threads_on_mine), vec![2]);
        assert_eq!(nums(&s.threads_started), vec![20]);
        let p = &s.mine[2];
        assert_eq!(p.repo, "me/a");
        assert_eq!(p.title, "PR 2");
        assert_eq!(p.url, "https://github.com/me/a/pull/2");
        assert_eq!(p.author, "me");
        assert!(p.is_draft);
        assert_eq!(p.open_threads, 0);
        assert_eq!(p.updated_at, 1_709_251_200);
        assert_eq!(s.fetched_at, 0);
    }

    #[test]
    fn r3a_counts_only_unresolved_threads() {
        let s = parse_snapshot(&fixture()).unwrap();
        let p2 = s.threads_on_mine.iter().find(|p| p.number == 2).unwrap();
        assert_eq!(p2.open_threads, 2); // any author, resolved excluded
        assert!(s.threads_on_mine.iter().all(|p| p.number != 3)); // only resolved
        assert!(s.threads_on_mine.iter().all(|p| p.number != 1)); // no threads
    }

    #[test]
    fn r3b_counts_only_unresolved_threads_started_by_viewer() {
        let s = parse_snapshot(&fixture()).unwrap();
        let p20 = s.threads_started.iter().find(|p| p.number == 20).unwrap();
        assert_eq!(p20.open_threads, 2);
        assert!(s.threads_started.iter().all(|p| p.number != 21));
    }

    #[test]
    fn own_prs_never_listed_as_threads_started() {
        let s = parse_snapshot(&fixture()).unwrap();
        assert!(s.threads_started.iter().all(|p| p.author != "me"));
        let n = s.threads_on_mine.iter().filter(|p| p.url.ends_with("me/a/pull/2")).count();
        assert_eq!(n, 1);
    }

    #[test]
    fn r11_ready_needs_a_review_and_no_open_thread() {
        let review = |by: &str| json!({ "nodes": [ { "author": { "login": by } } ] });
        let mut d = fixture();
        // #3 (no open thread) reviewed by bob -> ready; #1 only self-reviewed -> not ready.
        d["mine"]["nodes"][0]["latestReviews"] = review("me");
        d["mine"]["nodes"][2]["latestReviews"] = review("bob");
        // #2 has open threads -> never ready, even if reviewed.
        d["mine"]["nodes"][1]["latestReviews"] = review("bob");
        // Reviewed by me: #23 nothing open -> ready; #21 open thread by bob -> not; #24 draft -> not.
        d["reviewed"]["nodes"].as_array_mut().unwrap().extend([
            pr("org/c", 23, "ann", "2024-05-01T00:00:00Z", vec![thread(true, Some("me"))]),
            pr("org/c", 24, "ann", "2024-05-02T00:00:00Z", vec![]),
        ]);
        let s = parse_snapshot(&d).unwrap();
        let nums = |v: &Vec<PullRequest>| v.iter().map(|p| p.number).collect::<Vec<_>>();
        assert_eq!(nums(&s.ready_mine), vec![3]);
        assert_eq!(nums(&s.ready_reviewed), vec![23]);

        // R11c: review requested from me; #11 reviewed by bob, nothing open -> ready;
        // #10 has an open thread -> not; a review only by the author does not count.
        let mut d = fixture();
        d["review"]["nodes"][0]["latestReviews"] = review("bob");
        d["review"]["nodes"][0]["reviewThreads"] = json!({ "nodes": [thread(false, Some("bob"))] });
        d["review"]["nodes"][1]["latestReviews"] = review("bob");
        let mut own = pr("org/c", 13, "ann", "2024-01-07T00:00:00Z", vec![]);
        own["latestReviews"] = review("ann");
        d["review"]["nodes"].as_array_mut().unwrap().push(own);
        let s = parse_snapshot(&d).unwrap();
        assert_eq!(nums(&s.ready_reviewed), vec![11]);
        assert_eq!(nums(&s.review_requested), vec![13, 11, 10], "still listed in Revisão");
    }

    #[test]
    fn bot_summary_for_current_head_counts_as_review() {
        let summary = |kind: &str, head: &str| {
            json!({ "nodes": [ { "author": { "__typename": kind },
                "body": format!("<!-- pr-review-summary -->\n<!-- pr-review-state: {{\"reviewed_head\":\"{head}\"}} -->\nResumo") } ] })
        };
        let mut d = fixture();
        // Revisão: #11 bot summary for its head -> ready; #10 has an open thread -> not.
        for i in [0, 1] {
            d["review"]["nodes"][i]["headRefOid"] = json!("abc");
            d["review"]["nodes"][i]["comments"] = summary("Bot", "abc");
        }
        d["review"]["nodes"][0]["reviewThreads"] = json!({ "nodes": [thread(false, Some("claude"))] });
        // Mine: #3 (nothing open) summary for an older head -> not ready; #1 by a user -> not.
        d["mine"]["nodes"][2]["headRefOid"] = json!("new");
        d["mine"]["nodes"][2]["comments"] = summary("Bot", "old");
        d["mine"]["nodes"][0]["headRefOid"] = json!("abc");
        d["mine"]["nodes"][0]["comments"] = summary("User", "abc");
        let s = parse_snapshot(&d).unwrap();
        let nums = |v: &Vec<PullRequest>| v.iter().map(|p| p.number).collect::<Vec<_>>();
        assert_eq!(nums(&s.ready_reviewed), vec![11]);
        assert!(s.ready_mine.is_empty());

        d["mine"]["nodes"][2]["comments"] = summary("Bot", "new");
        assert_eq!(nums(&parse_snapshot(&d).unwrap().ready_mine), vec![3]);
    }

    #[test]
    fn r11d_approved_by_me_moves_to_prontos_only() {
        let approved = |by: &str, state: &str| json!({ "nodes": [ { "author": { "login": by }, "state": state } ] });
        let mut d = fixture();
        // #10 in Revisão and #20 in "Que eu fiz" (open threads): both approved by me.
        d["review"]["nodes"][0]["latestReviews"] = approved("me", "APPROVED");
        d["reviewed"]["nodes"][0]["latestReviews"] = approved("me", "APPROVED");
        // #11 approved by bob only (stays in Revisão; also ready by R11c, nothing open);
        // #21 commented by me: unchanged.
        d["review"]["nodes"][1]["latestReviews"] = approved("bob", "APPROVED");
        d["reviewed"]["nodes"][1]["latestReviews"] = approved("me", "COMMENTED");
        let s = parse_snapshot(&d).unwrap();
        let nums = |v: &Vec<PullRequest>| v.iter().map(|p| p.number).collect::<Vec<_>>();
        assert_eq!(nums(&s.review_requested), vec![11]);
        assert!(s.threads_started.is_empty());
        let mut ready = nums(&s.ready_reviewed);
        ready.sort();
        assert_eq!(ready, vec![10, 11, 20]);
    }

    #[test]
    fn merged_prs_parsed_deduped_and_filtered() {
        let merged = |repo: &str, n: u64| {
            let mut p = pr(repo, n, "me", "2024-05-01T00:00:00Z", vec![]);
            p["merged"] = json!(true);
            p["headRefName"] = json!(format!("feat/AB-{n}"));
            p
        };
        let mut d = fixture();
        d["mergedMine"] = json!({ "nodes": [merged("org/c", 31), {}] });
        d["mergedReviewed"] = json!({ "nodes": [merged("org/b", 33), merged("org/c", 31)] });
        let s = parse_snapshot(&d).unwrap();
        assert_eq!(s.merged.iter().map(|p| p.number).collect::<Vec<_>>(), vec![31, 33]);
        assert!(s.merged.iter().all(|p| p.merged));
        assert_eq!(s.merged[0].branch, "feat/AB-31");
        assert!(s.mine.iter().all(|p| !p.merged && p.branch.is_empty()));
        let repos: RepoSet = ["org/b".to_string()].into_iter().collect();
        assert_eq!(filter_snapshot(s, &repos).merged.len(), 1);
        // Older responses without the merged sections still parse.
        assert!(parse_snapshot(&fixture()).unwrap().merged.is_empty());
    }

    #[test]
    fn team_search_page_parsed_with_cursor() {
        let mut p = pr("org/c", 40, "ann", "2024-05-01T00:00:00Z", vec![]);
        p["headRefName"] = json!("reg-1");
        let data = json!({ "search": { "pageInfo": { "hasNextPage": true, "endCursor": "c1" }, "nodes": [p, {}] } });
        let (prs, next) = parse_search_page(&data);
        assert_eq!((prs.len(), prs[0].branch.as_str(), next.as_deref()), (1, "reg-1", Some("c1")));
        let last = json!({ "search": { "pageInfo": { "hasNextPage": false, "endCursor": "c2" }, "nodes": [] } });
        assert_eq!(parse_search_page(&last).1, None);
    }

    #[test]
    fn pr_details_count_every_open_thread() {
        let mut a = pr("org/c", 50, "ann", "2024-05-01T00:00:00Z", vec![thread(false, Some("bob")), thread(false, None), thread(true, None)]);
        a["reviewDecision"] = json!("CHANGES_REQUESTED");
        a["mergeable"] = json!("CONFLICTING");
        let data = json!({ "r0": a, "r1": null });
        let v = parse_details(&data, 2);
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].open_threads, v[0].decision, v[0].conflict), (2, Decision::ChangesRequested, true));
    }

    #[test]
    fn iso_date_of_unix() {
        assert_eq!(iso_date(0), "1970-01-01");
        assert_eq!(iso_date(951_827_696), "2000-02-29");
    }

    #[test]
    fn parse_snapshot_rejects_missing_sections() {
        assert!(parse_snapshot(&json!({ "viewer": { "login": "me" } })).is_err());
        assert!(parse_snapshot(&json!({})).is_err());
    }

    #[test]
    fn filter_snapshot_keeps_selected_repos_only() {
        let s = parse_snapshot(&fixture()).unwrap();
        let repos: RepoSet = ["org/c".to_string()].into_iter().collect();
        let f = filter_snapshot(s.clone(), &repos);
        assert!(f.mine.is_empty());
        assert_eq!(f.review_requested.len(), 1);
        assert!(f.threads_on_mine.is_empty());
        assert_eq!(f.threads_started.len(), 1);
        assert_eq!(f.threads_started[0].number, 20);
        assert_eq!(f.fetched_at, s.fetched_at);
        assert_eq!(f.viewer, "me");
        assert_eq!(
            filter_snapshot(s, &RepoSet::new()),
            Snapshot { viewer: "me".into(), ..Snapshot::default() }
        );
    }

    #[test]
    fn iso8601_conversion() {
        assert_eq!(parse_iso8601("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso8601("2000-02-29T12:34:56Z"), Some(951_827_696));
        assert_eq!(parse_iso8601("2024-03-01T00:00:00Z"), Some(1_709_251_200));
        assert_eq!(parse_iso8601("2024-03-01T00:00:00.123Z"), Some(1_709_251_200));
        assert_eq!(parse_iso8601("1969-12-31T23:59:59Z"), Some(-1));
        assert_eq!(parse_iso8601("2024-13-01T00:00:00Z"), None);
        assert_eq!(parse_iso8601("garbage"), None);
        assert_eq!(parse_iso8601("2024-03-01T00:00:00+01:00"), None);
    }

    #[test]
    fn repos_page_parsing() {
        let d = json!({ "viewer": { "repositories": {
            "pageInfo": { "hasNextPage": true, "endCursor": "abc" },
            "nodes": [ { "nameWithOwner": "me/a", "isPrivate": true }, { "nameWithOwner": "org/b", "isPrivate": false } ]
        }}});
        let (r, next) = parse_repos_page(&d).unwrap();
        assert_eq!(r.len(), 2);
        assert!(r[0].is_private);
        assert_eq!(next.as_deref(), Some("abc"));
        let d = json!({ "viewer": { "repositories": {
            "pageInfo": { "hasNextPage": false, "endCursor": "zzz" }, "nodes": [] }}});
        assert_eq!(parse_repos_page(&d).unwrap().1, None);
    }

    #[test]
    fn errors_never_contain_token() {
        let secret = "dummy-token-for-tests";
        assert_eq!(token_from(None).unwrap_err(), MSG_NO_AUTH);
        assert_eq!(token_from(Some("  ".into())).unwrap_err(), MSG_NO_AUTH);
        assert_eq!(token_from(Some(format!(" {secret}\n"))).unwrap(), secret);
        for (st, rl) in [(401, false), (403, true), (403, false), (429, false), (500, false), (404, false)] {
            assert!(!status_error(st, rl, "").contains(secret));
        }
        assert_eq!(status_error(401, false, ""), MSG_BAD_TOKEN);
        assert_eq!(status_error(403, false, "API rate limit exceeded"), MSG_RATE_LIMIT);
        assert_eq!(status_error(429, false, ""), MSG_RATE_LIMIT);
    }

    #[test]
    fn closed_prs_parsed() {
        let urls: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        let data = json!({ "r0": { "state": "OPEN" }, "r1": { "state": "MERGED" }, "r2": null });
        assert_eq!(parse_closed(&data, &urls), ["b", "c"]);
    }

    #[test]
    fn graphql_errors_mapped() {
        let e = extract_data(json!({ "errors": [ { "type": "RATE_LIMITED", "message": "x" } ] })).unwrap_err();
        assert_eq!(e, MSG_RATE_LIMIT);
        let e = extract_data(json!({ "data": null, "errors": [ { "message": "Bad field" } ] })).unwrap_err();
        assert!(e.contains("Bad field"));
        assert!(extract_data(json!({ "data": { "viewer": {} }, "errors": [ { "message": "SAML" } ] })).is_ok());
    }

    #[test]
    fn queries_are_read_only() {
        for q in [SNAPSHOT_QUERY, REPOS_QUERY] {
            assert!(!q.to_lowercase().contains("mutation"));
        }
    }
}
