//! YouTube system (docs/SPEC-youtube.md): the night bot's packages ready for a manual upload.
//! Reads the files the bot writes; the only writes are `subido` in `pacote.json` and the
//! calendar mark (Y4). The schedule switch runs the bot's own `agendar` command (Y5).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Uploaded packages kept in the collapsed list (Y4).
const MAX_UPLOADED: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct YoutubeConfig {
    /// Bot folder; empty = `%USERPROFILE%\Backup OneDrive\Projetos\bot-videos`.
    pub bot: String,
}

impl YoutubeConfig {
    pub fn bot_path(&self) -> PathBuf {
        match self.bot.trim() {
            "" => home().join("Backup OneDrive").join("Projetos").join("bot-videos"),
            v => PathBuf::from(v),
        }
    }
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default())
}

/// The paths the bot uses, from its own `config/canais.json` (one source of truth).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotPaths {
    pub packages: PathBuf,
    pub calendar: PathBuf,
}

pub fn bot_paths(bot: &Path) -> Result<BotPaths, String> {
    let file = bot.join("config").join("canais.json");
    let text = std::fs::read_to_string(&file).map_err(|_| format!("Bot não encontrado em {}", bot.display()))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("config/canais.json inválido: {e}"))?;
    // The bot writes "C:/…": Explorer's /select only takes backslashes (Y3 "Abrir pasta").
    let get = |k: &str| v.get(k).and_then(Value::as_str).map(|s| PathBuf::from(s.replace('/', "\\"))).ok_or(format!("config/canais.json sem \"{k}\""));
    Ok(BotPaths { packages: get("pastaPacotes")?, calendar: get("calendario")? })
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Package {
    #[serde(skip)]
    pub dir: PathBuf,
    pub id: String,
    pub lang: String,
    pub canal: String,
    pub data_calendario: String,
    pub titulo: String,
    pub descricao: String,
    pub tags: String,
    pub duracao_segundos: f64,
    pub video: String,
    pub thumbnail: String,
    pub pronto_em: String,
    #[serde(default)]
    pub avisos: Vec<String>,
    pub subido: bool,
    #[serde(default)]
    pub subido_em: Option<String>,
}

impl Package {
    pub fn video_path(&self) -> PathBuf {
        self.dir.join(&self.video)
    }
    pub fn thumbnail_path(&self) -> PathBuf {
        self.dir.join(&self.thumbnail)
    }
    /// `23:05` or `1:02:05`.
    pub fn duration(&self) -> String {
        let s = self.duracao_segundos.max(0.0) as u64;
        let (h, m, r) = (s / 3600, (s % 3600) / 60, s % 60);
        if h > 0 { format!("{h}:{m:02}:{r:02}") } else { format!("{m}:{r:02}") }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChannelRun {
    pub lang: String,
    pub canal: Option<String>,
    pub titulo: Option<String>,
    pub resultado: Option<String>,
    pub etapa: Option<String>,
    pub erro: Option<String>,
    pub avisos: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Action {
    pub em: String,
    pub texto: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Wait {
    pub lang: String,
    pub motivo: String,
    pub ate: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LastRun {
    pub inicio: String,
    pub fim: String,
    /// `ok`, `parcial`, `falhou` or `adiado`.
    pub resultado: String,
    pub canais: Vec<ChannelRun>,
    pub esperas: Vec<Wait>,
    pub erro: Option<String>,
    pub ultimas_acoes: Vec<Action>,
    pub captura: Option<String>,
}

impl LastRun {
    pub fn failed(&self) -> bool {
        matches!(self.resultado.as_str(), "falhou" | "parcial")
    }
}

/// Y9: what the bot is doing or waiting for right now (`estado/agora.json`, rewritten every step and
/// every minute while it runs).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Live {
    pub ativo: bool,
    pub comando: Option<String>,
    pub inicio: String,
    pub atualizado_em: String,
    pub fazendo: Option<LiveStep>,
    pub esperando: Option<LiveWait>,
    pub canais: Vec<ChannelRun>,
    pub fim: Option<String>,
    pub resultado: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LiveStep {
    pub texto: String,
    pub desde: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LiveWait {
    pub texto: String,
    pub ate: Option<String>,
    pub desde: String,
}

/// Minutes without a heartbeat after which a running bot is shown as possibly stopped (Y9).
pub const STALE_MIN: i64 = 3;

impl Live {
    /// Minutes since the last heartbeat, when the bot says it is running.
    pub fn silent_minutes(&self, now: i64) -> Option<i64> {
        let at = parse_utc(&self.atualizado_em)?;
        self.ativo.then_some((now - at).max(0) / 60)
    }
    pub fn stale(&self, now: i64) -> bool {
        self.silent_minutes(now).is_some_and(|m| m >= STALE_MIN)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Youtube {
    /// Ready to upload, newest first (Y2).
    pub ready: Vec<Package>,
    /// Already uploaded, newest first, at most `MAX_UPLOADED` (Y4).
    pub uploaded: Vec<Package>,
    pub last_run: Option<LastRun>,
    pub live: Option<Live>,
    pub warnings: Vec<String>,
    pub paths: Option<BotPaths>,
}

/// Reads the packages folder and the last run (Y7: a broken file becomes a warning, not an error).
pub fn load(cfg: &YoutubeConfig) -> Result<Youtube, String> {
    let bot = cfg.bot_path();
    let paths = bot_paths(&bot)?;
    let mut out = Youtube::default();
    match std::fs::read_dir(&paths.packages) {
        Ok(entries) => {
            for dir in entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
                let file = dir.join("pacote.json");
                if !file.is_file() {
                    continue; // still being written: the bot writes pacote.json last
                }
                match read_package(&file) {
                    Ok(p) => {
                        if p.subido {
                            out.uploaded.push(p);
                        } else {
                            out.ready.push(p);
                        }
                    }
                    Err(e) => out.warnings.push(e),
                }
            }
        }
        Err(_) => out.warnings.push(format!("Pasta de pacotes não encontrada: {}", paths.packages.display())),
    }
    out.ready.sort_by(|a, b| b.pronto_em.cmp(&a.pronto_em));
    out.uploaded.sort_by(|a, b| b.subido_em.cmp(&a.subido_em).then(b.pronto_em.cmp(&a.pronto_em)));
    out.uploaded.truncate(MAX_UPLOADED);
    let last = bot.join("estado").join("ultima-execucao.json");
    if let Ok(text) = std::fs::read_to_string(&last) {
        match serde_json::from_str::<LastRun>(&text) {
            Ok(r) => out.last_run = Some(r),
            Err(e) => out.warnings.push(format!("ultima-execucao.json inválido: {e}")),
        }
    }
    if let Ok(text) = std::fs::read_to_string(bot.join("estado").join("agora.json")) {
        // Read while the bot rewrites it: a half file is skipped until the next read, not a warning.
        out.live = serde_json::from_str::<Live>(&text).ok();
    }
    out.paths = Some(paths);
    Ok(out)
}

fn read_package(file: &Path) -> Result<Package, String> {
    let name = file.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let text = std::fs::read_to_string(file).map_err(|e| format!("{name}: {e}"))?;
    let mut p: Package = serde_json::from_str(&text).map_err(|e| format!("{name}: pacote.json inválido ({e})"))?;
    p.dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    Ok(p)
}

/// Writes next to the target and renames, so a crash never leaves half a file.
fn write_atomic(file: &Path, text: &str) -> Result<(), String> {
    let tmp = file.with_extension(format!("{}.prism.tmp", file.extension().and_then(|e| e.to_str()).unwrap_or("tmp")));
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, file).map_err(|e| e.to_string())
}

/// Y4: `subido: true` and `subidoEm`, keeping every other field the bot wrote.
pub fn mark_uploaded(dir: &Path, at: &str) -> Result<(), String> {
    let file = dir.join("pacote.json");
    let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    let mut v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let obj = v.as_object_mut().ok_or("pacote.json não é um objeto")?;
    obj.insert("subido".into(), Value::Bool(true));
    obj.insert("subidoEm".into(), Value::String(at.to_owned()));
    let mut out = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    out.push('\n');
    write_atomic(&file, &out)
}

/// `Calendario-YouTube.html` → `Calendario-YouTube.estado.js` (the calendar page loads it).
pub fn calendar_state_path(calendar: &Path) -> PathBuf {
    calendar.with_extension("estado.js")
}

const STATE_PREFIX: &str = "window.ESTADO_BOT = ";

/// Y4: marks the package `id` as published in the calendar state file, keeping the other keys.
pub fn mark_calendar(calendar: &Path, id: &str) -> Result<(), String> {
    let file = calendar_state_path(calendar);
    let mut state = match std::fs::read_to_string(&file) {
        Ok(text) => parse_state(&text)?,
        Err(_) => serde_json::Map::new(),
    };
    let entry = state.entry(id.to_owned()).or_insert_with(|| Value::Object(Default::default()));
    if let Some(o) = entry.as_object_mut() {
        o.insert("pub".into(), Value::Bool(true));
    }
    let json = serde_json::to_string(&Value::Object(state)).map_err(|e| e.to_string())?;
    write_atomic(&file, &format!("{STATE_PREFIX}{json};\n"))
}

fn parse_state(text: &str) -> Result<serde_json::Map<String, Value>, String> {
    let body = text.trim().strip_prefix(STATE_PREFIX.trim_end()).unwrap_or(text).trim().trim_start_matches('=').trim();
    let body = body.trim_end_matches(';').trim();
    match serde_json::from_str::<Value>(body) {
        Ok(Value::Object(m)) => Ok(m),
        _ => Err(format!("{} com formato inesperado", STATE_PREFIX.trim_end_matches(" = "))),
    }
}

/// State of the bot's daily task (Y5), from `node bot.mjs agendar status|ligar|desligar`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub ligado: bool,
    pub proxima: Option<String>,
    pub erro: Option<String>,
}

pub fn parse_schedule(stdout: &str) -> Result<Schedule, String> {
    let line = stdout.lines().rev().find(|l| l.trim_start().starts_with('{')).ok_or("o bot não respondeu")?;
    let s: Schedule = serde_json::from_str(line.trim()).map_err(|e| format!("resposta do bot inválida: {e}"))?;
    match &s.erro {
        Some(e) => Err(e.clone()),
        None => Ok(s),
    }
}

/// Runs the bot's `agendar` command (`status`, `ligar` or `desligar`). Blocking: call off the UI thread.
pub fn schedule(cfg: &YoutubeConfig, sub: &str) -> Result<Schedule, String> {
    let bot = cfg.bot_path();
    let mut cmd = std::process::Command::new("node");
    cmd.arg(bot.join("bot.mjs")).arg("agendar").arg(sub).current_dir(&bot);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().map_err(|e| format!("não deu para rodar o node: {e}"))?;
    parse_schedule(&String::from_utf8_lossy(&out.stdout))
}

/// `2026-12-23T02:00:00.0000000-03:00` → `23/12 02:00`.
pub fn short_time(iso: &str) -> String {
    let (date, time) = iso.split_once('T').unwrap_or((iso, ""));
    let d: Vec<&str> = date.split('-').collect();
    match (d.as_slice(), time.get(..5)) {
        ([_, m, d], Some(hm)) => format!("{d}/{m} {hm}"),
        _ => iso.to_owned(),
    }
}

/// Opens Explorer with the file selected (Y3 "Abrir pasta").
pub fn reveal(path: &Path) -> Result<(), String> {
    let mut cmd = std::process::Command::new("explorer.exe");
    // Explorer only parses `/select,"path"`; `.arg()` would quote the whole thing and Explorer
    // opens Documents instead (paths of packages have spaces).
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(format!("/select,\"{}\"", path.display()));
    }
    #[cfg(not(windows))]
    cmd.arg(path);
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Opens a file with its default program (the error screenshot, Y6).
pub fn open(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err(format!("Arquivo não encontrado: {}", path.display()));
    }
    std::process::Command::new("explorer.exe").arg(path).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// unix seconds → `2026-12-22T15:00:00Z` (subidoEm, Y4).
pub fn iso_utc(unix: i64) -> String {
    let (y, m, d) = crate::platform::civil_from_days(unix.div_euclid(86_400));
    let s = unix.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s % 3600 / 60, s % 60)
}

/// `2026-12-22T05:39:15.308Z` → unix seconds (UTC only; other offsets → None).
pub fn parse_utc(iso: &str) -> Option<i64> {
    let s = iso.strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|x| x.parse::<i64>());
    let (yy, mm, dd) = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
    let mut t = time.split(':');
    let (h, mi) = (t.next()?.parse::<i64>().ok()?, t.next()?.parse::<i64>().ok()?);
    let sec = t.next().and_then(|x| x.split('.').next()?.parse::<i64>().ok()).unwrap_or(0);
    // Days from civil (Howard Hinnant).
    let y2 = if mm <= 2 { yy - 1 } else { yy };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (mm + if mm > 2 { -3 } else { 9 }) + 2) / 5 + dd - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("prism-yt-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn package_json(id: &str, ready: &str, subido: bool) -> String {
        format!(
            r#"{{"versao":1,"id":"{id}","lang":"es","canal":"Motor Sin Filtros","dataCalendario":"Qui 24/12","titulo":"Título {id}","descricao":"Linha 1\nCAPÍTULOS\n0:00 Introducción 💬","tags":"a, b","duracaoSegundos":1385.4,"video":"video.mp4","thumbnail":"thumbnail.jpg","prontoEm":"{ready}","avisos":[],"subido":{subido}}}"#
        )
    }

    fn bot_with(dir: &Path, packages: &[(&str, &str, bool)]) -> YoutubeConfig {
        let pk = dir.join("pacotes");
        std::fs::create_dir_all(dir.join("config")).unwrap();
        let cal = dir.join("Calendario-YouTube.html");
        let cfg = serde_json::json!({"pastaPacotes": pk, "calendario": cal});
        std::fs::write(dir.join("config").join("canais.json"), cfg.to_string()).unwrap();
        for (id, ready, up) in packages {
            let d = pk.join(id);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("pacote.json"), package_json(id, ready, *up)).unwrap();
        }
        YoutubeConfig { bot: dir.display().to_string() }
    }

    #[test]
    fn ca1_ready_and_uploaded() {
        let d = tmp("ca1");
        let cfg = bot_with(&d, &[("1-pt", "2026-12-22T05:39:00Z", false), ("1-fr", "2026-12-22T13:10:00Z", false), ("1-es", "2026-12-22T14:00:00Z", false), ("0-es", "2026-12-21T10:00:00Z", true)]);
        // A folder without pacote.json (still being written) is skipped; a broken one is a warning.
        std::fs::create_dir_all(d.join("pacotes").join("meio")).unwrap();
        std::fs::create_dir_all(d.join("pacotes").join("ruim")).unwrap();
        std::fs::write(d.join("pacotes").join("ruim").join("pacote.json"), "{").unwrap();
        let y = load(&cfg).unwrap();
        assert_eq!(y.ready.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["1-es", "1-fr", "1-pt"]);
        assert_eq!(y.uploaded.len(), 1);
        assert_eq!(y.warnings.len(), 1);
        assert!(y.warnings[0].starts_with("ruim:"));
        assert_eq!(y.ready[0].duration(), "23:05");
        assert!(!y.ready[0].video_path().display().to_string().contains('/'));
        assert!(y.ready[0].descricao.contains("💬"));
    }

    #[test]
    fn ca3_mark_uploaded_keeps_fields_and_marks_calendar() {
        let d = tmp("ca3");
        let cfg = bot_with(&d, &[("1-es", "2026-12-22T14:00:00Z", false)]);
        let y = load(&cfg).unwrap();
        let p = &y.ready[0];
        mark_uploaded(&p.dir, "2026-12-22T15:00:00Z").unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(p.dir.join("pacote.json")).unwrap()).unwrap();
        assert_eq!(v["subido"], true);
        assert_eq!(v["subidoEm"], "2026-12-22T15:00:00Z");
        assert_eq!(v["versao"], 1);
        assert_eq!(v["tags"], "a, b");
        let cal = y.paths.as_ref().unwrap().calendar.clone();
        std::fs::write(calendar_state_path(&cal), "window.ESTADO_BOT = {\"0-pt\": {\"pub\": true, \"nota\": 1}};\n").unwrap();
        mark_calendar(&cal, "1-es").unwrap();
        let text = std::fs::read_to_string(calendar_state_path(&cal)).unwrap();
        assert!(text.starts_with("window.ESTADO_BOT = "));
        let m = parse_state(&text).unwrap();
        assert_eq!(m["1-es"]["pub"], true);
        assert_eq!(m["0-pt"]["nota"], 1);
        let y = load(&cfg).unwrap();
        assert!(y.ready.is_empty());
        assert_eq!(y.uploaded[0].id, "1-es");
    }

    #[test]
    fn calendar_state_created_when_missing() {
        let d = tmp("cal");
        let cal = d.join("Calendario-YouTube.html");
        assert_eq!(calendar_state_path(&cal), d.join("Calendario-YouTube.estado.js"));
        mark_calendar(&cal, "2-en").unwrap();
        assert_eq!(parse_state(&std::fs::read_to_string(calendar_state_path(&cal)).unwrap()).unwrap()["2-en"]["pub"], true);
        std::fs::write(calendar_state_path(&cal), "lixo").unwrap();
        assert!(mark_calendar(&cal, "2-en").is_err());
    }

    #[test]
    fn ca5_last_run_failed() {
        let d = tmp("ca5");
        let cfg = bot_with(&d, &[]);
        std::fs::create_dir_all(d.join("estado")).unwrap();
        std::fs::write(
            d.join("estado").join("ultima-execucao.json"),
            r#"{"inicio":"a","fim":"b","resultado":"falhou","canais":[{"lang":"fr","resultado":"falhou","etapa":"estudio","erro":"botão sumiu"}],"esperas":[],"erro":"x","ultimasAcoes":[{"em":"t","texto":"passo 1"}],"captura":"c.png"}"#,
        )
        .unwrap();
        let r = load(&cfg).unwrap().last_run.unwrap();
        assert!(r.failed());
        assert_eq!(r.canais[0].erro.as_deref(), Some("botão sumiu"));
        assert_eq!(r.ultimas_acoes[0].texto, "passo 1");
    }

    #[test]
    fn y9_live_status() {
        let d = tmp("y9");
        let cfg = bot_with(&d, &[]);
        std::fs::create_dir_all(d.join("estado")).unwrap();
        std::fs::write(
            d.join("estado").join("agora.json"),
            r#"{"versao":1,"ativo":true,"pid":1,"comando":"rodar","inicio":"2026-12-23T05:00:00.000Z","atualizadoEm":"2026-12-23T05:10:00.000Z","fazendo":{"texto":"fr: gerando o roteiro (Claude Opus)","desde":"2026-12-23T05:08:00.000Z"},"esperando":{"texto":"render no Vellum: Frances","ate":null,"desde":"2026-12-23T05:09:00.000Z"},"canais":[{"lang":"fr","canal":"Moteur Magique","etapa":"renderizando"}]}"#,
        )
        .unwrap();
        let l = load(&cfg).unwrap().live.unwrap();
        assert!(l.ativo);
        assert_eq!(l.esperando.as_ref().unwrap().texto, "render no Vellum: Frances");
        assert_eq!(l.canais[0].etapa.as_deref(), Some("renderizando"));
        let at = parse_utc("2026-12-23T05:10:00.000Z").unwrap();
        assert!(!l.stale(at + 2 * 60));
        assert!(l.stale(at + 3 * 60));
        // Half written file: no live status, no warning.
        std::fs::write(d.join("estado").join("agora.json"), "{\"ativo\":tr").unwrap();
        let y = load(&cfg).unwrap();
        assert!(y.live.is_none());
        assert!(!y.warnings.iter().any(|w| w.contains("agora")));
    }

    #[test]
    fn ca6_missing_bot_is_an_error_for_this_system_only() {
        let cfg = YoutubeConfig { bot: tmp("ca6").join("nao-existe").display().to_string() };
        assert!(load(&cfg).unwrap_err().starts_with("Bot não encontrado"));
    }

    #[test]
    fn utc_parse() {
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_utc("2026-12-22T05:39:15.308Z"), Some(1_797_917_955));
        assert_eq!(parse_utc("2026-12-22T05:39:15-03:00"), None);
        assert_eq!(iso_utc(1_797_917_955), "2026-12-22T05:39:15Z");
        assert_eq!(parse_utc(&iso_utc(1_797_917_955)), Some(1_797_917_955));
    }

    #[test]
    fn schedule_output() {
        let s = parse_schedule("{\"ligado\":true,\"estado\":\"Ready\",\"proxima\":\"2026-12-23T02:00:00.0000000-03:00\"}\n").unwrap();
        assert!(s.ligado);
        assert_eq!(short_time(s.proxima.as_deref().unwrap()), "23/12 02:00");
        assert!(!parse_schedule("{\"ligado\":false}").unwrap().ligado);
        assert_eq!(parse_schedule("{\"erro\":\"sem permissão\"}").unwrap_err(), "sem permissão");
        assert!(parse_schedule("").is_err());
    }
}
