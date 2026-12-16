//! Онлайн-поиск FLAC (этап 4): модель результатов, фильтры и ранжирование.
//!
//! Каждый адаптер возвращает явный тип результата:
//! * `ConfirmedOffer` — источник документированно подтверждает загрузку в FLAC (Jamendo API
//!   с `audiodlformat=flac` и `audiodownload_allowed`), либо локальный файл, проверенный декодером;
//! * `ReleaseLink` — страница релиза/трека (MusicBrainz) или ссылка из отношений URL релиза
//!   («purchase for download», «free download»); формат и качество — «не указано»;
//! * `ExternalSearch` — переход на проверенную страницу поиска магазина (или в каталог
//!   с копированием запроса). Это не оффер: URL карточки не угадывается.

pub mod local;
pub mod matching;
pub mod providers;
pub mod worker;

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::i18n::{Lang, tr};
use matching::Version;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    Local,
    MusicBrainz,
    Jamendo,
    Qobuz,
    Bandcamp,
    HdTracks,
    NativeDsd,
}

impl Source {
    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Source::Local => tr(lang, "library"),
            Source::MusicBrainz => "MusicBrainz",
            Source::Jamendo => "Jamendo",
            Source::Qobuz => "Qobuz",
            Source::Bandcamp => "Bandcamp",
            Source::HdTracks => "HDtracks",
            Source::NativeDsd => "NativeDSD",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Releases,
    Tracks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResultKind {
    ExternalSearch,
    ReleaseLink,
    ConfirmedOffer,
}

/// Что это за объект — для порядка выдачи.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// Плейлист, доступный для скачивания. Ни один подключённый источник такого не предлагает,
    /// поэтому слот пуст; тип оставлен, чтобы порядок был явным.
    #[allow(dead_code)]
    DownloadPlaylist,
    Album,
    Compilation,
    Track,
    /// Переход в магазин (не объект каталога).
    Store,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Purchase,
    Free,
    PriceUnknown,
    External,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Quality {
    /// `Some(true)` — формат FLAC подтверждён источником/декодером.
    pub flac: Option<bool>,
    pub bits: Option<u32>,
    pub rate: Option<u32>,
    /// Значения получены из подтверждённого источника (API или STREAMINFO через декодер).
    pub confirmed: bool,
    /// Обнаружен апсемплинг (только для проверенных локальных файлов).
    pub upsampled: bool,
}

impl Quality {
    pub fn confirmed_flac(&self) -> bool {
        self.confirmed && self.flac == Some(true)
    }
    /// Hi-Res только по проверенным данным, не по названию файла.
    pub fn hires(&self) -> bool {
        self.confirmed && !self.upsampled && (self.bits.unwrap_or(0) > 16 || self.rate.unwrap_or(0) > 48_000)
    }
    pub fn describe(&self, lang: Lang) -> String {
        let fmt = match self.flac {
            Some(true) => "FLAC",
            Some(false) => tr(lang, "not_flac"),
            None => tr(lang, "fmt_unknown"),
        };
        let bits = self.bits.map(|b| b.to_string()).unwrap_or_else(|| "?".into());
        let rate = self
            .rate
            .map(|r| format!("{:.1}", r as f32 / 1000.0))
            .unwrap_or_else(|| "?".into());
        let mut s = format!("{fmt} · {bits} {} · {rate} kHz", tr(lang, "bit"));
        if self.upsampled {
            s.push_str(" · ");
            s.push_str(tr(lang, "upsampled"));
        }
        s
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchResult {
    pub source: Source,
    pub kind: ResultKind,
    pub entry: Entry,
    pub title: String,
    pub artist: String,
    /// Для треков — альбом; для релизов — трек из запроса, если он найден в треклисте.
    pub detail: String,
    pub date: String,
    pub country: String,
    /// Уточнение/версия издания (разные мастеринги показываются отдельно).
    pub edition: String,
    /// Страница (релиз, трек, магазин). Открывается только после проверки HTTPS и хоста.
    pub url: Option<String>,
    /// Прямая HTTPS-ссылка на FLAC (только подтверждённые офферы).
    pub download_url: Option<String>,
    pub release_mbid: Option<String>,
    pub isrcs: Vec<String>,
    pub quality: Quality,
    pub availability: Availability,
    /// Совпадение с запросом 0..100.
    pub matched: u32,
    pub versions: BTreeSet<Version>,
    /// Релиз содержит трек и исполнителя из запроса.
    pub contains_query_track: bool,
    pub local_path: Option<PathBuf>,
    /// Для внешнего поиска без параметра: запрос нужно скопировать вручную.
    pub copy_query: bool,
    pub license: String,
}

impl SearchResult {
    pub fn new(source: Source, kind: ResultKind, entry: Entry, title: &str, artist: &str) -> Self {
        Self {
            source,
            kind,
            entry,
            title: title.into(),
            artist: artist.into(),
            detail: String::new(),
            date: String::new(),
            country: String::new(),
            edition: String::new(),
            url: None,
            download_url: None,
            release_mbid: None,
            isrcs: vec![],
            quality: Quality::default(),
            availability: Availability::PriceUnknown,
            matched: 0,
            versions: BTreeSet::new(),
            contains_query_track: false,
            local_path: None,
            copy_query: false,
            license: String::new(),
        }
    }

    pub fn tab(&self) -> Tab {
        match self.entry {
            Entry::Track => Tab::Tracks,
            _ => Tab::Releases,
        }
    }

    /// Видимые статусы.
    pub fn statuses(&self, lang: Lang) -> Vec<&'static str> {
        let mut v = vec![tr(
            lang,
            match self.availability {
                Availability::Purchase => "flac_price_paid",
                Availability::Free => "flac_price_free",
                Availability::PriceUnknown => "price_unknown",
                Availability::External => "external_search",
                Availability::Local => "in_library",
            },
        )];
        if !self.quality.confirmed {
            v.push(tr(lang, "quality_unknown"));
        } else if self.quality.confirmed_flac() {
            v.push(tr(lang, "confirmed_flac"));
        }
        if self.quality.hires() {
            v.push("Hi-Res");
        }
        if self.quality.upsampled {
            v.push(tr(lang, "upsampled"));
        }
        v
    }

    /// Ключ для удаления дублей (разные издания с разными MBID остаются отдельными).
    pub fn dedupe_key(&self) -> String {
        format!(
            "{:?}|{}|{}",
            self.source,
            self.url.clone().or(self.release_mbid.clone()).unwrap_or_default(),
            self.local_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default()
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PriceFilter {
    #[default]
    All,
    Free,
    Paid,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Filters {
    pub only_confirmed: bool,
    pub min_24bit: bool,
    pub min_96k: bool,
    /// ISO-код страны; релизы других стран скрываются (неуказанная страна и «XW» остаются).
    pub country: String,
    pub price: PriceFilter,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            only_confirmed: false,
            min_24bit: false,
            min_96k: false,
            country: "FR".into(),
            price: PriceFilter::All,
        }
    }
}

impl Filters {
    pub fn accepts(&self, r: &SearchResult) -> bool {
        if self.only_confirmed && !r.quality.confirmed_flac() {
            return false;
        }
        // Пороги требуют известных значений: «не указано» не проходит строгий фильтр.
        if self.min_24bit && r.quality.bits.is_none_or(|b| b < 24) {
            return false;
        }
        if self.min_96k && r.quality.rate.is_none_or(|x| x < 96_000) {
            return false;
        }
        if !r.country.is_empty()
            && !self.country.is_empty()
            && r.country != self.country
            && r.country != "XW"
            && r.country != "XE"
        {
            return false;
        }
        match self.price {
            PriceFilter::All => true,
            PriceFilter::Free => matches!(r.availability, Availability::Free | Availability::Local),
            PriceFilter::Paid => matches!(
                r.availability,
                Availability::Purchase | Availability::PriceUnknown | Availability::External
            ),
        }
    }
}

fn entry_rank(r: &SearchResult) -> u8 {
    match r.entry {
        Entry::DownloadPlaylist => 4,
        Entry::Album | Entry::Compilation if r.contains_query_track => 3,
        Entry::Album | Entry::Compilation => 2,
        Entry::Track => 1,
        Entry::Store => 0,
    }
}

/// Порядок: плейлист → альбом/сборник с треком и исполнителем → прочие релизы → трек → магазины;
/// внутри — подтверждённый FLAC, затем разрядность, затем частота, затем совпадение.
pub fn compare(a: &SearchResult, b: &SearchResult) -> Ordering {
    entry_rank(b)
        .cmp(&entry_rank(a))
        .then(b.quality.confirmed_flac().cmp(&a.quality.confirmed_flac()))
        .then(b.quality.bits.unwrap_or(0).cmp(&a.quality.bits.unwrap_or(0)))
        .then(b.quality.rate.unwrap_or(0).cmp(&a.quality.rate.unwrap_or(0)))
        .then(b.matched.cmp(&a.matched))
        .then(a.source.cmp(&b.source))
}

/// Объединить, отфильтровать, отсортировать и убрать дубли.
pub fn rank(mut all: Vec<SearchResult>, filters: &Filters, min_match: u32) -> Vec<SearchResult> {
    all.retain(|r| (r.entry == Entry::Store || r.matched >= min_match) && filters.accepts(r));
    all.sort_by(compare);
    let mut seen = std::collections::HashSet::new();
    all.retain(|r| seen.insert(r.dedupe_key()));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(entry: Entry, flac: Option<bool>, bits: Option<u32>, rate: Option<u32>, confirmed: bool) -> SearchResult {
        let mut x = SearchResult::new(Source::MusicBrainz, ResultKind::ReleaseLink, entry, "t", "a");
        x.quality = Quality {
            flac,
            bits,
            rate,
            confirmed,
            upsampled: false,
        };
        x.matched = 80;
        x.url = Some(format!(
            "https://musicbrainz.org/x/{:?}{:?}{:?}{}",
            entry, bits, rate, confirmed
        ));
        x
    }

    #[test]
    fn ranking_order() {
        let mut alb = r(Entry::Album, None, None, None, false);
        alb.contains_query_track = true;
        let track_hi = r(Entry::Track, Some(true), Some(24), Some(192_000), true);
        let track_cd = r(Entry::Track, Some(true), Some(16), Some(44_100), true);
        let track_unk = r(Entry::Track, None, None, None, false);
        let track_24_96 = r(Entry::Track, Some(true), Some(24), Some(96_000), true);
        let out = rank(
            vec![
                track_unk.clone(),
                track_cd.clone(),
                alb.clone(),
                track_24_96.clone(),
                track_hi.clone(),
            ],
            &Filters::default(),
            0,
        );
        assert_eq!(out, vec![alb, track_hi, track_24_96, track_cd, track_unk]);
    }

    #[test]
    fn strict_filters() {
        let unk = r(Entry::Track, None, None, None, false);
        let cd = r(Entry::Track, Some(true), Some(16), Some(44_100), true);
        let hi = r(Entry::Track, Some(true), Some(24), Some(96_000), true);
        let f = Filters {
            only_confirmed: true,
            ..Default::default()
        };
        assert!(!f.accepts(&unk) && f.accepts(&cd));
        let f = Filters {
            min_24bit: true,
            min_96k: true,
            ..Default::default()
        };
        assert!(!f.accepts(&cd) && !f.accepts(&unk) && f.accepts(&hi));
        let mut us = hi.clone();
        us.country = "US".into();
        assert!(!Filters::default().accepts(&us));
        us.country = "XW".into();
        assert!(Filters::default().accepts(&us));
        let mut free = cd.clone();
        free.availability = Availability::Free;
        let f = Filters {
            price: PriceFilter::Paid,
            ..Default::default()
        };
        assert!(!f.accepts(&free));
    }

    #[test]
    fn hires_never_from_upsampled_or_unconfirmed() {
        let mut q = Quality {
            flac: Some(true),
            bits: Some(24),
            rate: Some(192_000),
            confirmed: true,
            upsampled: true,
        };
        assert!(!q.hires());
        q.upsampled = false;
        assert!(q.hires());
        q.confirmed = false;
        assert!(!q.hires(), "данные без подтверждения не дают Hi-Res");
    }
}
