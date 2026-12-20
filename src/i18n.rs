//! Languages. Every text is written in English in the code and translated in
//! `lang/<code>/LC_MESSAGES/ferry.po`, the same file for the window's texts
//! (`@tr` in ui/app.slint, handled by Slint) and for these. A new language is
//! one new file: build.rs bundles every folder it finds in `lang`.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::{OnceLock, RwLock};

// LANGS: &[(code, the .po)]
include!(concat!(env!("OUT_DIR"), "/langs.rs"));

/// (context, English) -> translation.
type Texts = HashMap<(String, String), String>;

static CURRENT: RwLock<Option<(&'static str, &'static Texts)>> = RwLock::new(None);

/// A text in the language in use; in English if it isn't translated.
pub fn tr(en: &str) -> String {
    trc("", en)
}

/// The same for a text that means something else elsewhere: `ctx` is its
/// msgctxt in the .po.
pub fn trc(ctx: &str, en: &str) -> String {
    let cur = CURRENT.read().ok().and_then(|c| *c);
    cur.and_then(|(_, t)| t.get(&(ctx.to_string(), en.to_string())).cloned()).unwrap_or_else(|| en.to_string())
}

/// A text with values: each `{}` takes the next one.
pub fn trf(en: &str, values: &[&dyn Display]) -> String {
    fill(&tr(en), values)
}

/// Marks a text that is translated later with `tr`.
pub const fn mark(en: &'static str) -> &'static str {
    en
}

fn fill(text: &str, values: &[&dyn Display]) -> String {
    let mut out = String::new();
    let mut rest = text;
    for v in values {
        let Some((a, b)) = rest.split_once("{}") else { break };
        out.push_str(a);
        out.push_str(&v.to_string());
        rest = b;
    }
    out + rest
}

/// The language in use ("en", "es"…).
pub fn code() -> &'static str {
    CURRENT.read().ok().and_then(|c| c.map(|c| c.0)).unwrap_or("en")
}

/// Names for Settings, in their own language: English and those in `lang`.
pub fn languages() -> Vec<(&'static str, String)> {
    let mut v = vec![("en", "English".to_string())];
    v.extend(LANGS.iter().map(|(code, po)| (*code, header(po, "X-Language-Name").unwrap_or_else(|| code.to_string()))));
    v
}

/// The language saved in settings.json: a code, or the number older
/// versions kept (1 English, 2 Spanish). Empty = the same as Windows.
pub fn saved(v: Option<&serde_json::Value>) -> String {
    match v {
        Some(v) if v.as_i64() == Some(1) => "en".into(),
        Some(v) if v.as_i64() == Some(2) => "es".into(),
        Some(v) => v.as_str().unwrap_or("").to_string(),
        None => String::new(),
    }
}

/// Switches every text to this language ("" = the same as Windows).
pub fn set(choice: &str) {
    let want = if choice.is_empty() { sys_locale::get_locale().unwrap_or_default() } else { choice.to_string() };
    let found = pick(&want);
    if let Ok(mut c) = CURRENT.write() {
        *c = found.map(|i| (LANGS[i].0, texts(i)));
    }
    let _ = slint::select_bundled_translation(found.map_or("en", |i| LANGS[i].0));
}

/// The bundled language for a locale: "pt-BR" takes pt_BR, or else pt.
fn pick(locale: &str) -> Option<usize> {
    let l = locale.replace('-', "_").to_lowercase();
    let short = l.split('_').next().unwrap_or("");
    LANGS.iter().position(|x| x.0.to_lowercase() == l).or_else(|| LANGS.iter().position(|x| x.0.to_lowercase() == short))
}

fn texts(i: usize) -> &'static Texts {
    static ALL: OnceLock<Vec<OnceLock<Texts>>> = OnceLock::new();
    ALL.get_or_init(|| LANGS.iter().map(|_| OnceLock::new()).collect())[i].get_or_init(|| parse(LANGS[i].1))
}

fn header(po: &str, name: &str) -> Option<String> {
    let h = parse_all(po).remove(&(String::new(), String::new()))?;
    h.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(':').map(|v| v.trim().to_string())).filter(|v| !v.is_empty())
}

fn parse(po: &str) -> Texts {
    let mut t = parse_all(po);
    t.retain(|k, v| !k.1.is_empty() && !v.is_empty());
    t
}

/// The entries of a .po: msgctxt, msgid and msgstr, over several lines too.
/// Those marked "fuzzy" (not checked yet) are left out, as gettext does.
fn parse_all(po: &str) -> Texts {
    let mut out = Texts::new();
    // ctx, id, str; and which of them is being read.
    let (mut e, mut at, mut fuzzy) = (<[Option<String>; 3]>::default(), 0, false);
    let mut next_fuzzy = false;
    let mut add = |e: &mut [Option<String>; 3], fuzzy: bool| {
        if let [ctx, Some(id), Some(s)] = std::mem::take(e) {
            if !fuzzy {
                out.insert((ctx.unwrap_or_default(), id), s);
            }
        }
    };
    for line in po.lines().map(str::trim) {
        if let Some(flags) = line.strip_prefix("#,") {
            next_fuzzy = flags.contains("fuzzy");
            continue;
        }
        let (key, text) = match line.split_once('"') {
            Some((k, t)) if !line.starts_with('#') => (k.trim(), t.strip_suffix('"').unwrap_or(t)),
            _ => continue,
        };
        match key {
            "msgctxt" | "msgid" => {
                // A new entry starts.
                if e[2].is_some() {
                    add(&mut e, fuzzy);
                }
                if key == "msgctxt" || e[0].is_none() {
                    fuzzy = std::mem::take(&mut next_fuzzy);
                }
                at = if key == "msgid" { 1 } else { 0 };
                e[at] = Some(String::new());
            }
            "msgstr" => {
                at = 2;
                e[at] = Some(String::new());
            }
            "" => {}
            _ => continue,
        }
        if let Some(s) = e[at].as_mut() {
            s.push_str(&unescape(text));
        }
    }
    add(&mut e, fuzzy);
    out
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(x) => out.push(x),
                None => {}
            },
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The texts of a source file: what follows `name("` up to its quote,
    /// and the ones after it, with `sep` in between (the context, if any).
    fn calls(src: &str, name: &str, sep: &str) -> Vec<Vec<String>> {
        let mut out = vec![];
        for (i, _) in src.match_indices(name) {
            if src[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let mut rest = src[i + name.len()..].trim_start();
            let mut args = vec![];
            while let Some(t) = rest.strip_prefix('"') {
                let mut end = 0;
                let b = t.as_bytes();
                while b[end] != b'"' {
                    end += if b[end] == b'\\' { 2 } else { 1 };
                }
                args.push(unescape(&t[..end]));
                rest = t[end + 1..].trim_start();
                match rest.strip_prefix(sep) {
                    Some(r) => rest = r.trim_start(),
                    None => break,
                }
            }
            if !args.is_empty() {
                out.push(args);
            }
        }
        out
    }

    /// Every text of Ferry: (context, English).
    fn all() -> Vec<(String, String)> {
        let mut v = vec![];
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for f in std::fs::read_dir(dir.join("src")).unwrap().flatten() {
            if f.path().extension().is_none_or(|e| e != "rs") || f.file_name() == "i18n.rs" {
                continue;
            }
            let src = std::fs::read_to_string(f.path()).unwrap();
            for n in ["tr(", "trf(", "mark("] {
                v.extend(calls(&src, n, ",").into_iter().map(|a| (String::new(), a[0].clone())));
            }
            v.extend(calls(&src, "trc(", ",").into_iter().filter(|a| a.len() > 1).map(|a| (a[0].clone(), a[1].clone())));
        }
        let ui = std::fs::read_to_string(dir.join("ui/app.slint")).unwrap();
        for a in calls(&ui, "@tr(", "=>") {
            v.push(if a.len() > 1 { (a[0].clone(), a[1].clone()) } else { (String::new(), a[0].clone()) });
        }
        v.sort();
        v.dedup();
        v
    }

    /// Spanish is kept complete. Any language may lack texts (they show in
    /// English), but what it has must keep its {} and be texts of Ferry.
    #[test]
    fn translations() {
        let all = all();
        assert!(all.len() > 400, "{}", all.len());
        for (code, po) in LANGS {
            let t = parse(po);
            let missing: Vec<_> = all.iter().filter(|k| !t.contains_key(*k)).collect();
            println!("{code}: {} of {} texts", all.len() - missing.len(), all.len());
            if *code == "es" {
                assert!(missing.is_empty(), "es: not translated: {missing:#?}");
            }
            for (k, v) in &t {
                assert_eq!(k.1.matches("{}").count(), v.matches("{}").count(), "{code}: {}", k.1);
            }
        }
    }

    /// Run with FERRY_POT=1 to write lang/ferry.pot, the empty file to
    /// translate from. Otherwise checks that it's up to date.
    #[test]
    fn template() {
        let mut pot = String::from("msgid \"\"\nmsgstr \"\"\n\"Project-Id-Version: Ferry\\n\"\n\"Language: \\n\"\n\"X-Language-Name: \\n\"\n\"MIME-Version: 1.0\\n\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"Content-Transfer-Encoding: 8bit\\n\"\n");
        let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
        for (ctx, id) in all() {
            pot.push('\n');
            if !ctx.is_empty() {
                pot.push_str(&format!("msgctxt \"{}\"\n", q(&ctx)));
            }
            pot.push_str(&format!("msgid \"{}\"\nmsgstr \"\"\n", q(&id)));
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("lang/ferry.pot");
        if std::env::var("FERRY_POT").is_ok() {
            std::fs::write(&path, &pot).unwrap();
        }
        let now = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
        assert!(now == pot, "lang/ferry.pot is out of date: run FERRY_POT=1 cargo test template");
    }

    #[test]
    fn po_files() {
        let t = parse_all("msgid \"\"\nmsgstr \"\"\n\"X-Language-Name: Português\\n\"\n\nmsgid \"A\"\nmsgstr \"B\"\n\n#, fuzzy\nmsgid \"C\"\nmsgstr \"D\"\n\nmsgctxt \"one\"\nmsgid \"A\"\nmsgstr \"\"\n\"say \\\"x\\\"\"\n\" y\"\n");
        let g = |c: &str, i: &str| t.get(&(c.to_string(), i.to_string())).map(String::as_str);
        assert_eq!(g("", "A"), Some("B"));
        assert_eq!(g("", "C"), None);
        assert_eq!(g("one", "A"), Some("say \"x\" y"));
        assert_eq!(header("msgid \"\"\nmsgstr \"\"\n\"X-Language-Name: Português\\n\"\n", "X-Language-Name").as_deref(), Some("Português"));
        assert_eq!(fill("{} of {}", &[&1, &"{}"]), "1 of {}");
        assert_eq!(pick("es-MX").map(|i| LANGS[i].0), Some("es"));
        assert_eq!(pick("zz"), None);
        assert_eq!(saved(Some(&serde_json::json!(2))), "es");
        assert_eq!(saved(Some(&serde_json::json!("pt_BR"))), "pt_BR");
        assert_eq!(saved(Some(&serde_json::json!(0))), "");
    }
}
