//! Suggestions for the address bar and the command palette.
//!
//! Pure functions over what the caller passes in. The first address bar suggestion is
//! always what Enter does: `omnibox(q)[0].target` equals
//! `resolve_with(inline_completion(q).unwrap_or(q))`. Everything else is only ever offered.
use crate::omnibox::{self, Intent};
use crate::settings::{now_secs, Settings};
use serde::Serialize;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind { Tab, Action, Bookmark, History, Search, Url, Closed }

#[derive(Serialize, Clone, PartialEq, Eq, Debug)]
pub struct Item {
    pub kind: Kind,
    /// Text from websites: show it with textContent only.
    pub title: String,
    pub sub: String,
    /// An address, a tab id or an action id, depending on `kind`.
    pub target: String,
    /// Always empty here; the caller fills in icons it has.
    pub favicon: String,
}

pub struct TabRef<'a> {
    pub id: u64,
    pub title: &'a str,
    pub url: &'a str,
    /// Name of the tab's space, or empty when there is only one.
    pub space: &'a str,
}

pub struct Context<'a> {
    pub tabs: &'a [TabRef<'a>],
    pub settings: &'a Settings,
    /// (action id, label, shortcut)
    pub actions: &'a [(&'static str, &'static str, String)],
    /// (title, address) of recently closed tabs, newest first.
    pub closed: &'a [(String, String)],
}

/// Shown for an empty palette, in this order.
const COMMON_ACTIONS: &[&str] = &[
    "new_tab", "reopen", "history", "bookmarks", "downloads", "settings", "find", "private", "split", "new_space",
    "clear_data",
];

// How good a match is, before how often and how recently the page was used.
const HOST_START: f32 = 200.0;
const HOST_LABEL: f32 = 90.0;
const TITLE_WORD: f32 = 40.0;
const PATH_WORD: f32 = 25.0;
const HOST_INSIDE: f32 = 20.0;
const TITLE_INSIDE: f32 = 12.0;
const PATH_INSIDE: f32 = 6.0;

/// Weight of an open tab, comparable to `Page::use_weight`.
const TAB_WEIGHT: f32 = 4.0;

/// Address bar suggestions for typed text. The first one is what Enter does when the
/// completion from `inline_completion` is shown in the address bar.
pub fn omnibox(ctx: &Context, query: &str, limit: usize) -> Vec<Item> {
    let pages = pages(ctx.settings);
    let completion = complete(ctx.settings, &pages, query);
    omnibox_items(ctx, &pages, query, completion.as_deref(), limit)
}

/// The same without completion: use it when the last edit deleted text, so that the
/// removed completion does not come back and Enter does exactly what is written.
pub fn omnibox_typed(ctx: &Context, query: &str, limit: usize) -> Vec<Item> {
    omnibox_items(ctx, &pages(ctx.settings), query, None, limit)
}

/// The typed text continued to a site or page used before ("git" -> "github.com").
/// Always starts with exactly what was typed.
pub fn inline_completion(ctx: &Context, query: &str) -> Option<String> {
    complete(ctx.settings, &pages(ctx.settings), query)
}

fn omnibox_items(ctx: &Context, pages: &[Page], query: &str, completion: Option<&str>, limit: usize) -> Vec<Item> {
    let typed = query.trim();
    if typed.is_empty() || limit == 0 {
        return vec![];
    }
    let mut seen = HashSet::new();
    let mut items = vec![];
    let enter = omnibox::intent(completion.unwrap_or(typed), ctx.settings);
    let opens_page = matches!(enter, Intent::Url(_));
    match enter {
        Intent::Url(url) => {
            let title = pages.iter().find(|page| page.key == key(&url)).map_or("", |page| page.title);
            seen.insert(key(&url).to_string());
            items.push(page_item(Kind::Url, title, &url, &url));
        }
        Intent::Search { query, engine, url } => {
            seen.insert(key(&url).to_string());
            items.push(search_item(&query, &engine, url));
        }
    }
    if !ctx.settings.search_suggestions {
        return items;
    }

    // Enter opens a page, so searching for the text must stay within reach.
    let search = opens_page.then(|| {
        let url = omnibox::fill_template(&ctx.settings.search_template, typed);
        search_item(typed, omnibox::engine_name(ctx.settings), url)
    });
    let mut room = limit - 1 - usize::from(search.is_some() && limit > 1);
    let mut rest = vec![];

    // Where this search led last time. Offered right below, never opened by itself.
    if let Some(redirect) = ctx.settings.search_redirects.get(&typed.to_lowercase()) {
        if room > 0 && redirect.uses >= 1 && seen.insert(key(&redirect.url).to_string()) {
            let title = pages.iter().find(|page| page.key == key(&redirect.url)).map_or("", |page| page.title);
            let mut item = page_item(Kind::History, title, &redirect.url, &redirect.url);
            item.sub = format!("Opened last time \u{b7} {}", item.sub);
            rest.push(item);
            room -= 1;
        }
    }

    let action = best_action(ctx, typed);
    let words = words(typed);
    let ranked = rank(ctx, pages, &words, 1.0);
    let mut tabs = 0;
    // An open tab stands for its page, except for the first suggestion, which stays as it is.
    let room_for_pages = room.saturating_sub(usize::from(action.is_some()));
    let mut taken = 0;
    for found in ranked {
        if taken == room_for_pages {
            break;
        }
        if found.item_kind() == Kind::Tab {
            if tabs == 3 {
                continue;
            }
            tabs += 1;
            seen.insert(found.key().to_string());
        } else if !seen.insert(found.key().to_string()) {
            continue;
        }
        rest.push(found.item());
        taken += 1;
    }
    if room > 0 {
        rest.extend(action);
    }

    match search {
        // The user typed only a part of the address: a search may well be what they want.
        Some(search) if completion.is_some() && limit > 1 => {
            items.push(search);
            items.extend(rest);
        }
        Some(search) if limit > 1 => {
            items.extend(rest);
            items.push(search);
        }
        _ => items.extend(rest),
    }
    items
}

/// Everything in one list: open tabs, commands, bookmarks and history. A leading ">" shows
/// commands only. Something to open or search for is always included for non-empty text.
pub fn palette(ctx: &Context, query: &str, limit: usize) -> Vec<Item> {
    let typed = query.trim();
    if typed.is_empty() {
        let common: Vec<Item> = COMMON_ACTIONS
            .iter()
            .filter_map(|id| ctx.actions.iter().find(|action| action.0 == *id))
            .map(action_item)
            .collect();
        // Many open tabs must not hide the commands completely.
        let reserved = common.len().min(limit / 3);
        let mut items: Vec<Item> = ctx.tabs.iter().take(limit - reserved).map(tab_item).collect();
        items.extend(common);
        items.truncate(limit);
        return items;
    }
    let (commands_only, typed) = match typed.strip_prefix('>') {
        Some(rest) => (true, rest.trim()),
        None => (false, typed),
    };
    let lower = typed.to_lowercase();
    let mut scored: Vec<(f32, Item)> = ctx
        .actions
        .iter()
        .filter_map(|action| Some((label_score(&lower, action.1)? * 5.0, action_item(action))))
        .collect();
    if commands_only {
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        return scored.into_iter().take(limit).map(|(_, item)| item).collect();
    }

    let pages = pages(ctx.settings);
    let mut seen = HashSet::new();
    let mut found_tabs = HashSet::new();
    for found in rank(ctx, &pages, &words(typed), 0.8) {
        if found.item_kind() == Kind::Tab {
            seen.insert(found.key().to_string());
            let item = found.item();
            found_tabs.insert(item.target.clone());
            scored.push((found.score * 1.5, item));
        } else if seen.insert(found.key().to_string()) {
            scored.push((found.score, found.item()));
        }
        // More can't be shown, and the ranking is already sorted.
        if seen.len() > limit * 2 {
            break;
        }
    }
    // Tab titles also match loosely ("gmi" finds "Gmail - Inbox").
    for tab in ctx.tabs {
        let item = tab_item(tab);
        if !found_tabs.contains(&item.target) {
            if let Some(score) = label_score(&lower, tab.title) {
                scored.push((score * 3.0, item));
            }
        }
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));

    let (url, item) = match omnibox::intent(typed, ctx.settings) {
        Intent::Url(url) => (true, page_item(Kind::Url, "", &url, &url)),
        Intent::Search { query, engine, url } => (false, search_item(&query, &engine, url)),
    };
    let mut items: Vec<Item> = scored.into_iter().take(limit.saturating_sub(1)).map(|(_, item)| item).collect();
    if limit > 0 {
        // A complete address is most likely meant to be opened.
        items.insert(if url { 0 } else { items.len() }, item);
    }
    items
}

// ---- pages from history and bookmarks ----

/// One page, with all its visits and its bookmark combined.
struct Page<'a> {
    title: &'a str,
    url: &'a str,
    /// See `key`.
    key: &'a str,
    visits: u32,
    /// 10 (long ago) to 100 (today).
    recency: f32,
    bookmarked: bool,
    /// A results page of the default search engine.
    is_search: bool,
}

impl Page<'_> {
    /// Grows slowly, so that a good match beats a popular page. About 1.4 to 8.
    fn use_weight(&self) -> f32 {
        let used = 1.0 + (1.0 + self.visits as f32 * self.recency / 20.0).ln();
        let used = if self.bookmarked { used + 1.5 } else { used };
        if self.is_search { used * 0.3 } else { used }
    }

    fn host(&self) -> &str {
        host_of(self.key)
    }
}

/// An address without what rarely matters: scheme, "www.", a final slash and a plain
/// fragment. Two addresses with the same key count as the same page.
fn key(url: &str) -> &str {
    let rest = strip_start(url);
    let rest = match rest.find('#') {
        // "#/" and "#!" are pages of web apps.
        Some(at) if !rest[at + 1..].starts_with(['/', '!']) => &rest[..at],
        _ => rest,
    };
    rest.strip_suffix('/').unwrap_or(rest)
}

fn strip_start(url: &str) -> &str {
    let rest = ["https://", "http://"].iter().find_map(|scheme| strip_prefix_ignore_case(url, scheme)).unwrap_or(url);
    strip_prefix_ignore_case(rest, "www.").unwrap_or(rest)
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let start = text.get(..prefix.len())?;
    start.eq_ignore_ascii_case(prefix).then(|| &text[prefix.len()..])
}

fn host_of(key: &str) -> &str {
    &key[..key.find(['/', '?', '#']).unwrap_or(key.len())]
}

fn is_website(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn pages(settings: &Settings) -> Vec<Page<'_>> {
    let now = now_secs();
    let search_start = settings.search_template.split("{}").next().map(key).unwrap_or_default();
    let mut index: HashMap<&str, usize> = HashMap::with_capacity(settings.history.len() + settings.bookmarks.len());
    let mut pages: Vec<Page> = Vec::with_capacity(index.capacity());
    // Newest first, so the page keeps its latest title and address.
    for item in settings.history.iter().rev().filter(|item| is_website(&item.url)) {
        let page = page_at(&mut index, &mut pages, &item.title, &item.url, search_start);
        page.visits = page.visits.saturating_add(item.visit_count());
        page.recency = page.recency.max(recency(now, item.ts));
        if page.title.is_empty() {
            page.title = &item.title;
        }
    }
    for bookmark in settings.bookmarks.iter().filter(|bookmark| is_website(&bookmark.url)) {
        let page = page_at(&mut index, &mut pages, &bookmark.title, &bookmark.url, search_start);
        page.bookmarked = true;
        // The name the user chose.
        if !bookmark.title.is_empty() {
            page.title = &bookmark.title;
        }
    }
    pages
}

fn page_at<'a, 'p>(
    index: &mut HashMap<&'a str, usize>,
    pages: &'p mut Vec<Page<'a>>,
    title: &'a str,
    url: &'a str,
    search_start: &str,
) -> &'p mut Page<'a> {
    let key = key(url);
    let at = *index.entry(key).or_insert(pages.len());
    if at == pages.len() {
        let is_search = !search_start.is_empty() && key.starts_with(search_start);
        pages.push(Page { title, url, key, visits: 0, recency: 10.0, bookmarked: false, is_search });
    }
    &mut pages[at]
}

fn recency(now: u64, ts: u64) -> f32 {
    match now.saturating_sub(ts) / 86_400 {
        0 => 100.0,
        1..=6 => 70.0,
        7..=29 => 50.0,
        30..=89 => 30.0,
        _ => 10.0,
    }
}

fn complete(settings: &Settings, pages: &[Page], query: &str) -> Option<String> {
    if !settings.search_suggestions || query.contains(char::is_whitespace) {
        return None;
    }
    let typed = strip_start(query);
    if typed.is_empty() {
        return None;
    }
    // Only pages that were really used: one accidental visit must not take over Enter.
    let known = |visits: u32, bookmarked: bool| visits >= 2 || bookmarked;
    let rest = if typed.contains(['/', '?', '#']) {
        let typed_host = host_of(typed);
        pages
            .iter()
            .filter(|page| known(page.visits, page.bookmarked) && !page.is_search && page.key.len() <= 200)
            .filter_map(|page| {
                let path = strip_prefix_ignore_case(page.key, typed_host)?;
                let rest = path.strip_prefix(&typed[typed_host.len()..])?;
                (!rest.is_empty()).then_some((page.use_weight(), rest))
            })
            // Among equals the shorter one, which is the more general page.
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.len().cmp(&a.1.len())))?
            .1
    } else {
        let mut hosts: HashMap<&str, (f32, u32, bool)> = HashMap::new();
        for page in pages.iter().filter(|page| strip_prefix_ignore_case(page.key, typed).is_some()) {
            let host = hosts.entry(page.host()).or_default();
            host.0 += page.use_weight();
            host.1 = host.1.saturating_add(page.visits);
            host.2 |= page.bookmarked;
        }
        let best = hosts
            .into_iter()
            .filter(|(host, (_, visits, bookmarked))| host.len() >= typed.len() && known(*visits, *bookmarked))
            .max_by(|a, b| a.1 .0.total_cmp(&b.1 .0).then_with(|| b.0.cmp(a.0)))?;
        &best.0[typed.len()..]
    };
    if rest.is_empty() {
        return None;
    }
    let completed = format!("{query}{rest}");
    // Enter must really open that page; a bare "nas" for example would be a search.
    match omnibox::intent(&completed, settings) {
        Intent::Url(url) if key(&url).eq_ignore_ascii_case(key(&completed)) => Some(completed),
        _ => None,
    }
}

// ---- matching ----

/// The lowercase words of a query; an address loses its scheme and "www.".
fn words(query: &str) -> Vec<String> {
    let lower = query.to_lowercase();
    lower.split_whitespace().map(|word| strip_start(word).to_string()).filter(|word| !word.is_empty()).collect()
}

struct Found<'a> {
    score: f32,
    source: Source<'a>,
}
enum Source<'a> {
    Tab(&'a TabRef<'a>),
    Page(&'a Page<'a>),
    Closed(&'a (String, String)),
}
impl Found<'_> {
    fn item_kind(&self) -> Kind {
        match self.source {
            Source::Tab(_) => Kind::Tab,
            Source::Page(page) if page.bookmarked => Kind::Bookmark,
            Source::Page(_) => Kind::History,
            Source::Closed(_) => Kind::Closed,
        }
    }
    fn key(&self) -> &str {
        match self.source {
            Source::Tab(tab) => key(tab.url),
            Source::Page(page) => page.key,
            Source::Closed((_, url)) => key(url),
        }
    }
    fn item(&self) -> Item {
        match self.source {
            Source::Tab(tab) => tab_item(tab),
            Source::Page(page) => page_item(self.item_kind(), page.title, page.url, page.url),
            Source::Closed((title, url)) => page_item(Kind::Closed, title, url, url),
        }
    }
}

/// All tabs and pages that contain every word, best first.
fn rank<'a>(ctx: &'a Context, pages: &'a [Page<'a>], words: &[String], page_factor: f32) -> Vec<Found<'a>> {
    let mut found = vec![];
    let mut matcher = Matcher::default();
    for tab in ctx.tabs {
        if let Some(score) = matcher.score(words, tab.title, key(tab.url)) {
            found.push(Found { score: score * TAB_WEIGHT, source: Source::Tab(tab) });
        }
    }
    for page in pages {
        if let Some(score) = matcher.score(words, page.title, page.key) {
            found.push(Found { score: score * page.use_weight() * page_factor, source: Source::Page(page) });
        }
    }
    for closed in ctx.closed {
        if let Some(score) = matcher.score(words, &closed.0, key(&closed.1)) {
            found.push(Found { score, source: Source::Closed(closed) });
        }
    }
    // Stable: newer pages come first among equals.
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    // A page that is open is only shown as its tab.
    let is_tab = |found: &Found| matches!(found.source, Source::Tab(_));
    let open: HashSet<String> = found
        .iter()
        .filter(|found| is_tab(found))
        .take(3)
        .map(|found| found.key().to_string())
        .collect();
    found.retain(|found| is_tab(found) || !open.contains(found.key()));
    found
}

/// Reuses its buffers, because it runs for thousands of pages per key press.
#[derive(Default)]
struct Matcher {
    title: String,
    key: String,
}

impl Matcher {
    fn score(&mut self, words: &[String], title: &str, key: &str) -> Option<f32> {
        if words.is_empty() {
            return None;
        }
        lowercase_into(&mut self.title, title);
        lowercase_into(&mut self.key, key);
        let (host, path) = self.key.split_at(host_of(&self.key).len());
        let mut total = 0.0;
        for word in words {
            total += Self::word_score(word, &self.title, &self.key, host, path)?;
        }
        // The front page before the pages below it.
        let depth = path.bytes().filter(|b| matches!(b, b'/' | b'?')).count().min(8) as f32;
        Some(total / words.len() as f32 * (1.0 - depth * 0.03))
    }

    fn word_score(word: &str, title: &str, key: &str, host: &str, path: &str) -> Option<f32> {
        let length = word.chars().count();
        if key.starts_with(word) {
            return Some(HOST_START);
        }
        let mut best = 0.0_f32;
        match find_word(host, word) {
            Some(true) => return Some(HOST_LABEL),
            Some(false) if length >= 2 => best = HOST_INSIDE,
            _ => {}
        }
        match find_word(title, word) {
            Some(true) => return Some(TITLE_WORD),
            Some(false) if length >= 3 => best = best.max(TITLE_INSIDE),
            _ => {}
        }
        match find_word(path, word) {
            Some(true) => best = best.max(PATH_WORD),
            Some(false) if length >= 3 => best = best.max(PATH_INSIDE),
            _ => {}
        }
        (best > 0.0).then_some(best)
    }
}

/// Whether `word` occurs, and if so whether at the start of a word.
fn find_word(text: &str, word: &str) -> Option<bool> {
    let mut found = None;
    for (at, _) in text.match_indices(word) {
        if !text[..at].chars().next_back().is_some_and(char::is_alphanumeric) {
            return Some(true);
        }
        found = Some(false);
    }
    found
}

fn lowercase_into(buffer: &mut String, text: &str) {
    buffer.clear();
    if text.is_ascii() {
        buffer.push_str(text);
        buffer.make_ascii_lowercase();
    } else {
        buffer.extend(text.chars().flat_map(char::to_lowercase));
    }
}

/// Match a short label: by words first, otherwise loosely by letters in order.
fn label_score(lower: &str, label: &str) -> Option<f32> {
    if lower.is_empty() {
        return Some(1.0);
    }
    let label = label.to_lowercase();
    if label.starts_with(lower) {
        return Some(120.0 - label.len().min(40) as f32 * 0.1);
    }
    let words: Vec<Option<bool>> = lower.split_whitespace().map(|word| find_word(&label, word)).collect();
    if words.iter().all(|found| *found == Some(true)) {
        return Some(80.0);
    }
    if lower.chars().count() < 2 {
        return None;
    }
    if words.iter().all(Option::is_some) {
        return Some(20.0);
    }
    // The letters in order, each following the last one or starting a word.
    let mut previous = ' ';
    let mut wanted = lower.chars().filter(|c| !c.is_whitespace()).peekable();
    let mut connected = false;
    for c in label.chars() {
        let starts = !previous.is_alphanumeric();
        if wanted.peek() == Some(&c) && (connected || starts) {
            wanted.next();
            connected = true;
        } else {
            connected = false;
        }
        previous = c;
    }
    wanted.peek().is_none().then_some(10.0)
}

fn best_action(ctx: &Context, typed: &str) -> Option<Item> {
    let lower = typed.to_lowercase();
    if lower.chars().count() < 3 {
        return None;
    }
    ctx.actions
        .iter()
        .filter_map(|action| Some((label_score(&lower, action.1).filter(|score| *score >= 80.0)?, action)))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, action)| action_item(action))
}

// ---- items ----

fn page_item(kind: Kind, title: &str, url: &str, target: &str) -> Item {
    let sub = display_url(url);
    let title = clean(title);
    Item {
        kind,
        title: if title.is_empty() { sub.clone() } else { title },
        sub,
        target: target.into(),
        favicon: String::new(),
    }
}

fn search_item(query: &str, engine: &str, url: String) -> Item {
    Item {
        kind: Kind::Search,
        title: clean(query),
        sub: format!("Search {}", clean(engine)),
        target: url,
        favicon: String::new(),
    }
}

fn tab_item(tab: &TabRef) -> Item {
    let mut item = page_item(Kind::Tab, tab.title, tab.url, "");
    item.target = tab.id.to_string();
    if !tab.space.is_empty() {
        item.sub = format!("{} \u{b7} {}", clean(tab.space), item.sub);
    }
    item
}

fn action_item(action: &(&'static str, &'static str, String)) -> Item {
    Item {
        kind: Kind::Action,
        title: action.1.into(),
        sub: action.2.clone(),
        target: action.0.into(),
        favicon: String::new(),
    }
}

/// The address for reading. "http://" stays visible because it means "not secure".
fn display_url(url: &str) -> String {
    let text = url.strip_prefix("https://").unwrap_or(url);
    let text = text.strip_prefix("www.").unwrap_or(text);
    clean(text.strip_suffix('/').unwrap_or(text))
}

/// Short, on one line, and without the characters that can reorder or hide text.
fn clean(text: &str) -> String {
    let hidden = |c: char| {
        c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let text: Cow<str> = if text.contains(hidden) {
        text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !hidden(*c)).collect::<String>().into()
    } else {
        text.into()
    };
    text.trim().chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Bookmark, HistoryItem, SearchEngine, SearchRedirect};

    const DAY: u64 = 86_400;

    fn visit(settings: &mut Settings, url: &str, title: &str, days_ago: u64, visits: u32) {
        let ts = now_secs() - days_ago * DAY;
        settings.history.push(HistoryItem { title: title.into(), url: url.into(), ts, visits });
    }

    fn sample() -> Settings {
        let mut settings = Settings::default();
        visit(&mut settings, "https://github.com/", "GitHub", 1, 30);
        visit(&mut settings, "https://github.com/rust-lang/rust", "rust-lang/rust: Empowering everyone", 2, 5);
        visit(&mut settings, "https://news.ycombinator.com/", "Hacker News", 0, 50);
        visit(&mut settings, "https://blog.example/github-tips", "Ten github tips", 0, 200);
        visit(&mut settings, "https://duckduckgo.com/?q=github", "github at DuckDuckGo", 0, 9);
        visit(&mut settings, "https://gitea.example/", "Gitea", 200, 1);
        visit(&mut settings, "http://nas/", "NAS", 0, 20);
        visit(&mut settings, "http://localhost:3000/app", "Dev", 0, 20);
        settings.bookmarks.push(Bookmark {
            title: "The Book".into(),
            url: "https://doc.rust-lang.org/book/".into(),
            ..Default::default()
        });
        settings
    }

    fn actions() -> Vec<(&'static str, &'static str, String)> {
        vec![
            ("new_tab", "New tab", "\u{2318}T".into()),
            ("settings", "Settings", "\u{2318},".into()),
            ("history", "History", String::new()),
            ("save_pdf", "Save page as PDF", String::new()),
        ]
    }

    fn with<R>(settings: &Settings, tabs: &[TabRef], run: impl FnOnce(&Context) -> R) -> R {
        let closed = [("Closed page".to_string(), "https://closed.example/x".to_string())];
        run(&Context { tabs, settings, actions: &actions(), closed: &closed })
    }

    #[test]
    fn enter_does_what_the_first_item_says() {
        let mut settings = sample();
        settings.search_engines.push(SearchEngine::new("Docs", "d", "https://docs.example/?q={}").unwrap());
        for suggestions in [true, false] {
            settings.search_suggestions = suggestions;
            with(&settings, &[], |ctx| {
                for query in [
                    "g", "gi", "Git", "github.com", "github.com/", "github.com/ru", "https://gi", "www.gith", "n", "nas",
                    "nas/", "news", "local", "localhost:3000/", "rust book", "yt cats", "!w rust", "d x", "youtube",
                    "javascript:alert(1)", "example.com", "duck", "duckduckgo.com/", " git", "git ", "do", "x", "::1",
                ] {
                    let completed = inline_completion(ctx, query);
                    if let Some(completed) = &completed {
                        assert!(completed.starts_with(query) && completed.len() > query.len(), "{query}: {completed}");
                    }
                    let text = completed.as_deref().unwrap_or(query);
                    let expected = omnibox::resolve_with(text, &settings);
                    for limit in [1, 2, 8] {
                        let items = omnibox(ctx, query, limit);
                        assert_eq!(items[0].target, expected, "{query}");
                        assert!(items.len() <= limit);
                        assert!(items.iter().skip(1).all(|item| item.target != expected), "{query} is repeated");
                        let typed = omnibox_typed(ctx, query, limit);
                        assert_eq!(typed[0].target, omnibox::resolve_with(query, &settings), "{query}");
                    }
                }
                assert!(omnibox(ctx, "", 8).is_empty() && omnibox(ctx, "  ", 8).is_empty());
                assert!(omnibox(ctx, "git", 0).is_empty());
            });
        }
    }

    #[test]
    fn completion() {
        let settings = sample();
        with(&settings, &[], |ctx| {
            let complete = |query| inline_completion(ctx, query);
            assert_eq!(complete("git").as_deref(), Some("github.com"));
            assert_eq!(complete("GiT").as_deref(), Some("GiThub.com"));
            assert_eq!(complete("https://git").as_deref(), Some("https://github.com"));
            assert_eq!(complete("github.com/r").as_deref(), Some("github.com/rust-lang/rust"));
            assert_eq!(complete("doc").as_deref(), Some("doc.rust-lang.org"));
            assert_eq!(complete("localhost:3000/a").as_deref(), Some("localhost:3000/app"));
            // Visited once long ago, a machine name that would be searched, and plain text.
            for query in ["gite", "na", "github.com", "hacker", "git hub", "git ", "", "www.", "duckduckgo.com/?q=g"] {
                assert_eq!(complete(query), None, "{query}");
            }
        });
    }

    #[test]
    fn host_matches_come_first() {
        let settings = sample();
        with(&settings, &[], |ctx| {
            let targets: Vec<String> = omnibox_typed(ctx, "github", 8).into_iter().map(|item| item.target).collect();
            // "github" alone is a known site, then the pages of that host, then mentions of it.
            assert_eq!(targets[0], "https://www.github.com");
            assert_eq!(targets[1], "https://github.com/rust-lang/rust");
            assert_eq!(targets[2], "https://blog.example/github-tips");
            assert!(targets.last().unwrap().starts_with("https://duckduckgo.com/?q=github"));
            let items = omnibox(ctx, "rust book", 8);
            assert_eq!((items[1].kind, items[1].title.as_str()), (Kind::Bookmark, "The Book"));
            assert!(omnibox(ctx, "closed", 8).iter().any(|item| item.kind == Kind::Closed));
        });
    }

    #[test]
    fn search_stays_available_after_completion() {
        let settings = sample();
        with(&settings, &[], |ctx| {
            let items = omnibox(ctx, "git", 5);
            assert_eq!(items[0].target, "https://github.com");
            assert_eq!(items[0].title, "GitHub");
            assert_eq!((items[1].kind, items[1].target.as_str()), (Kind::Search, "https://duckduckgo.com/?q=git"));
            assert!(items.len() <= 5);
        });
    }

    #[test]
    fn learned_redirect_is_offered_not_opened() {
        let mut settings = sample();
        let redirect = SearchRedirect { url: "https://doc.rust-lang.org/std/".into(), uses: 3 };
        settings.search_redirects.insert("rust std".into(), redirect);
        with(&settings, &[], |ctx| {
            let items = omnibox(ctx, "Rust std", 8);
            assert_eq!(items[0].kind, Kind::Search);
            assert_eq!(items[1].target, "https://doc.rust-lang.org/std/");
            assert!(items[1].sub.starts_with("Opened last time"));
        });
    }

    #[test]
    fn duplicates_are_merged() {
        let mut settings = Settings::default();
        for url in ["http://a.example/x", "https://a.example/x/", "https://www.a.example/x#top", "https://a.example/#/x"] {
            visit(&mut settings, url, "Page", 0, 1);
        }
        with(&settings, &[], |ctx| {
            let pages = omnibox(ctx, "page", 8);
            assert_eq!(pages.iter().filter(|item| item.kind == Kind::History).count(), 2);
        });
        // An open tab replaces its history entry.
        let tabs = [TabRef { id: 7, title: "Page", url: "https://a.example/x", space: "Work" }];
        with(&settings, &tabs, |ctx| {
            let items = omnibox(ctx, "page", 8);
            assert_eq!(items.iter().filter(|item| item.kind == Kind::History).count(), 1);
            let tab = items.iter().find(|item| item.kind == Kind::Tab).unwrap();
            assert_eq!((tab.target.as_str(), tab.sub.as_str()), ("7", "Work \u{b7} a.example/x"));
        });
    }

    #[test]
    fn palette_finds_everything() {
        let settings = sample();
        let tabs = [
            TabRef { id: 1, title: "Gmail - Inbox", url: "https://mail.google.com/", space: "" },
            TabRef { id: 2, title: "Weather", url: "https://weather.example/", space: "" },
        ];
        with(&settings, &tabs, |ctx| {
            let first = |query: &str| {
                let item = palette(ctx, query, 10).remove(0);
                (item.kind, item.target)
            };
            let empty = palette(ctx, "", 10);
            assert_eq!(empty[..3].iter().map(|item| item.target.as_str()).collect::<Vec<_>>(), ["1", "2", "new_tab"]);
            assert_eq!(first("sett"), (Kind::Action, "settings".into()));
            assert_eq!(first("pdf"), (Kind::Action, "save_pdf".into()));
            assert_eq!(first("weather"), (Kind::Tab, "2".into()));
            assert_eq!(first("gmi"), (Kind::Tab, "1".into()));
            assert_eq!(first("hacker"), (Kind::History, "https://news.ycombinator.com/".into()));
            assert_eq!(first("example.com"), (Kind::Url, "https://example.com".into()));
            assert_eq!(first("qqqq zzzz").0, Kind::Search);
            assert!(palette(ctx, ">", 10).iter().all(|item| item.kind == Kind::Action));
            assert_eq!(palette(ctx, "> hist", 10).len(), 1);
            for limit in 0..4 {
                assert!(palette(ctx, "git", limit).len() <= limit && palette(ctx, "", limit).len() <= limit);
            }
        });
    }

    #[test]
    fn hostile_text_is_harmless() {
        let mut settings = Settings::default();
        let title = format!("evil\u{202e}gpj.exe\n<script>\0{}", "x".repeat(5000));
        visit(&mut settings, "https://evil.example/", &title, 0, 1);
        visit(&mut settings, "javascript:alert(1)", "evil script", 0, 9);
        visit(&mut settings, "https://\u{130}\u{df}.example/\u{1F600}", "evil \u{130}", 0, 9);
        with(&settings, &[], |ctx| {
            for query in ["evil", "\u{130}", "i\u{307}", "\u{df}", "\u{1F600}", "h\u{1F600}", "https://\u{130}", "wwwé"] {
                for item in omnibox(ctx, query, 8).into_iter().chain(palette(ctx, query, 8)) {
                    assert!(item.title.chars().count() <= 200);
                    assert!(!item.title.contains(['\n', '\0', '\u{202e}']));
                    assert!(!item.target.starts_with("javascript:"));
                }
            }
        });
        assert_eq!(serde_json::to_value(Kind::History).unwrap(), "history");
    }
}
