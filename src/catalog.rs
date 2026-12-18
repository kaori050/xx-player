//! Online catalog extension point for future stages.
//!
//! Stages 1–2 work entirely offline: this module defines the interface but makes
//! no network requests. Implementations must run outside the UI thread and audio callback.

#![allow(dead_code)]

use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct CatalogItem {
    pub title: String,
    pub artist: String,
    pub source: String,
}

pub trait Catalog: Send {
    fn name(&self) -> &str;
    fn search(&mut self, query: &str) -> anyhow::Result<Vec<CatalogItem>>;
    /// Download or prepare an item for local playback.
    fn fetch(&mut self, item: &CatalogItem) -> anyhow::Result<PathBuf>;
}

/// Stub: the online catalog is disabled.
pub struct Disabled;

impl Catalog for Disabled {
    fn name(&self) -> &str {
        "disabled"
    }
    fn search(&mut self, _query: &str) -> anyhow::Result<Vec<CatalogItem>> {
        Ok(Vec::new())
    }
    fn fetch(&mut self, _item: &CatalogItem) -> anyhow::Result<PathBuf> {
        anyhow::bail!("сетевой каталог не настроен")
    }
}
