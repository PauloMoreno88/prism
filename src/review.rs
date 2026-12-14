//! "Revisar com IA": starts a coding agent (Claude Code / Codex) in a Herdr space,
//! through the herdr-core CLI (`hc`), with a prompt to review one PR.

use crate::model::PullRequest;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

/// One AI the user can pick: a display name and the program that starts it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    pub name: String,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReviewConfig {
    pub agents: Vec<Agent>,
    /// Prompt template: `{url}`, `{repo}` and `{number}` are replaced.
    pub prompt: String,
    /// Herdr space name (as shown in Herdr, e.g. "skills").
    pub space: String,
    /// Working directory of the agent (where the review skill is available).
    pub cwd: String,
    /// Reviews running at once; the rest wait in a queue.
    pub max_parallel: u32,
    /// Agent picked last (preselected for batch reviews).
    pub last_agent: String,
}

pub const DEFAULT_PROMPT: &str = "Use a skill pr-review para revisar de forma independente o PR {url}. \
Clone o repositório em uma pasta temporária se precisar do código. Publique a revisão no PR conforme a skill.";

impl Default for ReviewConfig {
    fn default() -> Self {
        Self {
            agents: vec![
                Agent { name: "claude".into(), command: "claude".into() },
                Agent { name: "codex".into(), command: "codex.cmd".into() },
            ],
            prompt: DEFAULT_PROMPT.into(),
            space: "skills".into(),
            cwd: String::new(),
            max_parallel: 3,
            last_agent: String::new(),
        }
    }
}

/// Last AI review of a PR, kept in `%APPDATA%\Prism\reviews.json` until the PR is
/// merged or closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub agent: String,
    /// Herdr terminal address ("" until started).
    #[serde(default)]
    pub terminal: String,
    pub started_at: i64,
    /// Unix seconds when the agent finished (or failed); `None` while running.
    #[serde(default)]
    pub finished_at: Option<i64>,
    #[serde(default)]
    pub failed: bool,
    /// Waiting for a free slot (see `max_parallel`).
    #[serde(default)]
    pub queued: bool,
}

impl Record {
    /// Queued or running: not finished yet.
    pub fn running(&self) -> bool {
        self.finished_at.is_none()
    }

    /// Holds a slot: started (or starting) and not finished.
    pub fn active(&self) -> bool {
        self.running() && !self.queued
    }
}

/// The PR fields `launch` needs, from `https://github.com/<owner>/<repo>/pull/<n>`.
pub fn pr_from_url(url: &str) -> Option<PullRequest> {
    let path = url.strip_prefix("https://github.com/")?;
    let mut parts = path.split('/');
    let (owner, repo, kind, n) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if kind != "pull" || parts.next().is_some() || owner.is_empty() || repo.is_empty() {
        return None;
    }
    Some(PullRequest {
        repo: format!("{owner}/{repo}"),
        number: n.parse().ok()?,
        title: String::new(),
        url: url.to_owned(),
        author: String::new(),
        created_at: 0,
        updated_at: 0,
        is_draft: false,
        open_threads: 0,
        decision: Default::default(),
        conflict: false,
        branch: String::new(),
        merged: false,
    })
}

/// PR url -> last review.
pub type Log = BTreeMap<String, Record>;

fn log_path() -> Option<PathBuf> {
    crate::config::default_path().map(|p| p.with_file_name("reviews.json"))
}

/// Missing or invalid file -> empty log.
pub fn load_log() -> Log {
    log_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_log(log: &Log) -> Result<(), String> {
    let p = log_path().ok_or("APPDATA não definido")?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Erro ao criar pasta de dados: {e}"))?;
    }
    let json = serde_json::to_string_pretty(log).map_err(|e| e.to_string())?;
    std::fs::write(p, json).map_err(|e| format!("Erro ao salvar revisões: {e}"))
}

/// Agent state read from `hc get`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Running,
    /// Finished at (unix seconds).
    Done(i64),
    Failed(i64),
}

/// `get` = `hc get <t>` output; `None` when the terminal no longer exists.
/// An agent that ended its turn waits for input (`done`/`idle`) instead of exiting.
pub fn progress(get: Option<&Value>, now: i64) -> Progress {
    let Some(t) = get else { return Progress::Failed(now) };
    let secs = |key: &str| t.get(key).and_then(Value::as_i64).map_or(now, |ms| ms / 1000);
    if t.get("state").and_then(Value::as_str) != Some("live") {
        let ok = t.get("exit_code").and_then(Value::as_i64) == Some(0);
        let at = secs("finished_ms");
        return if ok { Progress::Done(at) } else { Progress::Failed(at) };
    }
    let status = t.pointer("/status/state").and_then(Value::as_str);
    let turns = t.get("turn").and_then(Value::as_u64).unwrap_or(0);
    match status {
        Some("done" | "idle") if turns > 0 => Progress::Done(secs("status_ms")),
        _ => Progress::Running,
    }
}

/// Polls the agent's terminal until it finishes; blocking (run it on its own thread).
/// Gives up after 6 h (the review stays "em revisão").
pub fn watch(terminal: &str) -> Option<Progress> {
    for _ in 0..(6 * 60 * 60 / 5) {
        let now = crate::github::now_unix();
        let p = match hc(&["get", terminal]) {
            Ok(v) => progress(Some(&v), now),
            Err(e) if e.contains("no terminal") => progress(None, now),
            // Herdr not reachable right now: keep waiting.
            Err(_) => Progress::Running,
        };
        if p != Progress::Running {
            return Some(p);
        }
        std::thread::sleep(Duration::from_secs(5));
    }
    None
}

/// Fills the template and makes it safe to pass on a command line that may go
/// through `cmd.exe` (`.cmd` wrappers): no line breaks, quotes or shell signs.
pub fn build_prompt(template: &str, pr: &PullRequest) -> String {
    let text = template
        .replace("{url}", &pr.url)
        .replace("{repo}", &pr.repo)
        .replace("{number}", &pr.number.to_string());
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !matches!(c, '"' | '%' | '^' | '&' | '|' | '<' | '>' | '!' | '`'))
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_codex(command: &str) -> bool {
    let file = command.rsplit(['\\', '/']).next().unwrap_or(command);
    file.to_ascii_lowercase().starts_with("codex")
}

/// Program + arguments: the agent runs unattended, with its approvals decided automatically
/// (no prompts for the user) instead of skipped.
pub fn agent_argv(agent: &Agent, prompt: &str) -> Vec<String> {
    let cmd = agent.command.trim().to_owned();
    if is_codex(&cmd) {
        // Approvals go through Codex's automatic review, in the workspace-write sandbox.
        vec![cmd, "--approve-for-me".into(), prompt.into()]
    } else {
        // Claude Code's auto mode: a classifier approves safe actions on its own.
        vec![cmd, prompt.into(), "--permission-mode".into(), "auto".into()]
    }
}

/// Terminal name in Herdr: `rv-<repo>-<n>`, 1–32 of a-z 0-9 - _.
pub fn terminal_name(pr: &PullRequest) -> String {
    let repo = pr.repo.split_once('/').map_or(pr.repo.as_str(), |(_, r)| r);
    let suffix = format!("-{}", pr.number);
    let mut base: String = format!("rv-{repo}")
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    base.truncate(32 - suffix.len());
    base + &suffix
}

/// Herdr space id of the first live terminal shown as `<space> / …`.
/// `ls` lists terminals (address + where); `get` gives a terminal's labels.
pub fn find_space_address(ls: &Value, space: &str) -> Option<String> {
    let prefix = format!("{} / ", space.trim().to_lowercase());
    ls.get("terminals")?.as_array()?.iter().find_map(|t| {
        let live = t.get("state").and_then(Value::as_str) == Some("live");
        let place = t.get("where").and_then(Value::as_str)?.to_lowercase();
        (live && place.starts_with(&prefix)).then(|| t.get("address")?.as_str().map(str::to_owned))?
    })
}

pub fn space_id(get: &Value) -> Option<String> {
    get.pointer("/labels/herdr.space")?.as_str().map(str::to_owned)
}

fn hc_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("Programs").join("herdr-core").join("hc.exe"))
        .filter(|p| p.exists())
        .unwrap_or_else(|| "hc".into())
}

fn hc(args: &[&str]) -> Result<Value, String> {
    // `--json` right after the subcommand: with `run`, whatever follows the program goes to it.
    let (sub, rest) = args.split_first().ok_or("Herdr: comando vazio.")?;
    let mut cmd = Command::new(hc_path());
    cmd.arg(sub).arg("--json").args(rest);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().map_err(|_| "Herdr (hc) não encontrado.".to_owned())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let msg = serde_json::from_str::<Value>(&err)
            .ok()
            .and_then(|v| v.pointer("/error/message").or(v.get("message")).and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| err.trim().chars().take(160).collect());
        return Err(format!("Herdr: {msg}"));
    }
    serde_json::from_slice(&out.stdout).map_err(|_| "Herdr: resposta inválida.".to_owned())
}

/// Starts the review agent in a new tab of the configured Herdr space and returns its
/// terminal address. Blocking (run it off the UI thread).
pub fn launch(cfg: &ReviewConfig, agent: &Agent, pr: &PullRequest) -> Result<String, String> {
    if !crate::platform::is_allowed_url(&pr.url) {
        return Err("URL do PR inválida.".into());
    }
    if cfg.cwd.trim().is_empty() {
        return Err("Defina a pasta de trabalho da revisão nas configurações.".into());
    }
    let ls = hc(&["ls"]).map_err(|e| format!("{e} O Herdr está aberto?"))?;
    let addr = find_space_address(&ls, &cfg.space)
        .ok_or_else(|| format!("Space '{}' não encontrado no Herdr.", cfg.space.trim()))?;
    let space = space_id(&hc(&["get", &addr])?).ok_or("Herdr: space sem identificador.")?;

    let argv = agent_argv(agent, &build_prompt(&cfg.prompt, pr));
    let label = format!("herdr.space={space}");
    let name = terminal_name(pr);
    let mut args = vec!["run", "--bg", "--no-parent", "--cwd", cfg.cwd.trim(), "--label", &label];
    let named = [args.as_slice(), &["--name", &name]].concat();
    let argv_ref: Vec<&str> = argv.iter().map(String::as_str).collect();
    // The name is unique among live terminals: if this PR already has one, start unnamed.
    let started = hc(&[named.as_slice(), &argv_ref].concat()).or_else(|_| {
        args.extend(&argv_ref);
        hc(&args)
    })?;
    started.get("address").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| "Herdr: resposta inválida.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pr(repo: &str, n: u64) -> PullRequest {
        PullRequest {
            repo: repo.into(),
            number: n,
            title: "t".into(),
            url: format!("https://github.com/{repo}/pull/{n}"),
            author: "a".into(),
            created_at: 0,
            updated_at: 0,
            is_draft: false,
            open_threads: 0,
            decision: Default::default(),
            conflict: false,
            branch: String::new(),
            merged: false,
        }
    }

    #[test]
    fn prompt_is_filled_and_shell_safe() {
        let p = build_prompt("Revise {url}\n({repo} #{number}) & \"rm\" %PATH% | x > y", &pr("acme/api", 7));
        assert_eq!(p, "Revise https://github.com/acme/api/pull/7 (acme/api #7) rm PATH x y");
    }

    #[test]
    fn argv_per_agent_kind() {
        let codex = Agent { name: "codex".into(), command: "codex.cmd".into() };
        assert_eq!(agent_argv(&codex, "p"), ["codex.cmd", "--approve-for-me", "p"]);
        let claude = Agent { name: "my-claude".into(), command: "C:\\bin\\my-claude.cmd".into() };
        assert_eq!(agent_argv(&claude, "p"), ["C:\\bin\\my-claude.cmd", "p", "--permission-mode", "auto"]);
    }

    #[test]
    fn terminal_names_are_valid() {
        assert_eq!(terminal_name(&pr("Acme-Corp/portal", 158)), "rv-portal-158");
        let long = terminal_name(&pr("o/a.very.long.repository_name.with-many-parts", 12345));
        assert!(long.len() <= 32 && long.ends_with("-12345"), "{long}");
        assert!(long.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'));
    }

    #[test]
    fn pr_parsed_from_url() {
        let p = pr_from_url("https://github.com/acme/api/pull/42").unwrap();
        assert_eq!((p.repo.as_str(), p.number), ("acme/api", 42));
        assert!(pr_from_url("https://github.com/acme/api/issues/42").is_none());
        assert!(pr_from_url("https://github.com/acme/api/pull/x").is_none());
        assert!(pr_from_url("https://evil.com/acme/api/pull/1").is_none());
    }

    #[test]
    fn progress_from_terminal_state() {
        let live = |status: &str, turn: u64| json!({ "state": "live", "turn": turn, "status_ms": 5_000, "status": { "state": status } });
        assert_eq!(progress(Some(&live("working", 1)), 9), Progress::Running);
        // Just started, before its first turn.
        assert_eq!(progress(Some(&live("idle", 0)), 9), Progress::Running);
        assert_eq!(progress(Some(&live("done", 2)), 9), Progress::Done(5));
        assert_eq!(progress(Some(&live("blocked", 1)), 9), Progress::Running);
        let ended = |code: i64| json!({ "state": "finished", "exit_code": code, "finished_ms": 7_000 });
        assert_eq!(progress(Some(&ended(1)), 9), Progress::Failed(7));
        assert_eq!(progress(Some(&ended(0)), 9), Progress::Done(7));
        assert_eq!(progress(None, 9), Progress::Failed(9));
    }

    #[test]
    fn finds_live_terminal_of_space() {
        let ls = json!({ "terminals": [
            { "address": "t1", "state": "finished", "where": "skills / 1" },
            { "address": "t2", "state": "live", "where": "portal / 1" },
            { "address": "t3", "state": "live", "where": "Skills / 2" },
        ]});
        assert_eq!(find_space_address(&ls, "skills").as_deref(), Some("t3"));
        assert_eq!(find_space_address(&ls, "outro"), None);
        assert_eq!(space_id(&json!({ "labels": { "herdr.space": "sp1" } })).as_deref(), Some("sp1"));
    }
}
