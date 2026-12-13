//! Панель «Найти FLAC ↗» (Shift+F или меню «Ещё»): одно поле, подсказки с задержкой 350 мс,
//! вкладки «Сборники и альбомы» / «Треки», страницы, фильтры, команды.
//!
//! Клавиши: ↑↓ выбор · Enter открыть (без выбора — искать и выделить лучший) · Tab вкладка ·
//! PgUp/PgDn страница · Ctrl+Y копировать ссылку · Ctrl+K копировать запрос · Ctrl+T треки релиза ·
//! Ctrl+O поиск в Qobuz · Ctrl+F только подтверждённый FLAC · Ctrl+B ≥24 бит · Ctrl+R ≥96 кГц ·
//! Ctrl+P цена · Ctrl+L страна · Esc закрыть.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::ui::mouse::{Panel, Target};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, List, ListItem, Paragraph, Tabs};
use unicode_width::UnicodeWidthStr;

use crate::app::App;
use crate::i18n::{Lang, tr};
use crate::net::musicbrainz::MbTrack;
use crate::search::providers::{LocalTrack, Query, STORES, store_link};
use crate::search::worker::{Job, SearchWorker, Update};
use crate::search::{Filters, PriceFilter, ResultKind, SearchResult, Source, Tab, rank};
use crate::ui::input::{InputResult, TextInput};
use crate::ui::keys::COUNTRIES;
use crate::ui::theme::th;

pub const DEBOUNCE: Duration = Duration::from_millis(350);
/// Порог совпадения для показа (магазины показываются всегда).
pub const MIN_MATCH: u32 = 35;

pub struct ReleaseView {
    pub mbid: String,
    pub title: String,
    pub tracks: Vec<MbTrack>,
    pub loading: bool,
    pub error: Option<String>,
}

pub struct FlacPanel {
    pub input: TextInput,
    pub tab: Tab,
    pub page: u32,
    pub sel: Option<usize>,
    pub generation: u64,
    pub due: Option<Instant>,
    /// Ответы текущего поколения по источникам (новый ответ источника заменяет его прежний).
    pub by_source: BTreeMap<Source, Vec<SearchResult>>,
    pub pending: Vec<Source>,
    pub errors: BTreeMap<Source, String>,
    pub offline: bool,
    pub filters: Filters,
    pub stores: Vec<SearchResult>,
    /// Ссылки из отношений URL открытого релиза.
    pub detail_links: Vec<SearchResult>,
    pub shown: Vec<SearchResult>,
    /// Кэш запросов: (текст, вкладка, страница) → ответы источников.
    cache: HashMap<(String, bool, u32), BTreeMap<Source, Vec<SearchResult>>>,
    pub highlight_best: bool,
    pub release: Option<ReleaseView>,
    pub worker: SearchWorker,
    pub local: Arc<Vec<LocalTrack>>,
}

impl FlacPanel {
    pub fn new(app: &App, initial: &str) -> Self {
        let local: Vec<LocalTrack> = app
            .tracks
            .iter()
            .map(|t| {
                let v = app.verified.get(&t.path);
                LocalTrack {
                    path: t.path.clone(),
                    title: t.title.clone(),
                    artist: t.artist.clone(),
                    album: t.album.clone(),
                    codec: t.codec.clone(),
                    bits: v.and_then(|r| r.bits()).unwrap_or(t.bits),
                    rate: t.sample_rate,
                    verified: v.is_some(),
                    upsampled: v.is_some_and(|r| r.upsampled()),
                }
            })
            .collect();
        let n = &app.settings.network;
        let mut p = Self {
            input: TextInput::new(initial),
            tab: Tab::Releases,
            page: 0,
            sel: None,
            generation: 0,
            due: None,
            by_source: BTreeMap::new(),
            pending: vec![],
            errors: BTreeMap::new(),
            offline: !n.enabled,
            filters: Filters {
                only_confirmed: n.only_confirmed_flac,
                country: n.country.clone(),
                ..Default::default()
            },
            stores: vec![],
            detail_links: vec![],
            shown: vec![],
            cache: HashMap::new(),
            highlight_best: false,
            release: None,
            worker: SearchWorker::new(Some(app.paths.data_dir.join("http-cache"))),
            local: Arc::new(local),
        };
        if !initial.trim().is_empty() {
            p.due = Some(Instant::now());
        }
        p
    }

    fn key(&self) -> (String, bool, u32) {
        (
            self.input.text.trim().to_lowercase(),
            self.tab == Tab::Tracks,
            self.page,
        )
    }

    fn schedule(&mut self) {
        self.due = Some(Instant::now() + DEBOUNCE);
        self.sel = None;
    }

    /// Запустить поиск (по таймеру или сразу).
    pub fn run(&mut self, app_network: &crate::config::NetworkSettings) {
        self.due = None;
        self.generation += 1;
        self.errors.clear();
        self.release = None;
        let text = self.input.text.trim().to_string();
        if text.is_empty() {
            self.by_source.clear();
            self.pending.clear();
            self.worker
                .latest
                .store(self.generation, std::sync::atomic::Ordering::SeqCst);
            self.rerank();
            return;
        }
        self.detail_links.clear();
        self.stores.clear();
        if let Some(c) = self.cache.get(&self.key()) {
            self.by_source = c.clone();
            // Переходы в магазины строятся заново (не требуют сети).
            if self.tab == Tab::Releases && self.page == 0 {
                let q = Query::parse(&text);
                let t = &app_network.providers;
                self.stores = STORES
                    .iter()
                    .filter(|s| match s.source {
                        Source::Qobuz => t.qobuz,
                        Source::Bandcamp => t.bandcamp,
                        Source::HdTracks => t.hdtracks,
                        Source::NativeDsd => t.nativedsd,
                        _ => false,
                    })
                    .map(|s| store_link(s, &q, &app_network.country))
                    .collect();
            }
            self.pending.clear();
            self.worker
                .latest
                .store(self.generation, std::sync::atomic::Ordering::SeqCst);
            self.rerank();
            return;
        }
        self.by_source.clear();
        self.offline = !app_network.enabled;
        self.pending = self.worker.start(Job {
            generation: self.generation,
            query: Query::parse(&text),
            tab: self.tab,
            page: self.page,
            network: app_network.clone(),
            local: self.local.clone(),
        });
        self.rerank();
    }

    pub fn rerank(&mut self) {
        let all: Vec<SearchResult> = self
            .by_source
            .values()
            .flatten()
            .chain(&self.detail_links)
            .chain(&self.stores)
            .cloned()
            .collect();
        let tab = self.tab;
        let mut r = rank(all, &self.filters, MIN_MATCH);
        r.retain(|x| x.tab() == tab);
        self.shown = r;
        if let Some(s) = self.sel {
            if self.shown.is_empty() {
                self.sel = None;
            } else {
                self.sel = Some(s.min(self.shown.len() - 1));
            }
        }
        if self.highlight_best && !self.shown.is_empty() {
            self.sel = Some(0);
        }
    }

    /// Применить ответы фонового поиска; ответы прежних поколений игнорируются.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(u) = self.worker.rx.try_recv() {
            match u {
                Update::Results {
                    generation,
                    source,
                    results,
                } if generation == self.generation => {
                    self.by_source.insert(source, results);
                    self.pending.retain(|s| *s != source);
                    changed = true;
                }
                Update::Stores { generation, results } if generation == self.generation => {
                    self.stores = results;
                    changed = true;
                }
                Update::Failed {
                    generation,
                    source,
                    error,
                    offline,
                } if generation == self.generation => {
                    self.pending.retain(|s| *s != source);
                    self.errors.insert(source, error);
                    self.offline |= offline;
                    changed = true;
                }
                Update::Detail {
                    generation,
                    mbid,
                    tracks,
                    links,
                } if generation == self.generation => {
                    if let Some(v) = &mut self.release
                        && v.mbid == mbid
                    {
                        v.tracks = tracks;
                        v.loading = false;
                    }
                    self.detail_links = links;
                    changed = true;
                }
                Update::DetailFailed {
                    generation,
                    mbid,
                    error,
                } if generation == self.generation => {
                    if let Some(v) = &mut self.release
                        && v.mbid == mbid
                    {
                        v.loading = false;
                        v.error = Some(error);
                    }
                    changed = true;
                }
                _ => {} // устаревший ответ
            }
        }
        if changed {
            if self.pending.is_empty() && self.errors.is_empty() {
                self.cache.insert(self.key(), self.by_source.clone());
            }
            self.rerank();
        }
        changed
    }

    pub fn selected(&self) -> Option<&SearchResult> {
        self.sel.and_then(|i| self.shown.get(i))
    }
}

// ------------------------------------------------------------------ App: открыть / тик

impl App {
    pub fn open_flac_search(&mut self) {
        // Начальный запрос — играющий трек («исполнитель - название»).
        let initial = self
            .current_track()
            .map(|t| {
                if t.artist.is_empty() {
                    t.title.clone()
                } else {
                    format!("{} - {}", t.artist, t.title)
                }
            })
            .unwrap_or_default();
        self.more_menu = None;
        self.flac = Some(FlacPanel::new(self, &initial));
    }

    pub fn tick_flac(&mut self) -> bool {
        let Some(p) = &mut self.flac else { return false };
        let due = p.due.is_some_and(|d| Instant::now() >= d);
        if due {
            p.run(&self.settings.network);
        }
        let changed = p.poll() || due;
        if changed {
            // Новые ответы могут переставить строки между двумя нажатиями.
            self.mouse.cancel();
        }
        changed
    }
}

// ------------------------------------------------------------------ клавиши

/// Какую ссылку открывает Enter: подтверждённый оффер — прямой HTTPS-файл FLAC (если есть),
/// релиз — его страница, переход в магазин — проверенная страница поиска или каталог.
pub fn link_for(r: &SearchResult) -> Option<String> {
    if r.kind == ResultKind::ConfirmedOffer {
        r.download_url.clone().or(r.url.clone())
    } else {
        r.url.clone()
    }
}

fn open_result(app: &mut App, r: &SearchResult) {
    if let Some(p) = &r.local_path {
        app.queue = vec![p.clone()];
        app.play_index(0);
        app.bump();
        app.flac = None;
        return;
    }
    let Some(url) = link_for(r) else {
        app.notify(app.t("flac_no_link"));
        return;
    };
    match crate::net::open_in_browser(&url) {
        Ok(()) => {
            if r.copy_query {
                let q = app.flac.as_ref().map(|p| p.input.text.clone()).unwrap_or_default();
                app.notify(format!("{} — {}", app.t("flac_opened_catalog"), q));
            } else {
                app.notify(format!("{}: {url}", app.t("flac_opened")));
            }
        }
        Err(e) => app.notify(format!("{}: {e}", app.t("flac_open_refused"))),
    }
}

fn copy(app: &mut App, text: &str, what: &str) {
    match crate::net::copy_to_clipboard(text) {
        Ok(how) => app.notify(format!("{what} ({how}): {text}")),
        Err(e) => app.notify(format!("{}: {e}", app.t("clipboard_failed"))),
    }
}

pub fn handle_key(app: &mut App, k: KeyEvent) {
    let net = app.settings.network.clone();
    let Some(p) = &mut app.flac else { return };
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);

    // Просмотр треков релиза.
    if p.release.is_some() {
        if matches!(k.code, KeyCode::Esc | KeyCode::Left | KeyCode::Backspace) || (ctrl && k.code == KeyCode::Char('t'))
        {
            p.release = None;
        }
        return;
    }

    if ctrl {
        match k.code {
            KeyCode::Char('y') => {
                let link = p.selected().and_then(|r| {
                    if r.kind == ResultKind::ConfirmedOffer {
                        r.download_url.clone().or(r.url.clone())
                    } else {
                        r.url.clone()
                    }
                });
                match link {
                    Some(l) => copy(app, &l, app.t("flac_copied_link")),
                    None => app.notify(app.t("flac_no_link")),
                }
            }
            KeyCode::Char('k') => {
                let q = p.input.text.trim().to_string();
                copy(app, &q, app.t("flac_copied_query"));
            }
            KeyCode::Char('t') => {
                if let Some(r) = p.selected().cloned() {
                    if let Some(mbid) = r.release_mbid.clone() {
                        p.release = Some(ReleaseView {
                            mbid: mbid.clone(),
                            title: r.title.clone(),
                            tracks: vec![],
                            loading: true,
                            error: None,
                        });
                        let q = Query::parse(&p.input.text);
                        p.worker.detail(p.generation, mbid, q, &net);
                    } else {
                        app.notify(app.t("flac_no_release"));
                    }
                }
            }
            KeyCode::Char('o') => {
                let q = Query::parse(&p.input.text);
                let r = store_link(&STORES[0], &q, &net.country);
                open_result(app, &r);
            }
            KeyCode::Char('f') => {
                p.filters.only_confirmed = !p.filters.only_confirmed;
                p.rerank();
            }
            KeyCode::Char('b') => {
                p.filters.min_24bit = !p.filters.min_24bit;
                p.rerank();
            }
            KeyCode::Char('r') => {
                p.filters.min_96k = !p.filters.min_96k;
                p.rerank();
            }
            KeyCode::Char('p') => {
                p.filters.price = match p.filters.price {
                    PriceFilter::All => PriceFilter::Free,
                    PriceFilter::Free => PriceFilter::Paid,
                    PriceFilter::Paid => PriceFilter::All,
                };
                p.rerank();
            }
            KeyCode::Char('l') => {
                let i = COUNTRIES
                    .iter()
                    .position(|c| *c == p.filters.country)
                    .map(|i| i + 1)
                    .unwrap_or(0);
                // После последней страны — «любая» (пусто).
                p.filters.country = COUNTRIES.get(i).map(|c| c.to_string()).unwrap_or_default();
                p.rerank();
            }
            _ => {
                if let InputResult::Changed = p.input.handle(k) {
                    p.page = 0;
                    p.highlight_best = false;
                    p.schedule();
                }
            }
        }
        return;
    }

    match p.input.handle(k) {
        InputResult::Changed => {
            p.page = 0;
            p.highlight_best = false;
            p.schedule();
        }
        InputResult::Cancel => app.flac = None,
        InputResult::Submit => match p.selected().cloned() {
            Some(r) => open_result(app, &r),
            None => {
                // Enter без выбора: искать сейчас и выделить лучший результат.
                p.highlight_best = true;
                p.run(&net);
            }
        },
        InputResult::Other(k) => match k.code {
            KeyCode::Up => {
                p.highlight_best = false;
                p.sel = match p.sel {
                    None | Some(0) => None,
                    Some(i) => Some(i - 1),
                }
            }
            KeyCode::Down => {
                p.highlight_best = false;
                if !p.shown.is_empty() {
                    p.sel = Some(p.sel.map(|i| (i + 1).min(p.shown.len() - 1)).unwrap_or(0));
                }
            }
            KeyCode::Tab | KeyCode::BackTab => {
                p.tab = if p.tab == Tab::Releases {
                    Tab::Tracks
                } else {
                    Tab::Releases
                };
                p.page = 0;
                p.sel = None;
                p.run(&net);
            }
            KeyCode::PageDown => {
                p.page += 1;
                p.sel = None;
                p.run(&net);
            }
            KeyCode::PageUp if p.page > 0 => {
                p.page -= 1;
                p.sel = None;
                p.run(&net);
            }
            _ => {}
        },
        InputResult::Unchanged => {}
    }
}

// ------------------------------------------------------------------ отрисовка

fn result_line(r: &SearchResult, width: usize, lang: Lang) -> Line<'static> {
    let t = th();
    let tag = match r.kind {
        ResultKind::ConfirmedOffer => "●",
        ResultKind::ReleaseLink => "○",
        ResultKind::ExternalSearch => "↗",
    };
    let statuses = r.statuses(lang).join(" · ");
    let q = if r.quality.confirmed {
        r.quality.describe(lang)
    } else {
        tr(lang, "not_set").into()
    };
    let right = format!("{} · {}", r.source.label(lang), statuses);
    let mut main = if r.artist.is_empty() {
        r.title.clone()
    } else {
        format!("{} — {}", r.artist, r.title)
    };
    if r.copy_query {
        main.push_str(&format!("  ({})", tr(lang, "flac_copy_hint")));
    } else if !r.detail.is_empty() {
        main.push_str(&format!("  ({})", r.detail));
    }
    if !r.edition.is_empty() {
        main.push_str(&format!(" [{}]", r.edition));
    }
    for v in &r.versions {
        main.push_str(&format!(" «{}»", v.label()));
    }
    let rw = right.width() + q.width() + 5;
    let mw = width.saturating_sub(rw).max(10);
    let main = crate::ui::draw::truncate(&main, mw);
    let pad = width.saturating_sub(main.width() + rw + 2);
    let color = match r.kind {
        ResultKind::ConfirmedOffer => t.ok,
        ResultKind::ReleaseLink => t.fg,
        ResultKind::ExternalSearch => t.dim,
    };
    Line::from(vec![
        Span::styled(format!("{tag} "), Style::default().fg(t.accent)),
        Span::styled(main, Style::default().fg(color)),
        Span::raw(" ".repeat(pad)),
        Span::styled(
            format!(" {q} │ "),
            Style::default().fg(if r.quality.confirmed { t.accent } else { t.dim }),
        ),
        Span::styled(right, Style::default().fg(t.dim)),
    ])
}

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(p) = &app.flac else { return };
    let t = th();
    let r = Rect {
        x: area.x + 1,
        y: area.y,
        width: area.width.saturating_sub(2),
        height: area.height.saturating_sub(1),
    };
    f.render_widget(Clear, r);
    let b = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(t.accent))
        .style(t.base())
        .title(Span::styled(
            format!(" {} ", app.t("flac_title")),
            Style::default().fg(t.accent).bold(),
        ));
    let inner = b.inner(r);
    f.render_widget(b, r);
    if inner.height < 6 {
        return;
    }
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(2),
        Constraint::Length(1),
        Constraint::Length(if inner.width < 90 { 2 } else { 1 }),
    ])
    .split(inner);

    // Поле ввода с подсказкой-заполнителем.
    let label = format!("{} ", app.t("flac_field"));
    if p.input.text.is_empty() {
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("› ", Style::default().fg(t.accent)),
                Span::styled(app.t("flac_placeholder"), Style::default().fg(t.dim)),
            ])),
            rows[0],
        );
        f.set_cursor_position((rows[0].x + 2, rows[0].y));
    } else {
        crate::ui::draw::draw_input_line(f, &p.input, rows[0], "› ");
    }
    let _ = label;

    // Вкладки + состояние.
    let titles = [app.t("flac_tab_releases"), app.t("flac_tab_tracks")];
    if p.release.is_none() {
        app.mouse.tabs(
            rows[1],
            &titles,
            &[Target::FlacTab(Tab::Releases), Target::FlacTab(Tab::Tracks)],
        );
    }
    let tabs = Tabs::new(titles)
        .select(if p.tab == Tab::Releases { 0 } else { 1 })
        .highlight_style(t.badge())
        .divider("│");
    f.render_widget(tabs, rows[1]);
    let mut state = vec![];
    if p.offline {
        state.push(app.t("flac_offline").to_string());
    }
    if p.due.is_some() {
        state.push(app.t("flac_typing").to_string());
    } else if !p.pending.is_empty() {
        state.push(format!(
            "{}: {}",
            app.t("flac_loading"),
            p.pending
                .iter()
                .map(|s| s.label(app.settings.language))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    for (s, e) in &p.errors {
        state.push(format!("{}: {e}", s.label(app.settings.language)));
    }
    let st = format!("{} {} · {}", app.t("flac_page"), p.page + 1, state.join(" · "));
    let tw = 34u16.min(rows[1].width);
    f.render_widget(
        Paragraph::new(crate::ui::draw::truncate(
            &st,
            rows[1].width.saturating_sub(tw) as usize,
        ))
        .style(Style::default().fg(if p.offline || !p.errors.is_empty() {
            t.warn
        } else {
            t.dim
        })),
        Rect {
            x: rows[1].x + tw,
            width: rows[1].width.saturating_sub(tw),
            ..rows[1]
        },
    );

    // Фильтры.
    let on = |b: bool| if b { "✓" } else { "·" };
    let price = match p.filters.price {
        PriceFilter::All => app.t("flac_price_all"),
        PriceFilter::Free => app.t("flac_price_free"),
        PriceFilter::Paid => app.t("flac_price_paid"),
    };
    let country = if p.filters.country.is_empty() {
        app.t("flac_any_country").to_string()
    } else {
        p.filters.country.clone()
    };
    let filt = format!(
        "{} {}  {} FLAC ≥24 bit  {} ≥96 kHz  {}: {country}  {}: {price}",
        on(p.filters.only_confirmed),
        app.t("filter_confirmed"),
        on(p.filters.min_24bit),
        on(p.filters.min_96k),
        app.t("set_country"),
        app.t("flac_price")
    );
    f.render_widget(
        Paragraph::new(crate::ui::draw::truncate(&filt, rows[2].width as usize)).style(Style::default().fg(t.dim)),
        rows[2],
    );

    // Список или треклист релиза.
    let w = rows[3].width.saturating_sub(3) as usize;
    if let Some(v) = &p.release {
        let mut items: Vec<ListItem> = vec![];
        if v.loading {
            items.push(ListItem::new(Span::styled(
                app.t("flac_loading"),
                Style::default().fg(t.dim),
            )));
        }
        if let Some(e) = &v.error {
            items.push(ListItem::new(Span::styled(e.clone(), Style::default().fg(t.err))));
        }
        let q = Query::parse(&p.input.text);
        for tr in &v.tracks {
            let hit = q.score(&tr.artist, &tr.title, &tr.isrcs) >= 70;
            let isrc = if tr.isrcs.is_empty() {
                String::new()
            } else {
                format!("  ISRC {}", tr.isrcs.join(","))
            };
            items.push(ListItem::new(Line::from(vec![
                Span::styled(format!("{:>5}  ", tr.position), Style::default().fg(t.dim)),
                Span::styled(
                    crate::ui::draw::truncate(&format!("{} — {}{isrc}", tr.artist, tr.title), w.saturating_sub(8)),
                    if hit {
                        Style::default().fg(t.accent).bold()
                    } else {
                        Style::default().fg(t.fg)
                    },
                ),
            ])));
        }
        f.render_widget(
            List::new(items).block(
                Block::default()
                    .borders(Borders::TOP)
                    .title(Span::styled(format!(" {} ", v.title), Style::default().fg(t.accent))),
            ),
            rows[3],
        );
    } else {
        let items: Vec<ListItem> = if p.shown.is_empty() {
            let msg = if p.input.text.trim().is_empty() {
                app.t("flac_empty_hint")
            } else if p.due.is_some() || !p.pending.is_empty() {
                app.t("flac_loading")
            } else {
                app.t("flac_nothing")
            };
            vec![ListItem::new(Span::styled(msg, Style::default().fg(t.dim)))]
        } else {
            p.shown
                .iter()
                .map(|r| ListItem::new(result_line(r, w, app.settings.language)))
                .collect()
        };
        let mut ls = app.mouse.state(Panel::Flac, p.sel, p.shown.len(), rows[3]);
        f.render_stateful_widget(
            List::new(items).highlight_style(t.sel()).highlight_symbol("›"),
            rows[3],
            &mut ls,
        );
        app.mouse.rows(Panel::Flac, rows[3], ls.offset(), p.shown.len());
    }

    // Подробности выбранного.
    let det = match p.selected() {
        Some(r) => {
            let mut s = format!(
                "{} · {}",
                r.source.label(app.settings.language),
                r.url.clone().unwrap_or_default()
            );
            if r.copy_query {
                s.push_str(&format!(" · {}", app.t("flac_copy_hint")));
            }
            if !r.license.is_empty() {
                s.push_str(&format!(" · {}", r.license));
            }
            s
        }
        None => app.t("flac_enter_hint").to_string(),
    };
    f.render_widget(
        Paragraph::new(crate::ui::draw::truncate(&det, rows[4].width as usize)).style(Style::default().fg(t.dim)),
        rows[4],
    );
    f.render_widget(
        Paragraph::new(app.t("flac_keys"))
            .style(Style::default().fg(t.dim))
            .wrap(ratatui::widgets::Wrap { trim: true }),
        rows[5],
    );
}
