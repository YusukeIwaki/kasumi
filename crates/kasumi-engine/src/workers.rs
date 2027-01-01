//! Dedicated workers (HTML §10.2): realms without a document, on the engine
//! thread like the realm that made them.

use crate::history::{Entry, History};
use crate::js::Window;
use crate::loader::{Asker, Dest, Load, Purpose, dispatch, plain};
use crate::navigation::parse_without_scripts;
use crate::net::url::{self};
use crate::runtime::{BrowsingContext, Runtime, js_string, realm};
use crate::{ContextId, ContextInfo};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

/// A dedicated worker (HTML §10.2): a realm without a document, on the
/// engine thread like the realm that made it. It is kept among the browsing
/// contexts for what it shares with them (requests, timers), and is never
/// shown as one.
pub(crate) struct Worker {
    /// The context whose document made the worker, and the realm of that
    /// document: the worker ends with it.
    pub(crate) owner: ContextId,
    pub(crate) owner_realm: Option<u64>,
    /// What the owner knows the worker by.
    pub(crate) number: u32,
    /// The script has not arrived yet. Messages wait in `inbox` until it has run.
    pub(crate) loading: bool,
    pub(crate) inbox: VecDeque<String>,
}

impl Runtime {
    /// Starts the workers scripts have made, ends the ones they have
    /// terminated or that closed themselves, and carries the messages between
    /// workers and their owners: each is a task of its own on the other side.
    pub(crate) fn run_workers(&mut self) {
        // New workers. A worker may make workers too.
        let mut started = Vec::new();
        for context in &self.contexts {
            let Some(window) = &context.window else { continue };
            let mut window = window.borrow_mut();
            let realm = context.info.realm;
            for (number, url, name) in std::mem::take(&mut window.workers.started) {
                started.push((context.info.id.clone(), realm, number, url, name));
            }
        }
        for (owner, owner_realm, number, url, name) in started {
            self.start_worker(&owner, owner_realm, number, &url, &name);
        }

        // `terminate()` ends a worker at once: what was posted to it before, and
        // what it has posted and has not been delivered, is dropped.
        let mut ended = Vec::new();
        for context in &self.contexts {
            let Some(window) = &context.window else { continue };
            let mut window = window.borrow_mut();
            for number in std::mem::take(&mut window.workers.ended) {
                window.workers.posted.retain(|(to, _)| *to != number);
                ended.push((context.info.id.clone(), number));
            }
        }
        for (owner, number) in ended {
            if let Some(index) = self.worker_index(&owner, number) {
                self.end_worker(index);
            }
        }

        // From the owners to the workers.
        let mut posted = Vec::new();
        for context in &self.contexts {
            let Some(window) = &context.window else { continue };
            let mut window = window.borrow_mut();
            for (number, message) in std::mem::take(&mut window.workers.posted) {
                posted.push((context.info.id.clone(), number, message));
            }
        }
        for (owner, number, message) in posted {
            if let Some(index) = self.worker_index(&owner, number)
                && let Some(worker) = &mut self.contexts[index].worker
            {
                worker.inbox.push_back(message);
            }
        }
        for index in 0..self.contexts.len() {
            loop {
                let context = &mut self.contexts[index];
                // A worker that has closed itself runs no more tasks.
                if context.window.as_ref().is_none_or(|window| window.borrow().workers.closed) {
                    break;
                }
                let Some(worker) = context.worker.as_mut().filter(|worker| !worker.loading) else {
                    break;
                };
                let Some(message) = worker.inbox.pop_front() else { break };
                context.fire("workerMessage", &js_string(&message));
            }
        }

        // From the workers to their owners, and the end of those that closed.
        let mut said = Vec::new();
        let mut closed = Vec::new();
        for context in &self.contexts {
            let (Some(worker), Some(window)) = (&context.worker, &context.window) else { continue };
            let mut window = window.borrow_mut();
            for (message, text) in std::mem::take(&mut window.workers.said) {
                said.push((worker.owner.clone(), worker.owner_realm, worker.number, message, text));
            }
            if window.workers.closed {
                closed.push(context.info.id.clone());
            }
        }
        for (owner, realm, number, message, text) in said {
            let Some(owner) = self.contexts.iter_mut().find(|c| c.info.id == owner) else {
                continue;
            };
            if owner.info.realm == realm {
                let kind = if message { "message" } else { "error" };
                owner.fire("workerSaid", &format!("{number}, \"{kind}\", {}", js_string(&text)));
            }
        }
        for id in closed {
            if let Some(index) = self.contexts.iter().position(|context| context.info.id == id) {
                self.end_worker(index);
            }
        }
    }

    /// Gives a new worker its realm and asks for its script.
    fn start_worker(
        &mut self,
        owner: &str,
        owner_realm: Option<u64>,
        number: u32,
        url: &str,
        name: &str,
    ) {
        let Some(owning) = self.contexts.iter().find(|context| context.info.id == owner) else {
            return;
        };
        let Some(owning_window) = owning.window.clone() else { return };
        let Ok(target) = url::parse_fetchable(url, None) else {
            if let Some(owning) = self.contexts.iter_mut().find(|c| c.info.id == owner) {
                owning.fire("workerSaid", &format!("{number}, \"failed\", \"\""));
            }
            return;
        };
        self.next_context += 1;
        self.next_realm += 1;
        let id = format!("worker-{}", self.next_context);
        let (jar, storage) = (self.jar.clone(), self.storage.clone());
        let (top_site, top_context) = {
            let window = owning_window.borrow();
            (Some(window.top_site()), window.top_context.clone())
        };
        let mut asker = Asker::resource(&owning_window.borrow(), Dest::Worker, "same-origin");
        let attended_until = owning.attended_until;
        let window = Window {
            document: parse_without_scripts(""),
            url: Some(target.clone()),
            jar,
            storage,
            top_context,
            realm: self.next_realm,
            top_site,
            ..Window::default()
        };
        let window = Rc::new(RefCell::new(window));
        let js = realm(&window);
        let info = ContextInfo {
            id: id.clone(),
            url: url.to_owned(),
            realm: Some(self.next_realm),
            parent: None,
        };
        let mut context = BrowsingContext {
            info,
            js: Some(js),
            window: Some(window),
            navigation: None,
            history: History { entries: vec![Entry::blank(self.next_realm)], index: 0 },
            pointer: (0.0, 0.0),
            buttons: Vec::new(),
            keys: Vec::new(),
            element: None,
            waking: false,
            attended_until,
            worker: Some(Worker {
                owner: owner.to_owned(),
                owner_realm,
                number,
                loading: true,
                inbox: VecDeque::new(),
            }),
        };
        context.fire("becomeWorker", &js_string(name));
        self.contexts.push(context);
        let request =
            dispatch(&mut self.client, &self.jar, &mut asker, "GET", &target, plain(), &[]);
        self.fetches.insert(request, Load::new(id, Purpose::WorkerScript, target, "GET", asker));
    }

    /// Where the worker that `owner` knows by `number` is among the contexts.
    pub(crate) fn worker_index(&self, owner: &str, number: u32) -> Option<usize> {
        self.contexts.iter().position(|context| {
            let worker = context.worker.as_ref();
            worker.is_some_and(|worker| worker.owner == owner && worker.number == number)
        })
    }

    /// Ends the worker at `index`, and the workers it made.
    pub(crate) fn end_worker(&mut self, index: usize) {
        let id = self.contexts[index].info.id.clone();
        self.end_workers_of(&id);
        let Some(index) = self.contexts.iter().position(|context| context.info.id == id) else {
            return;
        };
        self.cancel_fetches(&id);
        self.contexts.remove(index);
    }

    /// Ends the workers that the document of a context has made.
    pub(crate) fn end_workers_of(&mut self, id: &str) {
        let owned = |context: &BrowsingContext| {
            context.worker.as_ref().is_some_and(|worker| worker.owner == id)
        };
        while let Some(index) = self.contexts.iter().position(owned) {
            self.end_worker(index);
        }
    }
}
