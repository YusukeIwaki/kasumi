//! Web storage (HTML §12.2): `localStorage` and `sessionStorage`.
//!
//! Kept in memory, for as long as the engine runs. All documents share one
//! [`WebStorage`]; which of its areas a document sees is decided here, from
//! the document's origin and the top-level browsing context it is shown in.

use std::collections::HashMap;

use crate::net::url::Url;

/// How much an area holds at most, in UTF-16 code units of keys and values.
/// Chromium's limit is 10 MB, at two bytes a unit.
const QUOTA: usize = 5 * 1024 * 1024;

/// Which area: the top-level browsing context for `sessionStorage` (`None` for `localStorage`), and
/// the origin.
type AreaKey = (Option<String>, String);

/// A change that the other documents with the same area are told about with
/// a `storage` event (HTML §12.2.1 "broadcast").
pub(crate) struct Change {
    pub top_context: Option<String>,
    pub origin: String,
    /// The realm of the document that made the change. It is not told.
    pub source: u64,
    /// `None` when the area was cleared.
    pub key: Option<String>,
    pub old: Option<String>,
    pub new: Option<String>,
    /// The address of the document that made the change.
    pub url: String,
}

#[derive(Default)]
pub(crate) struct WebStorage {
    /// The items of each area, in the order they were first set.
    areas: HashMap<AreaKey, Vec<(String, String)>>,
    /// The changes that the event loop has not broadcast yet.
    pub changes: Vec<Change>,
}

/// The document as storage sees it.
pub(crate) struct Owner<'a> {
    pub url: Option<&'a Url>,
    /// The top-level context the document is shown in.
    pub top_context: &'a str,
    pub realm: u64,
}

impl Owner<'_> {
    /// The area of the document, or the error scripts get: a document whose
    /// origin is opaque has no storage (HTML §12.2.2, §12.2.3).
    fn area(&self, session: bool) -> Result<AreaKey, String> {
        match self.url.filter(|url| matches!(url.scheme(), "http" | "https")) {
            Some(url) => Ok((session.then(|| self.top_context.to_owned()), url.origin())),
            None => Err("SecurityError: storage is not available to this document".into()),
        }
    }
}

impl WebStorage {
    pub fn length(&self, owner: &Owner, session: bool) -> Result<usize, String> {
        Ok(self.areas.get(&owner.area(session)?).map_or(0, Vec::len))
    }

    pub fn key(&self, owner: &Owner, session: bool, index: usize) -> Result<Option<&str>, String> {
        let items = self.areas.get(&owner.area(session)?);
        Ok(items.and_then(|items| items.get(index)).map(|(key, _)| key.as_str()))
    }

    pub fn get(&self, owner: &Owner, session: bool, key: &str) -> Result<Option<&str>, String> {
        let items = self.areas.get(&owner.area(session)?);
        Ok(items
            .and_then(|items| items.iter().find(|(name, _)| name == key))
            .map(|(_, value)| value.as_str()))
    }

    pub fn set(
        &mut self,
        owner: &Owner,
        session: bool,
        key: &str,
        value: &str,
    ) -> Result<(), String> {
        let area = owner.area(session)?;
        let items = self.areas.entry(area.clone()).or_default();
        let units = |text: &str| text.encode_utf16().count();
        let position = items.iter().position(|(name, _)| name == key);
        let used: usize = items.iter().map(|(name, value)| units(name) + units(value)).sum();
        let freed = position.map_or(0, |index| units(key) + units(&items[index].1));
        if used - freed + units(key) + units(value) > QUOTA {
            return Err("QuotaExceededError: the storage area is full".into());
        }
        let old = match position {
            Some(index) if items[index].1 == value => return Ok(()),
            Some(index) => Some(std::mem::replace(&mut items[index].1, value.to_owned())),
            None => {
                items.push((key.to_owned(), value.to_owned()));
                None
            }
        };
        self.changed(owner, area, Some(key), old, Some(value.to_owned()));
        Ok(())
    }

    pub fn remove(&mut self, owner: &Owner, session: bool, key: &str) -> Result<(), String> {
        let area = owner.area(session)?;
        let Some(items) = self.areas.get_mut(&area) else { return Ok(()) };
        if let Some(index) = items.iter().position(|(name, _)| name == key) {
            let (_, old) = items.remove(index);
            self.changed(owner, area, Some(key), Some(old), None);
        }
        Ok(())
    }

    pub fn clear(&mut self, owner: &Owner, session: bool) -> Result<(), String> {
        let area = owner.area(session)?;
        if self.areas.remove(&area).is_some_and(|items| !items.is_empty()) {
            self.changed(owner, area, None, None, None);
        }
        Ok(())
    }

    /// Forgets the session storage of a top-level browsing context that has
    /// been closed.
    pub fn close_top_context(&mut self, top_context: &str) {
        self.areas.retain(|(owner, _), _| owner.as_deref() != Some(top_context));
    }

    fn changed(
        &mut self,
        owner: &Owner,
        (top_context, origin): AreaKey,
        key: Option<&str>,
        old: Option<String>,
        new: Option<String>,
    ) {
        let url = owner.url.map(|url| url.href.clone()).unwrap_or_default();
        let key = key.map(str::to_owned);
        self.changes.push(Change { top_context, origin, source: owner.realm, key, old, new, url });
    }
}
