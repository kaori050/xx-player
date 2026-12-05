//! Сетевой каталог — точка расширения для следующих этапов.
//!
//! Этапы 1–2 работают полностью локально: модуль задаёт интерфейс, но не делает
//! сетевых запросов. Реализация должна выполняться вне потока UI и аудио-callback.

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
    /// Скачать/подготовить элемент для локального воспроизведения.
    fn fetch(&mut self, item: &CatalogItem) -> anyhow::Result<PathBuf>;
}

/// Заглушка: сетевой каталог отключён.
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
