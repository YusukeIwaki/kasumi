//! The session history as the scripts of a document see and change it
//! (HTML §7.4 Navigation and session history). The history itself outlives
//! documents and lives in the event loop; a page has a view of it, and tells
//! the loop what its scripts did.

use super::Page;
use crate::net::url::{self, Url};

/// What a document knows of the session history.
pub(crate) struct HistoryView {
    /// The position of the entry the document is shown for.
    pub index: usize,
    /// `history.length`.
    pub length: usize,
    /// The state of the current entry, as the prelude serialized it.
    pub state: Option<String>,
}

impl Default for HistoryView {
    fn default() -> Self {
        HistoryView { index: 0, length: 1, state: None }
    }
}

/// Something scripts did to the history. Unless it says otherwise, the page
/// shows the result already; the event loop brings the history up to date
/// and tells whoever listens.
pub(crate) enum Move {
    /// `history.pushState` or `replaceState`.
    State { replace: bool, url: Option<Url>, state: Option<String> },
    /// A navigation to a fragment of the document.
    Fragment { replace: bool, from: String, to: Url },
    /// `history.go`: not carried out yet. 0 reloads the document.
    Go(i64),
}

impl Page {
    /// Whether `target` is the document's own URL but for its fragment, so
    /// that navigating there loads nothing (HTML §7.4.2.2 "navigate", step 15).
    pub fn is_fragment_of_document(&self, target: &Url) -> bool {
        let document = self.url.as_ref();
        target.fragment().is_some()
            && document.is_some_and(|url| url.without_fragment() == target.without_fragment())
    }

    /// Navigates to a fragment of the document. Where the URL does not change
    /// at all the entry is replaced, as in Chromium.
    pub fn go_to_fragment(&mut self, target: Url, replace: bool) {
        let from = self.href();
        let replace = replace || from == target.href;
        if !replace {
            self.history.index += 1;
            self.history.length = self.history.index + 1;
        }
        self.history.state = None;
        self.url = Some(target.clone());
        self.moves.push(Move::Fragment { replace, from, to: target });
    }

    /// `history.pushState` and `replaceState` (HTML §7.2.5 "shared history
    /// push/replace state steps"). The error is the exception to throw.
    pub fn set_state(
        &mut self,
        state: Option<String>,
        reference: Option<&str>,
        replace: bool,
    ) -> Result<(), String> {
        let refused = |reference: &str| {
            let method = if replace { "replaceState" } else { "pushState" };
            format!(
                "SecurityError: Failed to execute '{method}' on 'History': A history state \
                 object with URL '{reference}' cannot be created in a document with origin \
                 '{}' and URL '{}'.",
                self.url.as_ref().map_or("null".to_owned(), Url::origin),
                self.href(),
            )
        };
        let target = match reference {
            None => self.url.clone(),
            Some(reference) => {
                let target =
                    url::parse(reference, self.url.as_ref()).map_err(|_| refused(reference))?;
                // Only the path, the query and the fragment may differ.
                if self.url.as_ref().is_none_or(|url| url.origin() != target.origin()) {
                    return Err(refused(&target.href));
                }
                Some(target)
            }
        };
        if !replace {
            self.history.index += 1;
            self.history.length = self.history.index + 1;
        }
        self.history.state = state.clone();
        self.url = target.clone();
        self.moves.push(Move::State { replace, url: target, state });
        Ok(())
    }
}
