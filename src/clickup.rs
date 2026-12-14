//! ClickUp access: personal token from the Windows Credential Manager, read-only REST v2
//! (`GET` only, CS3), pure parsers.
//!
//! The token never leaves a `Client`, is sent only to `api.clickup.com` and is never placed in
//! an error message (CS1, CS2, CS5).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;

const API: &str = "https://api.clickup.com/api/v2";
/// Credential Manager entry holding the token.
pub const CRED_TARGET: &str = "Prism/ClickUp";
const MAX_PAGES: u32 = 10;
/// Parent names looked up per refresh (the rest show without a name until the next one).
const MAX_PARENT_LOOKUPS: usize = 20;
const MAX_LOOKUPS: usize = 20;
const MSG_BAD_TOKEN: &str = "Token do ClickUp inválido. Atualize nas Configurações.";
const MSG_RATE_LIMIT: &str = "Limite de requisições do ClickUp atingido. Tente novamente em instantes.";
pub const MSG_PICK_TEAM: &str = "Escolha o workspace do ClickUp nas Configurações.";

/// Settings of the ClickUp side (no secrets: the token lives in the Credential Manager).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClickUpConfig {
    /// Workspace ("team" in the API); empty = the only one the token can see.
    pub team_id: String,
    /// Name of the dropdown custom field with the task's stage; empty = no stage filter/grouping.
    pub stage_field: String,
    /// Stage meaning "done": tasks in it are hidden.
    pub done_stage: String,
    /// Stages in which a task's PR should already be merged (task links, L4/L5); empty = not set.
    pub merge_stages: Vec<String>,
    /// Legacy single "merge stage and after" setting; read once, then saved as `merge_stages`.
    #[serde(skip_serializing)]
    pub merge_stage: String,
    /// Stage groups order set by dragging (lowercase names).
    pub stage_order: Vec<String>,
}

impl ClickUpConfig {
    /// `merge_stages`, or the legacy single stage while not migrated yet.
    pub fn merged_stages(&self) -> Vec<String> {
        if self.merge_stages.is_empty() && !self.merge_stage.trim().is_empty() {
            return vec![self.merge_stage.trim().to_owned()];
        }
        self.merge_stages.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// Shown id: the workspace's custom id (e.g. `AB-123`) when enabled, else the task id.
    pub key: String,
    pub id: String,
    pub name: String,
    pub url: String,
    /// Selected option of the stage field, if any.
    pub stage: Option<String>,
    /// Unix seconds.
    pub updated_at: i64,
    pub due_at: Option<i64>,
    /// Parent task id (subtasks), and its name once known.
    pub parent: Option<String>,
    pub parent_name: Option<String>,
    closed: bool,
}

#[cfg(test)]
impl Task {
    /// A minimal open task for other modules' tests.
    pub fn for_test(stage: Option<String>, due_at: Option<i64>) -> Self {
        Task {
            key: "#t".into(),
            id: "t".into(),
            name: "t".into(),
            url: "https://app.clickup.com/t/t".into(),
            stage,
            updated_at: 0,
            due_at,
            parent: None,
            parent_name: None,
            closed: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tasks {
    /// Not finished, most recently updated first.
    pub items: Vec<Task>,
    /// Options of the stage field in board order (for grouping).
    pub stages: Vec<String>,
    pub fetched_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Team {
    pub id: String,
    pub name: String,
}

pub struct Client {
    token: String,
}

impl Client {
    pub fn new(token: String) -> Self {
        Self { token }
    }

    pub fn teams(&self) -> Result<Vec<Team>, String> {
        Ok(parse_teams(&self.get("/team", &[])?))
    }

    /// Open tasks assigned to the user, minus the done stage. `parents` caches parent names
    /// across refreshes (id -> name).
    pub fn fetch(&self, cfg: &ClickUpConfig, parents: &mut HashMap<String, String>) -> Result<Tasks, String> {
        let team = self.team(cfg)?;
        let me = self
            .get("/user", &[])?
            .pointer("/user/id")
            .and_then(Value::as_u64)
            .ok_or("Resposta inválida do ClickUp (usuário).")?
            .to_string();

        let mut raw = Vec::new();
        for page in 0..MAX_PAGES {
            let page = page.to_string();
            let query = [
                ("page", page.as_str()),
                ("assignees[]", me.as_str()),
                ("subtasks", "true"),
                ("include_closed", "false"),
            ];
            let data = self.get(&format!("/team/{team}/task"), &query)?;
            let tasks = data.get("tasks").and_then(Value::as_array).ok_or("Resposta inválida do ClickUp (tarefas).")?;
            raw.extend(tasks.iter().cloned());
            if tasks.is_empty() || data.get("last_page").and_then(Value::as_bool).unwrap_or(true) {
                break;
            }
        }

        let mut out = build_tasks(&raw, cfg);
        // Parent names: from the list itself, the cache, or one lookup each (bounded).
        let known: HashMap<String, String> = out.items.iter().map(|t| (t.id.clone(), t.name.clone())).collect();
        parents.extend(known);
        let mut lookups = 0;
        for t in &mut out.items {
            let Some(pid) = t.parent.clone() else { continue };
            if !parents.contains_key(&pid) && lookups < MAX_PARENT_LOOKUPS {
                lookups += 1;
                if let Some(name) = self.get(&format!("/task/{pid}"), &[]).ok().and_then(|v| str_at(&v, "/name")) {
                    parents.insert(pid.clone(), name);
                }
            }
            t.parent_name = parents.get(&pid).cloned();
        }
        out.fetched_at = crate::github::now_unix();
        Ok(out)
    }

    /// The configured workspace, or the only one the token can see.
    fn team(&self, cfg: &ClickUpConfig) -> Result<String, String> {
        if !cfg.team_id.is_empty() {
            return Ok(cfg.team_id.clone());
        }
        match self.teams()?.as_slice() {
            [one] => Ok(one.id.clone()),
            _ => Err(MSG_PICK_TEAM.into()),
        }
    }

    /// Tasks by custom id (any assignee, closed or done included), for PRs that mention a task
    /// outside the user's list (SPEC-links L11). At most 20 per call; `None` = not found or failed.
    pub fn lookup(&self, cfg: &ClickUpConfig, keys: &[String]) -> Vec<(String, Option<Task>)> {
        let Ok(team) = self.team(cfg) else { return Vec::new() };
        let query = [("custom_task_ids", "true"), ("team_id", team.as_str())];
        // Keys come from PR titles: only plain ids ever reach the URL path.
        keys.iter()
            .filter(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
            .take(MAX_LOOKUPS)
            .map(|k| (k.clone(), self.get(&format!("/task/{k}"), &query).ok().and_then(|v| parse_task(&v, &cfg.stage_field))))
            .collect()
    }

    fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build()
            .into();
        let mut req = agent
            .get(format!("{API}{path}"))
            .header("Authorization", &self.token)
            .header("User-Agent", "Prism")
            .header("Accept", "application/json");
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        let mut resp = req.call().map_err(net_error)?;
        let status = resp.status().as_u16();
        if status != 200 {
            return Err(status_error(status));
        }
        resp.body_mut()
            .with_config()
            .limit(16 * 1024 * 1024)
            .read_json()
            .map_err(|_| "Resposta inválida do ClickUp.".to_string())
    }
}

fn net_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => "Tempo esgotado ao contatar o ClickUp.".into(),
        ureq::Error::Io(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => {
            "Sem conexão com o ClickUp.".into()
        }
        _ => "Falha de rede ao contatar o ClickUp.".into(),
    }
}

/// Fixed messages only: response bodies are never shown (CS5).
fn status_error(status: u16) -> String {
    match status {
        401 => MSG_BAD_TOKEN.into(),
        429 => MSG_RATE_LIMIT.into(),
        403 => "Acesso negado pelo ClickUp (HTTP 403).".into(),
        404 => "Workspace do ClickUp não encontrado. Confira nas Configurações.".into(),
        s if s >= 500 => format!("ClickUp indisponível (HTTP {s})."),
        s => format!("Erro do ClickUp (HTTP {s})."),
    }
}

// ---------------------------------------------------------------------------
// Pure parsers
// ---------------------------------------------------------------------------

fn str_at(v: &Value, p: &str) -> Option<String> {
    v.pointer(p).and_then(Value::as_str).map(str::to_owned)
}

/// Milliseconds as a JSON string or number -> unix seconds.
fn ms_at(v: &Value, p: &str) -> Option<i64> {
    let x = v.pointer(p)?;
    let ms = x.as_i64().or_else(|| x.as_str()?.trim().parse().ok())?;
    Some(ms.div_euclid(1000))
}

fn parse_teams(data: &Value) -> Vec<Team> {
    data.get("teams")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|t| {
                    let id = t.get("id").and_then(|i| i.as_str().map(str::to_owned).or_else(|| i.as_u64().map(|n| n.to_string())))?;
                    Some(Team { name: str_at(t, "/name").unwrap_or_else(|| id.clone()), id })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn norm(s: &str) -> String {
    s.trim().to_lowercase()
}

/// The stage field of a task, by name (trimmed, case-insensitive).
fn stage_field<'a>(task: &'a Value, field: &str) -> Option<&'a Value> {
    if field.trim().is_empty() {
        return None;
    }
    let want = norm(field);
    task.get("custom_fields")?
        .as_array()?
        .iter()
        .find(|f| f.get("name").and_then(Value::as_str).is_some_and(|n| norm(n) == want))
}

/// Dropdown options as (orderindex, id, name), in board order.
fn options(field: &Value) -> Vec<(i64, String, String)> {
    let mut v: Vec<(i64, String, String)> = field
        .pointer("/type_config/options")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .enumerate()
                .filter_map(|(i, o)| {
                    let idx = o.get("orderindex").and_then(|x| x.as_i64().or_else(|| x.as_str()?.parse().ok()));
                    Some((idx.unwrap_or(i as i64), str_at(o, "/id").unwrap_or_default(), str_at(o, "/name")?))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|o| o.0);
    v
}

/// Selected option name: `value` is the option id, or its orderindex (number or numeric string).
fn selected(field: &Value) -> Option<String> {
    let value = field.get("value")?;
    let opts = options(field);
    if let Some(s) = value.as_str()
        && let Some(o) = opts.iter().find(|o| !o.1.is_empty() && o.1 == s)
    {
        return Some(o.2.clone());
    }
    let idx = value.as_i64().or_else(|| value.as_str()?.trim().parse().ok())?;
    opts.into_iter().find(|o| o.0 == idx).map(|o| o.2)
}

fn parse_task(v: &Value, field: &str) -> Option<Task> {
    let id = str_at(v, "/id")?;
    Some(Task {
        key: str_at(v, "/custom_id").filter(|s| !s.is_empty()).unwrap_or_else(|| format!("#{id}")),
        name: str_at(v, "/name").unwrap_or_default(),
        url: str_at(v, "/url").unwrap_or_else(|| format!("https://app.clickup.com/t/{id}")),
        stage: stage_field(v, field).and_then(selected),
        updated_at: ms_at(v, "/date_updated").unwrap_or(0),
        due_at: ms_at(v, "/due_date"),
        parent: str_at(v, "/parent"),
        parent_name: None,
        closed: str_at(v, "/status/type").is_some_and(|t| t == "closed" || t == "done"),
        id,
    })
}

/// Parses, drops closed/done-status and done-stage tasks (C3/C4), sorts newest update first, and takes
/// the stage order from the first task carrying the field.
pub fn build_tasks(raw: &[Value], cfg: &ClickUpConfig) -> Tasks {
    let done = norm(&cfg.done_stage);
    let mut seen = std::collections::HashSet::new();
    let mut items: Vec<Task> = raw
        .iter()
        .filter_map(|v| parse_task(v, &cfg.stage_field))
        .filter(|t| !t.closed)
        .filter(|t| done.is_empty() || t.stage.as_deref().is_none_or(|s| norm(s) != done))
        .filter(|t| seen.insert(t.id.clone()))
        .collect();
    items.sort_by_key(|t| std::cmp::Reverse(t.updated_at));
    let stages = raw
        .iter()
        .find_map(|v| stage_field(v, &cfg.stage_field))
        .map(|f| options(f).into_iter().map(|o| o.2).collect())
        .unwrap_or_default();
    Tasks { items, stages, fetched_at: 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn field(value: Value) -> Value {
        json!({
            "name": "Etapa ", "type": "drop_down", "value": value,
            "type_config": { "options": [
                { "id": "o-dev", "name": "Desenvolvimento", "orderindex": 0 },
                { "id": "o-prod", "name": "Produção", "orderindex": 2 },
                { "id": "o-qa", "name": "Homologação", "orderindex": "1" }
            ]}
        })
    }

    fn task(id: &str, updated: &str, stage: Option<Value>) -> Value {
        let fields = stage.map(|s| vec![field(s)]).unwrap_or_default();
        json!({
            "id": id, "custom_id": null, "name": format!("T {id}"),
            "url": format!("https://app.clickup.com/t/{id}"),
            "date_updated": updated, "due_date": null, "parent": null,
            "status": { "status": "em andamento", "type": "custom" },
            "custom_fields": fields
        })
    }

    fn cfg() -> ClickUpConfig {
        ClickUpConfig { stage_field: "etapa".into(), done_stage: " PRODUÇÃO".into(), ..Default::default() }
    }

    #[test]
    fn parses_ids_dates_and_parent() {
        let mut v = task("abc", "1700000000999", None);
        v["custom_id"] = json!("AB-12");
        v["due_date"] = json!("1700086400000");
        v["parent"] = json!("p1");
        let t = parse_task(&v, "").unwrap();
        assert_eq!(t.key, "AB-12");
        assert_eq!(t.updated_at, 1_700_000_000);
        assert_eq!(t.due_at, Some(1_700_086_400));
        assert_eq!(t.parent.as_deref(), Some("p1"));
        assert_eq!(t.stage, None);

        let t = parse_task(&task("xyz", "5", None), "").unwrap();
        assert_eq!((t.key.as_str(), t.due_at), ("#xyz", None));
        assert!(parse_task(&json!({ "name": "no id" }), "").is_none());
    }

    #[test]
    fn stage_by_orderindex_or_option_id() {
        let get = |value: Value| parse_task(&task("a", "0", Some(value)), "ETAPA").unwrap().stage;
        assert_eq!(get(json!(1)).as_deref(), Some("Homologação"));
        assert_eq!(get(json!("2")).as_deref(), Some("Produção"));
        assert_eq!(get(json!("o-dev")).as_deref(), Some("Desenvolvimento"));
        assert_eq!(get(Value::Null), None);
        assert_eq!(get(json!(9)), None);
    }

    #[test]
    fn filters_done_stage_and_closed_newest_first() {
        let mut closed = task("c", "40", None);
        closed["status"]["type"] = json!("closed");
        let mut feito = task("f", "60000", None);
        feito["status"]["type"] = json!("done");
        let raw = vec![
            feito,
            task("dev", "10000", Some(json!(0))),
            task("prod", "50", Some(json!("o-prod"))),
            task("none", "30000", None),
            closed,
            task("qa", "20000", Some(json!(1))),
            task("dev", "10000", Some(json!(0))), // duplicate id
        ];
        let t = build_tasks(&raw, &cfg());
        let ids: Vec<&str> = t.items.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["none", "qa", "dev"]);
        assert_eq!(t.stages, ["Desenvolvimento", "Homologação", "Produção"]);

        // No stage configured: only the closed rule applies (CA3).
        let t = build_tasks(&raw, &ClickUpConfig::default());
        assert_eq!(t.items.len(), 4);
        assert!(t.stages.is_empty());
    }

    #[test]
    fn teams_parsed() {
        let d = json!({ "teams": [ { "id": "9", "name": "Acme" }, { "id": 7 } ] });
        assert_eq!(
            parse_teams(&d),
            vec![Team { id: "9".into(), name: "Acme".into() }, Team { id: "7".into(), name: "7".into() }]
        );
        assert!(parse_teams(&json!({})).is_empty());
    }

    #[test]
    fn errors_never_contain_token() {
        for s in [400, 401, 403, 404, 429, 500, 503] {
            let m = status_error(s);
            assert!(!m.contains("pk_"), "{m}");
        }
        assert_eq!(status_error(401), MSG_BAD_TOKEN);
    }
}
