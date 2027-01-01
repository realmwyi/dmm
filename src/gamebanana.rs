//! GameBanana's web API: addresses to ask and how to read the answers.
use crate::model::Source;
use serde_json::Value;

pub const GAME_ID: u64 = 20_948;
pub const PAGE: u32 = 20;
pub const API: &str = "https://gamebanana.com/apiv11";

fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    Popular,
    Newest,
    Updated,
}

impl Sort {
    pub fn label(self) -> &'static str {
        match self {
            Sort::Popular => "Popular",
            Sort::Newest => "Newest",
            Sort::Updated => "Updated",
        }
    }
}

pub fn list_url(api: &str, kind: &str, page: u32, query: &str, category: Option<u64>, sort: Sort) -> String {
    let mut u = format!("{api}/{kind}/Index?_nPerpage={PAGE}&_nPage={page}&_aFilters%5BGeneric_Game%5D={GAME_ID}");
    if let Some(c) = category {
        u.push_str(&format!("&_aFilters%5BGeneric_Category%5D={c}"));
    }
    let q = query.trim();
    if !q.is_empty() {
        u.push_str(&format!("&_aFilters%5BGeneric_Name%5D=contains%2C{}", encode(q)));
    }
    u.push_str(match sort {
        Sort::Popular => "&_sSort=Generic_MostDownloaded",
        Sort::Newest => "&_sSort=Generic_Newest",
        Sort::Updated => "&_sSort=Generic_LatestModified",
    });
    u
}

pub fn categories_url(api: &str, parent: Option<u64>) -> String {
    let scope = match parent {
        Some(id) => format!("_idCategoryRow={id}"),
        None => format!("_idGameRow={GAME_ID}"),
    };
    format!("{api}/Mod/Categories?{scope}&_sSort=a_to_z&_bShowEmpty=true")
}

pub fn profile_url(api: &str, kind: &str, id: u64) -> String {
    format!("{api}/{kind}/{id}/ProfilePage")
}

pub fn files_url(api: &str, kind: &str, id: u64) -> String {
    format!("{api}/{kind}/{id}/DownloadPage")
}

pub fn updates_url(api: &str, kind: &str, id: u64) -> String {
    format!("{api}/{kind}/{id}/Updates?_nPage=1&_nPerpage=5")
}

/// The only servers the app ever talks to.
pub fn trusted(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    host == "gamebanana.com" || (host.ends_with(".gamebanana.com") && !host.contains(['@', ':', '\\']))
}

/// The first lines of a description, as plain text.
pub fn blurb(html: &str) -> String {
    plain(html).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()
}

const DAY: u64 = 86_400;
/// Mods untouched this long may not fit the current game.
const OLD: u64 = 90 * DAY;

pub fn is_old(date: u64, now: u64) -> bool {
    date > 0 && now.saturating_sub(date) >= OLD
}

/// "3 months", for "Updated 3 months ago".
pub fn age(date: u64, now: u64) -> String {
    let days = now.saturating_sub(date) / DAY;
    let (n, unit) = match days {
        0 => return "less than a day".into(),
        1..=59 => (days, "day"),
        60..=729 => (days / 30, "month"),
        _ => (days / 365, "year"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

pub struct Note {
    pub title: String,
    pub text: String,
}

/// What the author wrote about each update since `since`, newest first.
pub fn parse_notes(v: &Value, since: u64) -> Vec<Note> {
    let list = v.get("_aRecords").and_then(Value::as_array).into_iter().flatten();
    list.filter(|r| num(r, "_tsDateAdded") > since)
        .map(|r| {
            let mut title = text(r, "_sName").to_string();
            let version = text(r, "_sVersion").trim_start_matches('#');
            if !version.is_empty() {
                title.push_str(&format!(" ({version})"));
            }
            let mut lines: Vec<String> = r.get("_aChangeLog").and_then(Value::as_array).into_iter().flatten().map(|c| plain(text(c, "text"))).filter(|t| !t.is_empty()).map(|t| format!("• {t}")).collect();
            let body = plain(text(r, "_sText"));
            if !body.is_empty() {
                lines.push(body);
            }
            Note { title, text: lines.join("\n") }
        })
        .collect()
}

pub fn posts_url(api: &str, kind: &str, id: u64, page: u32) -> String {
    format!("{api}/{kind}/{id}/Posts?_nPage={page}&_nPerpage=15")
}

pub fn page_url(kind: &str, id: u64) -> String {
    format!("https://gamebanana.com/{}s/{id}", kind.to_ascii_lowercase())
}

/// Reads "https://gamebanana.com/mods/123" style links.
pub fn parse_link(s: &str) -> Option<(&'static str, u64)> {
    let rest = s.trim().split_once("gamebanana.com/")?.1;
    let mut parts = rest.split(['/', '?', '#']);
    let kind = match parts.next()? {
        "mods" => "Mod",
        "sounds" => "Sound",
        _ => return None,
    };
    Some((kind, parts.next()?.parse().ok()?))
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn num(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub kind: String,
    pub id: u64,
    pub name: String,
    pub author: String,
    pub category: String,
    /// Top-level category, such as "Skins".
    pub root: String,
    pub downloads: u64,
    pub likes: u64,
    pub thumb: Option<String>,
    pub mature: bool,
    /// When it was last updated, or added if never.
    pub updated: u64,
    /// The author says not to use it any more.
    pub obsolete: bool,
}

fn thumb(v: &Value) -> Option<String> {
    let img = v.pointer("/_aPreviewMedia/_aImages/0")?;
    let base = text(img, "_sBaseUrl");
    let file = ["_sFile100", "_sFile220", "_sFile"].iter().map(|k| text(img, k)).find(|f| !f.is_empty())?;
    (base.starts_with("https://") || base.starts_with("http://127.0.0.1")).then(|| format!("{base}/{file}"))
}

fn item(v: &Value) -> Option<Item> {
    let kind = match text(v, "_sModelName") {
        "" => "Mod",
        k @ ("Mod" | "Sound") => k,
        _ => return None,
    };
    let category = v.pointer("/_aRootCategory/_sName").or_else(|| v.pointer("/_aCategory/_sName")).and_then(Value::as_str).unwrap_or("");
    Some(Item {
        kind: kind.to_string(),
        id: v.get("_idRow")?.as_u64()?,
        name: text(v, "_sName").to_string(),
        author: v.pointer("/_aSubmitter/_sName").and_then(Value::as_str).unwrap_or("").to_string(),
        category: category.to_string(),
        root: ["/_aRootCategory/_sName", "/_aSuperCategory/_sName", "/_aCategory/_sName"].iter().find_map(|p| v.pointer(p).and_then(Value::as_str)).unwrap_or("").to_string(),
        downloads: num(v, "_nDownloadCount"),
        likes: num(v, "_nLikeCount"),
        thumb: thumb(v),
        updated: num(v, "_tsDateUpdated").max(num(v, "_tsDateAdded")),
        obsolete: v.get("_bIsObsolete").and_then(Value::as_bool).unwrap_or(false),
        mature: v.get("_bHasContentRatings").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// (items, whether there are more pages)
pub fn parse_list(v: &Value) -> Result<(Vec<Item>, bool), String> {
    let records = v.get("_aRecords").and_then(Value::as_array).ok_or_else(|| api_error(v))?;
    let complete = v.pointer("/_aMetadata/_bIsComplete").and_then(Value::as_bool).unwrap_or(records.len() < PAGE as usize);
    Ok((records.iter().filter_map(item).collect(), !complete))
}

fn api_error(v: &Value) -> String {
    let m = [text(v, "_sErrorMessage"), text(v, "_sErrorCode")].into_iter().find(|s| !s.is_empty()).unwrap_or("unexpected answer");
    format!("GameBanana: {m}")
}

#[derive(Clone, Debug)]
pub struct Category {
    pub id: u64,
    pub name: String,
}

pub fn parse_categories(v: &Value) -> Vec<Category> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| Some(Category { id: c.get("_idRow")?.as_u64()?, name: text(c, "_sName").to_string() }))
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct File {
    pub id: u64,
    pub name: String,
    pub note: String,
    pub size: u64,
    pub date: u64,
    pub url: String,
    pub md5: String,
    /// GameBanana's virus scan found something.
    pub flagged: bool,
}

impl File {
    /// An archive this app won't open.
    pub fn is_rar(&self) -> bool {
        self.name.trim().to_ascii_lowercase().ends_with(".rar")
    }
}

fn files(v: &Value) -> Vec<File> {
    let list = v.get("_aFiles");
    // Sometimes an array, sometimes an object keyed by id.
    let values: Vec<&Value> = match list {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(Value::Object(o)) => o.values().collect(),
        _ => Vec::new(),
    };
    values
        .into_iter()
        .filter_map(|f| {
            Some(File {
                id: f.get("_idRow")?.as_u64()?,
                name: text(f, "_sFile").to_string(),
                note: text(f, "_sDescription").to_string(),
                size: num(f, "_nFilesize"),
                date: num(f, "_tsDateAdded"),
                url: text(f, "_sDownloadUrl").to_string(),
                md5: text(f, "_sMd5Checksum").to_ascii_lowercase(),
                flagged: !matches!(text(f, "_sAvResult"), "" | "clean"),
            })
        })
        .filter(|f| trusted(&f.url) || f.url.starts_with("http://127.0.0.1"))
        .collect()
}

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub item: Item,
    pub summary: String,
    pub body: String,
    pub files: Vec<File>,
}

pub fn parse_page(kind: &str, v: &Value) -> Result<Page, String> {
    let mut it = item(v).ok_or_else(|| api_error(v))?;
    it.kind = kind.to_string();
    // For heroes the specific category is the hero's name.
    if let Some(c) = v.pointer("/_aCategory/_sName").and_then(Value::as_str) {
        if crate::heroes::normalize(c).is_some() || it.category.is_empty() {
            it.category = c.to_string();
        }
    }
    Ok(Page { item: it, summary: text(v, "_sDescription").to_string(), body: plain(text(v, "_sText")), files: files(v) })
}

pub fn parse_files(v: &Value) -> Vec<File> {
    files(v)
}

pub fn parse_posts(v: &Value) -> Vec<(String, String)> {
    v.get("_aRecords")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|p| (p.pointer("/_aPoster/_sName").and_then(Value::as_str).unwrap_or("?").to_string(), plain(text(p, "_sText"))))
        .filter(|p| !p.1.is_empty())
        .collect()
}

/// HTML to readable plain text.
pub fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i].replace(['\r', '\n'], " "));
        let Some(j) = rest[i..].find('>') else {
            rest = &rest[i..];
            break;
        };
        let closing = rest[i + 1..i + j].starts_with('/');
        let tag = rest[i + 1..i + j].trim_start_matches('/').split([' ', '/']).next().unwrap_or("").to_ascii_lowercase();
        match tag.as_str() {
            "br" | "p" | "div" | "ul" | "ol" | "h1" | "h2" | "h3" | "tr" => out.push('\n'),
            "li" if !closing => out.push_str("\n• "),
            _ => {}
        }
        rest = &rest[i + j + 1..];
    }
    out.push_str(&rest.replace(['\r', '\n'], " "));
    let out = out.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
    // Empty list items leave a bare bullet behind.
    let mut lines: Vec<&str> = out.lines().map(str::trim).filter(|l| *l != "•").collect();
    lines.dedup_by(|a, b| a.is_empty() && b.is_empty());
    lines.join("\n").trim().to_string()
}

pub enum Update {
    Current,
    Newer(File),
    /// More than one file could be the new version.
    Ask(Vec<File>),
}

pub fn pick_update(installed: &Source, files: &[File]) -> Update {
    let newer: Vec<&File> = files.iter().filter(|f| f.id != installed.file_id && f.date > installed.file_date).collect();
    if newer.is_empty() {
        return Update::Current;
    }
    let same: Vec<&&File> = newer.iter().filter(|f| f.name.eq_ignore_ascii_case(&installed.file_name)).collect();
    if same.len() == 1 {
        return Update::Newer((*same[0]).clone());
    }
    if files.len() == 1 {
        return Update::Newer(files[0].clone());
    }
    Update::Ask(newer.into_iter().cloned().collect())
}
