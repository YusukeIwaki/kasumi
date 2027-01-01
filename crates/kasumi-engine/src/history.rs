//! The session history of a browsing context (HTML §7.4.1), and moving in it.
//! What scripts see of it is in `js::history`.

use crate::js::{self, HistoryView, Move};
use crate::navigation::{Handling, Target};
use crate::net::url::Url;
use crate::runtime::{NavigationReply, Runtime, js_string};
use crate::{EngineError, Event, HistoryInfo, NavigationWait, Result};
use std::time::SystemTime;

/// The session history of a context (HTML §7.4.1): the documents it has
/// shown, and the entries scripts have added to them. A document is not kept
/// when the context leaves it; going back fetches it again.
pub(crate) struct History {
    pub(crate) entries: Vec<Entry>,
    /// The entry the context shows.
    pub(crate) index: usize,
}

pub(crate) struct Entry {
    pub(crate) position: js::Position,
    /// `None`: about:blank.
    pub(crate) url: Option<Url>,
    /// What `history.pushState` stored, as the prelude serialized it.
    pub(crate) state: Option<String>,
    /// Entries with the same number belong to one document: moving between
    /// them loads nothing.
    pub(crate) document: u64,
}

impl Entry {
    /// The entry of the blank document a context shows first.
    pub(crate) fn blank(document: u64) -> Entry {
        Entry { position: js::Position::default(), url: None, state: None, document }
    }

    pub(crate) fn href(&self) -> String {
        self.url.as_ref().map_or("about:blank".to_owned(), |url| url.href.clone())
    }
}

impl History {
    pub(crate) fn current(&self) -> &Entry {
        &self.entries[self.index]
    }

    /// Adds an entry after the current one, in place of what was ahead.
    pub(crate) fn push(&mut self, entry: Entry) {
        self.entries.truncate(self.index + 1);
        self.entries.push(entry);
        self.index += 1;
    }

    pub(crate) fn view(&self) -> HistoryView {
        HistoryView {
            index: self.index,
            length: self.entries.len(),
            manual: self.current().position.manual,
            state: self.current().state.clone(),
        }
    }
}

impl Runtime {
    /// Fetches the document of the history entry at `index` again and shows
    /// it for that entry.
    pub(crate) fn revisit(
        &mut self,
        id: &str,
        index: usize,
        wait: NavigationWait,
        reply: NavigationReply,
    ) {
        let Ok(context) = self.context(id) else { return };
        let target = match &context.history.entries[index].url {
            Some(url) => Target::Fetch(url.clone()),
            None => Target::Inline { url: "about:blank".into(), base: None, source: String::new() },
        };
        self.start_navigation(id, target, Handling::Traverse(index), wait, reply);
    }

    /// Moves `delta` entries through the context's history.
    pub(crate) fn traverse(&mut self, id: &str, delta: i64) -> Result<()> {
        let (context, window) = self.shown(id)?;
        let history = &mut context.history;
        let index = (history.index as i64)
            .checked_add(delta)
            .filter(|index| (0..history.entries.len() as i64).contains(index));
        let Some(index) = index.map(|index| index as usize) else {
            return Err(EngineError::NoSuchHistoryEntry(delta));
        };
        if delta == 0 {
            return Ok(());
        }
        if history.entries[index].document != history.current().document {
            self.revisit(id, index, NavigationWait::Started, Box::new(|_| {}));
            return Ok(());
        }
        history.entries[history.index].position = window.borrow().position();
        let position = history.entries[index].position;
        // Another entry of the same document: it stays, and is told.
        history.index = index;
        let entry = history.current();
        let (url, state) = (entry.url.clone(), entry.state.clone());
        let view = history.view();
        let from = {
            let mut window = window.borrow_mut();
            let from = window.href();
            window.url = url;
            window.history = view;
            from
        };
        let to = context.history.current().href();
        context.info.url = to.clone();
        let info = self.next_navigation_info(id, &to);
        self.emit(Event::FragmentNavigated(info));
        self.traversed(id, state.as_deref(), &from, &to);
        window.borrow_mut().restore_position(position);
        Ok(())
    }

    /// Tells the context's document that it is shown for another entry of
    /// the history now (`popstate`, `hashchange`).
    pub(crate) fn traversed(&mut self, id: &str, state: Option<&str>, from: &str, to: &str) {
        let Ok(context) = self.context(id) else { return };
        let state = state.map_or("null".to_owned(), js_string);
        context.fire("traversed", &format!("{state}, {}, {}", js_string(from), js_string(to)));
    }

    /// Brings the context's history up to date with what a script of its
    /// document did.
    pub(crate) fn record(&mut self, id: &str, step: Move) {
        match step {
            Move::State { saved, replace, url, state } => {
                let Ok(context) = self.context(id) else { return };
                let document = context.history.current().document;
                context.history.entries[context.history.index].position = saved;
                let entry = Entry { position: saved, url, state, document };
                let href = entry.href();
                match replace {
                    true => context.history.entries[context.history.index] = entry,
                    false => context.history.push(entry),
                }
                context.info.url = href.clone();
                let info = HistoryInfo { context: id.to_owned(), url: href, at: SystemTime::now() };
                self.emit(Event::HistoryUpdated(info));
            }
            Move::Fragment { replace, from, to, saved } => {
                self.fragment_navigated(id, replace, &from, to, saved);
            }
            Move::Go(0) => {
                let Ok(context) = self.context(id) else { return };
                let index = context.history.index;
                self.revisit(id, index, NavigationWait::Started, Box::new(|_| {}));
            }
            // Beyond the ends of the history there is nowhere to go.
            Move::Go(delta) => {
                let _ = self.traverse(id, delta);
            }
        }
    }
}
