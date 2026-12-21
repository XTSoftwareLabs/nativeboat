//! The pages that show a tree's documents. The page that parsed the tree
//! shows its document; a window the page opens blank shows another
//! document of the same tree, which the opener's scripts build, in a page
//! of its own. The `page` natives ask the page showing the node they are
//! given, and otherwise the page of the current document, or of the one
//! the prelude chose with `useDocument`.

use super::{Page, PageOp, arg, natives_with, page::OPERATIONS};
#[allow(unused_imports)]
use crate::prelude::*;
use crate::{Object, Realm, Value};
use alloc::rc::Rc;
use core::cell::{Cell, RefCell};
use nativeboat_dom::{Dom, NodeId};

/// The natives whose first argument is the node they act on.
const NODE_FIRST: &[&str] = &[
    "bbox",
    "canvasDraw",
    "canvasRead",
    "canvasURL",
    "canvasWrite",
    "client",
    "computedStyle",
    "computedStyleValue",
    "focus",
    "misspelling",
    "openSelect",
    "rect",
    "scrollIntoView",
    "scrollSize",
    "selectText",
    "sheetRuleDeleted",
    "sheetRuleInserted",
    "sheetRules",
    "textRects",
    "textSelection",
];

/// A tree's pages, by the document each shows.
pub(crate) struct Pages {
    dom: Rc<RefCell<Dom>>,
    main: Rc<dyn Page>,
    others: RefCell<Vec<(NodeId, Rc<dyn Page>)>>,
    chosen: Cell<Option<NodeId>>,
}

impl core::fmt::Debug for Pages {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("Pages")
            .field("others", &self.others.borrow().len())
            .field("chosen", &self.chosen.get())
            .finish_non_exhaustive()
    }
}

impl Pages {
    fn new(dom: Rc<RefCell<Dom>>, main: Rc<dyn Page>) -> Pages {
        Pages {
            dom,
            main,
            others: RefCell::new(Vec::new()),
            chosen: Cell::new(None),
        }
    }

    /// The page showing the document `root`: the tree's own page for its
    /// document or one no other page shows.
    fn of_document(&self, root: NodeId) -> Rc<dyn Page> {
        self.others
            .borrow()
            .iter()
            .find(|(shown, _)| *shown == root)
            .map_or_else(|| self.main.clone(), |(_, page)| page.clone())
    }

    /// The page of the chosen document, or of the current one.
    fn current(&self) -> Rc<dyn Page> {
        let root = self
            .chosen
            .get()
            .or_else(|| self.dom.try_borrow().ok().map(|dom| dom.document()));
        root.map_or_else(|| self.main.clone(), |root| self.of_document(root))
    }

    /// The page showing the node a native's arguments start with.
    fn for_node(&self, args: &[Value]) -> Rc<dyn Page> {
        let Value::Number(number) = arg(args, 0) else {
            return self.current();
        };
        let node = NodeId(*number as u32);
        let root = self
            .dom
            .try_borrow()
            .ok()
            .and_then(|dom| dom.exists(node).then(|| dom.root_node(node, true)));
        root.map_or_else(|| self.current(), |root| self.of_document(root))
    }
}

/// The `page` natives over a tree's pages, and `useDocument(root)`, which
/// makes the page of that document the one natives without a node ask
/// until it is called with null.
fn page_natives(realm: &Realm, pages: &Rc<Pages>) -> Object {
    let object = natives_with(realm, OPERATIONS, |name, operation: PageOp| {
        let pages = pages.clone();
        let node_first = NODE_FIRST.contains(&name);
        move |realm: &mut Realm, args: &[Value]| {
            if pages.others.borrow().is_empty() {
                return operation(&*pages.main, realm, args);
            }
            let page = if node_first {
                pages.for_node(args)
            } else {
                pages.current()
            };
            operation(&*page, realm, args)
        }
    });
    let chosen = pages.clone();
    let use_document = realm.function("useDocument", 1, false, move |_, _, args| {
        chosen.chosen.set(match arg(args, 0) {
            Value::Number(number) => Some(NodeId(*number as u32)),
            _ => None,
        });
        Ok(Value::Undefined)
    });
    object.define(
        crate::Key::name("useDocument"),
        crate::Property::data(Value::Object(use_document)),
    );
    object
}

impl Realm {
    /// The `page` natives of a renderer page's tree, whose document `main`
    /// shows; other pages of the tree are added with
    /// [`Realm::show_document_page`].
    pub(super) fn install_pages(&mut self, dom: &Rc<RefCell<Dom>>, main: Rc<dyn Page>) -> Object {
        let pages = Rc::new(Pages::new(dom.clone(), main));
        let object = page_natives(self, &pages);
        self.web_pages = Some(pages);
        object
    }

    /// Makes `page` the one that shows `root`, another document of this
    /// renderer page's tree, as a window the page opened blank does.
    pub fn show_document_page(&mut self, root: NodeId, page: Rc<dyn Page>) {
        if let Some(pages) = &self.web_pages {
            let mut others = pages.others.borrow_mut();
            others.retain(|(shown, _)| *shown != root);
            others.push((root, page));
        }
    }

    /// Ends the page that shows the document `root`, whose window closed.
    pub fn hide_document_page(&mut self, root: u32) {
        let root = NodeId(root);
        if let Some(pages) = &self.web_pages {
            pages
                .others
                .borrow_mut()
                .retain(|(shown, _)| *shown != root);
            if pages.chosen.get() == Some(root) {
                pages.chosen.set(None);
            }
        }
    }
}
