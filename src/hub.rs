//! Developer Hub (docs/SPEC-hub.md): reads the TEN daily, the personal activity and the vault
//! health from local files. Read-only; the scheduled task of the vault writes them.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const SECTION: &str = "## Ontem na TEN";
const SENTENCE: &str = "Em uma frase:";
/// Newest dailies kept for navigation.
const MAX_DAYS: usize = 60;
/// Weekday minute of the day after which a missing daily is worth a warning (08:30, D1).
const DUE_MINUTE: u32 = 8 * 60 + 30;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubConfig {
    /// Vault folder; empty = `%USERPROFILE%\Developer-Brain`.
    pub vault: String,
}

impl HubConfig {
    pub fn path(&self) -> PathBuf {
        match self.vault.trim() {
            "" => PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Developer-Brain"),
            v => PathBuf::from(v),
        }
    }

    /// Vault name for Obsidian links.
    pub fn name(&self) -> String {
        self.path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    Text { text: String, bold: bool },
    Url { label: String, url: String },
    /// `[[target|label]]`
    Note { label: String, target: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Heading,
    Quote,
    Bullet,
    Task { done: bool },
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    pub spans: Vec<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    /// `AAAA-MM-DD`
    pub date: String,
    pub lines: Vec<Line>,
}

impl Day {
    pub fn pending(&self) -> usize {
        self.lines.iter().filter(|l| l.kind == Kind::Task { done: false }).count()
    }

    /// The "Em uma frase" text, or the last line when there is none (day without activity).
    pub fn sentence(&self) -> String {
        let plain = |l: &Line| l.spans.iter().map(Span::label).collect::<String>();
        let quote = self.lines.iter().find(|l| l.kind == Kind::Quote).map(plain);
        let text = quote.or_else(|| self.lines.last().map(plain)).unwrap_or_default();
        text.trim().trim_start_matches(SENTENCE).trim().to_owned()
    }
}

impl Span {
    pub fn label(&self) -> &str {
        match self {
            Span::Text { text, .. } => text,
            Span::Url { label, .. } | Span::Note { label, .. } => label,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Commit {
    pub repo: String,
    /// `AAAA-MM-DD HH:MM`
    pub quando: String,
    pub assunto: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Pr {
    pub repo: String,
    pub numero: u32,
    pub titulo: String,
    pub url: String,
    pub estado: String,
}

impl Pr {
    pub fn state(&self) -> &str {
        match self.estado.as_str() {
            "MERGED" => "mesclado",
            "OPEN" => "aberto",
            "CLOSED" => "fechado",
            "RASCUNHO" => "rascunho",
            other => other,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepoActivity {
    pub commits: Vec<Commit>,
    pub prs: Vec<Pr>,
    pub reviews: Vec<Pr>,
}

/// Personal repositories (D3); the TEN data of the same file is never read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Personal {
    pub from: String,
    pub to: String,
    pub repos: BTreeMap<String, RepoActivity>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Health {
    /// Local `AAAA-MM-DD HH:MM` of the check.
    pub em: String,
    pub orfas: Vec<String>,
    pub links_quebrados: Vec<String>,
    pub fora_do_indice: Vec<String>,
    pub projetos_desatualizados: Vec<String>,
}

impl Health {
    pub fn total(&self) -> usize {
        self.orfas.len() + self.links_quebrados.len() + self.fora_do_indice.len() + self.projetos_desatualizados.len()
    }
}

/// Last run of the daily task, from its log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub at: String,
    pub text: String,
    pub failed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hub {
    /// Days with a daily section, newest first.
    pub days: Vec<Day>,
    pub personal: Option<Personal>,
    pub health: Option<Health>,
    pub run: Option<Run>,
    /// Files that exist but could not be read (pt-BR).
    pub warnings: Vec<String>,
}

/// Error = the folder is not a Hub vault (D5).
pub fn load(vault: &Path) -> Result<Hub, String> {
    let daily = vault.join("00-Hub").join("Daily");
    let data = vault.join(".hub").join("daily").join("dados");
    let mut hub = Hub::default();
    let dates = |dir: &Path, ext: &str| -> Option<Vec<String>> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(ext).map(str::to_owned))
            .filter(|n| is_date(n))
            .collect();
        v.sort_unstable_by(|a, b| b.cmp(a));
        Some(v)
    };
    let notes = dates(&daily, ".md").ok_or_else(|| format!("Hub não encontrado em {}", vault.display()))?;
    for date in notes {
        if hub.days.len() == MAX_DAYS {
            break;
        }
        match std::fs::read_to_string(daily.join(format!("{date}.md"))) {
            Ok(s) => hub.days.extend(parse_day(&date, &s)),
            Err(_) => hub.warnings.push(format!("Não foi possível ler a daily de {}", br_date(&date))),
        }
    }
    if let Some(d) = dates(&data, ".json").and_then(|v| v.into_iter().next()) {
        hub.personal = std::fs::read_to_string(data.join(format!("{d}.json"))).ok().and_then(|s| parse_personal(&s));
        if hub.personal.is_none() {
            hub.warnings.push("Não foi possível ler a atividade pessoal".into());
        }
    }
    if let Ok(s) = std::fs::read_to_string(data.join("check.json")) {
        hub.health = serde_json::from_str(&s).ok();
        if hub.health.is_none() {
            hub.warnings.push("Não foi possível ler a verificação do vault".into());
        }
    }
    hub.run = std::fs::read(data.join("log.txt")).ok().and_then(|b| last_run(&String::from_utf8_lossy(&b)));
    Ok(hub)
}

fn is_date(s: &str) -> bool {
    s.len() == 10 && s.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
}

/// `AAAA-MM-DD` -> `DD/MM/AAAA`.
pub fn br_date(iso: &str) -> String {
    let mut p: Vec<&str> = iso.split('-').collect();
    p.reverse();
    p.join("/")
}

/// The daily section of a note; None when the note has none.
pub fn parse_day(date: &str, note: &str) -> Option<Day> {
    let mut it = note.lines().skip_while(|l| l.trim_end() != SECTION);
    it.next()?;
    let lines = it.take_while(|l| !l.starts_with("## ")).filter_map(parse_line).collect();
    Some(Day { date: date.to_owned(), lines })
}

fn parse_line(raw: &str) -> Option<Line> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let (kind, rest) = if let Some(r) = s.strip_prefix("### ") {
        (Kind::Heading, r)
    } else if let Some(r) = s.strip_prefix("> ") {
        (Kind::Quote, r)
    } else if let Some(r) = s.strip_prefix("- [ ] ") {
        (Kind::Task { done: false }, r)
    } else if let Some(r) = s.strip_prefix("- [x] ").or_else(|| s.strip_prefix("- [X] ")) {
        (Kind::Task { done: true }, r)
    } else if let Some(r) = s.strip_prefix("- ") {
        (Kind::Bullet, r)
    } else {
        // Whole-line italics (`_Período: …_`).
        (Kind::Text, s.strip_prefix('_').and_then(|r| r.strip_suffix('_')).unwrap_or(s))
    };
    Some(Line { kind, spans: parse_spans(rest) })
}

/// Bold, `[label](url)` and `[[note|label]]`; anything malformed stays as plain text.
pub fn parse_spans(s: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut bold = false;
    let mut rest = s;
    let flush = |text: &mut String, bold: bool, out: &mut Vec<Span>| {
        if !text.is_empty() {
            out.push(Span::Text { text: std::mem::take(text), bold });
        }
    };
    while let Some(c) = rest.chars().next() {
        if let Some(r) = rest.strip_prefix("**")
            && (bold || r.contains("**"))
        {
            flush(&mut text, bold, &mut out);
            bold = !bold;
            rest = r;
            continue;
        }
        if let Some((inner, r)) = rest.strip_prefix("[[").and_then(|r| r.split_once("]]")) {
            flush(&mut text, bold, &mut out);
            let (target, label) = inner.split_once('|').unwrap_or((inner, inner));
            out.push(Span::Note { label: label.to_owned(), target: target.to_owned() });
            rest = r;
            continue;
        }
        if let Some((label, r)) = rest.strip_prefix('[').and_then(|r| r.split_once("]("))
            && !label.contains(['[', ']'])
            && let Some((url, r)) = r.split_once(')')
        {
            flush(&mut text, bold, &mut out);
            out.push(Span::Url { label: label.to_owned(), url: url.to_owned() });
            rest = r;
            continue;
        }
        if c != '`' {
            text.push(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    flush(&mut text, bold, &mut out);
    out
}

pub fn parse_personal(json: &str) -> Option<Personal> {
    #[derive(Deserialize)]
    struct Side {
        commits: Vec<Commit>,
        prs: Vec<Pr>,
        revisoes: Vec<Pr>,
    }
    #[derive(Deserialize)]
    struct File {
        inicio: String,
        fim: String,
        pessoal: Side,
    }
    let f: File = serde_json::from_str(json).ok()?;
    let mut p = Personal { from: f.inicio, to: f.fim, repos: BTreeMap::new() };
    // The file is oldest first; the screen shows the newest first.
    for c in f.pessoal.commits.into_iter().rev() {
        p.repos.entry(c.repo.clone()).or_default().commits.push(c);
    }
    for x in f.pessoal.prs {
        p.repos.entry(x.repo.clone()).or_default().prs.push(x);
    }
    for x in f.pessoal.revisoes {
        p.repos.entry(x.repo.clone()).or_default().reviews.push(x);
    }
    Some(p)
}

/// Last entry of the log (`AAAA-MM-DD HH:MM:SS [dia] texto`); tracebacks are skipped.
pub fn last_run(log: &str) -> Option<Run> {
    log.lines().rev().find_map(|l| {
        let (at, rest) = l.split_at_checked(19)?;
        let text = rest.strip_prefix(" [")?.split_once("] ")?.1;
        is_date(at.get(..10)?).then(|| Run {
            at: at.get(..16).unwrap_or(at).to_owned(),
            text: text.to_owned(),
            failed: text.starts_with("ERRO"),
        })
    })
}

/// Local calendar day of `now`: (`AAAA-MM-DD`, weekday with 0 = Sunday, minute of the day).
/// `local` is `dd/mm HH:MM` at `now` (platform::local_datetime).
pub fn local_day(now: i64, local: &str) -> Option<(String, u32, u32)> {
    let (dm, hm) = local.split_once(' ')?;
    let (d, m) = dm.split_once('/')?;
    let (d, m): (u32, u32) = (d.parse().ok()?, m.parse().ok()?);
    let (h, min) = hm.split_once(':')?;
    let minute = h.parse::<u32>().ok()? * 60 + min.parse::<u32>().ok()?;
    let utc = now.div_euclid(86_400);
    // The local day is the UTC one or a neighbour.
    (utc - 1..=utc + 1).find_map(|z| {
        let (y, zm, zd) = crate::platform::civil_from_days(z);
        ((zm, zd) == (m, d)).then(|| (format!("{y:04}-{m:02}-{d:02}"), (z + 4).rem_euclid(7) as u32, minute))
    })
}

/// Today's daily should exist by now and does not (D1, CA2).
pub fn missing_today(days: &[Day], (today, weekday, minute): &(String, u32, u32)) -> bool {
    (1..=5).contains(weekday) && *minute >= DUE_MINUTE && !days.iter().any(|d| d.date == *today)
}

/// Deep link to a note; Obsidian resolves the name like a wikilink.
pub fn note_url(vault: &str, target: &str) -> String {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect::<String>()
    };
    format!("obsidian://open?vault={}&file={}", enc(vault), enc(target))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "---\ntype: daily\n---\n\n# Daily\n\n## Ontem na TEN\n\n_Período: 18/12 a 20/12/2026_\n\n> **Em uma frase:** Você destravou a [[Portal]].\n\n### No código\n- Você revisou [portal#217](https://github.com/o/r/pull/217) (aberto) — [[Regulatorio|Reg]].\n\n### Pendências\n- [ ] um\n- [x] dois\n- [ ] três\n- [ ] quatro\n\n## Anotações\n- [ ] fora da seção\n";

    fn day(date: &str) -> Day {
        Day { date: date.into(), lines: vec![] }
    }

    #[test]
    fn section_sentence_and_pending() {
        for note in [NOTE.to_owned(), NOTE.replace('\n', "\r\n")] {
            let d = parse_day("2026-12-21", &note).unwrap();
            assert_eq!(d.pending(), 3);
            assert_eq!(d.sentence(), "Você destravou a Portal.");
            assert_eq!(d.lines[0].spans, [Span::Text { text: "Período: 18/12 a 20/12/2026".into(), bold: false }]);
            assert_eq!(d.lines[2].kind, Kind::Heading);
        }
        assert_eq!(parse_day("2026-12-21", "# D\n\n## Anotações\n"), None);
        let empty = parse_day("d", "## Ontem na TEN\n\n_Período: x_\n\n_Sem atividade registrada._\n").unwrap();
        assert_eq!(empty.sentence(), "Sem atividade registrada.");
    }

    #[test]
    fn spans_links_and_malformed() {
        let t = |s: &str, bold| Span::Text { text: s.into(), bold };
        assert_eq!(
            parse_spans("a **b** [x#1](https://g/1) [[N|n]]é"),
            [
                t("a ", false),
                t("b", true),
                t(" ", false),
                Span::Url { label: "x#1".into(), url: "https://g/1".into() },
                t(" ", false),
                Span::Note { label: "n".into(), target: "N".into() },
                t("é", false),
            ]
        );
        for s in ["[x", "[[x", "[x](y", "2 ** 3", "[a] [b"] {
            assert_eq!(parse_spans(s), [t(s, false)], "{s}");
        }
    }

    #[test]
    fn missing_daily_rule() {
        let at = |w, m| ("2026-12-22".to_owned(), w, m);
        let old = [day("2026-12-21")];
        assert!(missing_today(&old, &at(2, 9 * 60)));
        assert!(!missing_today(&old, &at(2, 8 * 60)));
        assert!(!missing_today(&old, &at(0, 9 * 60)));
        assert!(!missing_today(&[day("2026-12-22")], &at(2, 9 * 60)));
    }

    #[test]
    fn local_day_crosses_utc_and_year() {
        // 2027-01-01 01:30 UTC = 2026-12-31 22:30 in UTC-3, a Thursday.
        let now = 1_798_767_000;
        assert_eq!(local_day(now, "31/12 22:30"), Some(("2026-12-31".into(), 4, 22 * 60 + 30)));
        assert_eq!(local_day(now, "01/01 01:30"), Some(("2027-01-01".into(), 5, 90)));
        assert_eq!(local_day(now, "15/06 01:30"), None);
    }

    #[test]
    fn personal_only_and_log() {
        let json = r#"{"inicio":"2026-12-18","fim":"2026-12-20","erros":[],
            "ten":{"commits":[{"repo":"T/portal","quando":"x","assunto":"da TEN"}]},
            "pessoal":{"commits":[{"repo":"P/a","sha":"1","quando":"2026-12-18 10:00","assunto":"velho"},{"repo":"P/a","sha":"2","quando":"2026-12-19 10:00","assunto":"novo"}],
            "prs":[{"repo":"P/b","numero":3,"titulo":"t","url":"u","estado":"MERGED"}],"revisoes":[]}}"#;
        let p = parse_personal(json).unwrap();
        assert_eq!(p.repos.keys().collect::<Vec<_>>(), ["P/a", "P/b"]);
        assert_eq!(p.repos["P/a"].commits[0].assunto, "novo");
        assert_eq!(p.repos["P/b"].prs[0].state(), "mesclado");
        assert_eq!(parse_personal("{"), None);

        let log = "2026-12-21 08:00:01 [2026-12-21] gravada\n2026-12-22 08:00:01 [2026-12-22] ERRO gh falhou\nTraceback (most recent call last):\n  File \"é muito longo mesmo\"\n";
        assert_eq!(last_run(log), Some(Run { at: "2026-12-22 08:00".into(), text: "ERRO gh falhou".into(), failed: true }));
        assert_eq!(last_run(""), None);
    }

    #[test]
    fn load_skips_days_without_section() {
        let dir = std::env::temp_dir().join(format!("prism-hub-{}", std::process::id()));
        assert!(load(&dir).is_err());
        let daily = dir.join("00-Hub").join("Daily");
        std::fs::create_dir_all(&daily).unwrap();
        for (n, s) in [("2026-12-18", NOTE), ("2026-12-19", "# sem seção"), ("2026-12-21", NOTE), ("2026-11-12-daily-x", NOTE)] {
            std::fs::write(daily.join(format!("{n}.md")), s).unwrap();
        }
        let h = load(&dir).unwrap();
        assert_eq!(h.days.iter().map(|d| d.date.as_str()).collect::<Vec<_>>(), ["2026-12-21", "2026-12-18"]);
        assert!(h.personal.is_none() && h.health.is_none() && h.warnings.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn obsidian_link_is_encoded() {
        assert_eq!(note_url("Developer-Brain", "05-Projects/A & é"), "obsidian://open?vault=Developer-Brain&file=05-Projects%2FA%20%26%20%C3%A9");
    }
}
