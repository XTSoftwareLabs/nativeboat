//! A page shown in a native window. Pointer, wheel, keyboard and
//! input-method input of the window become DOM events of the page's realm,
//! as the prelude's renderer interface (`host.web`) defines them, and the
//! page's scene updates the window's surfaces, controls and caret.

use crate::{DocumentPage, RenderState};
use alloc::{boxed::Box, rc::Rc, string::String, vec::Vec};
use core::cell::{Cell, RefCell};
use core::ffi::c_void;
use core::time::Duration;
use nativeboat_css::types::Cursor;
use nativeboat_dom::{Dom, NodeId};
use nativeboat_ir::{NativeTree, diff};
use nativeboat_layout::Scene;
use nativeboat_layout::resize::Resizing;
use nativeboat_layout::scrollbars::Dragging;
use nativeboat_native::web::Page;
use nativeboat_native::{Key, Property, Realm, Value};
use nativeboat_win32::{
    CompositionKind, ControlEvent, Event, FileDragKind, Handler, MenuItem, MenuKind, Modifiers,
    PointerKind, WindowId,
};

/// Where the pointer last was over a page, in CSS pixels at the zoom they
/// were taken at, with the buttons and modifiers held then.
#[derive(Clone, Copy)]
struct Pointed {
    x: f32,
    y: f32,
    buttons: u16,
    modifiers: Modifiers,
    zoom: f32,
}

/// A page and the native window that shows it.
pub struct PageWindow {
    page: Rc<DocumentPage>,
    realm: *mut Realm,
    window: WindowId,
    painted: RefCell<Option<Rc<Scene>>>,
    /// The page state, window size and root scrollbars' room the last
    /// rendering showed.
    rendered: Cell<Option<(RenderState, [f32; 4])>>,
    /// The target, button and click count of the last press.
    pressed: Cell<Option<(Option<NodeId>, i16, u32)>>,
    /// Where the pointer last was over the page; none once it left.
    pointed: Cell<Option<Pointed>>,
    /// The drag of a resize grip under way.
    resizing: Cell<Option<Resizing>>,
    /// Whether a scrollbar the page paints is pressed, and the drag of its
    /// thumb.
    scrollbar: Cell<Option<Option<Dragging>>>,
    /// When an arrow button or track held down on a scrollbar the page
    /// paints scrolls again, and where the pointer is.
    holding: Cell<Option<(f64, (f32, f32))>>,
    cursor: Cell<Cursor>,
    /// Whether the page's realm is running, so input waits.
    busy: Cell<bool>,
    queued: RefCell<Vec<Event>>,
    /// Whether input is reported on standard error, with
    /// `NATIVEBOAT_TRACE_INPUT` set.
    traced: bool,
    /// Where `NATIVEBOAT_DUMP_PAGE` asks for the page's description.
    dump: Option<alloc::string::String>,
    /// The revision and time of the last description written.
    dumped: Cell<Option<((u64, u64), f64)>>,
    /// When memory was last reported, with `NATIVEBOAT_TRACE_MEMORY` set.
    memory_reported: Cell<Option<f64>>,
    /// How many nodes the document's tree had when unreachable ones were
    /// last emptied.
    released_at: Cell<usize>,
    /// The viewport the page last learned of from rendering.
    rendered_viewport: Cell<Option<(f32, f32)>>,
    /// The page revision its observers last looked at.
    observed: Cell<Option<(u64, u64)>>,
    /// The frames the page's `<iframe>` elements show, each in a window of
    /// its own inside this one.
    frames: RefCell<Vec<(NodeId, Rc<PageWindow>)>>,
    /// The window of the page whose frame this is.
    parent: Option<alloc::rc::Weak<PageWindow>>,
    /// For a frame, what its page paints above it, relative to its box,
    /// as the page last rendered; and the region its window last showed.
    covers: RefCell<Covers>,
    /// For a frame, where the page it is in places it.
    placed: Cell<Option<(f32, f32, f32, f32)>>,
    /// The frame whose `<iframe>` element the pointer last reached this
    /// window over, where the frame's window shows nothing, and whether a
    /// press began there: the frame takes that input.
    frame_pointer: Cell<Option<(NodeId, bool)>>,
}

/// The overlap of two rectangles given as `(x, y, width, height)`.
fn overlap_area(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> Option<(f32, f32, f32, f32)> {
    let (left, top) = (a.0.max(b.0), a.1.max(b.1));
    let (right, bottom) = ((a.0 + a.2).min(b.0 + b.2), (a.1 + a.3).min(b.1 + b.3));
    (right > left && bottom > top).then_some((left, top, right - left, bottom - top))
}

/// What a page paints above a frame, relative to the frame's box, the part
/// of its box the clips around it show, and the
/// region the frame's window last showed, as traced.
type Covers = (
    Vec<(f32, f32, f32, f32)>,
    Option<(f32, f32, f32, f32)>,
    Option<String>,
);

/// Every page's window and frame's window, so that a frame finds the page
/// it is in and input finds the window it arrived at.
struct Registry(RefCell<Vec<alloc::rc::Weak<PageWindow>>>);

/// A frame whose page's window does not exist yet, as for the `<iframe>`
/// elements of a page's HTML, which start while its scripts first run:
/// the page's realm, the element, the frame's page and its realm.
type Pending = (*mut Realm, u32, Rc<DocumentPage>, *mut Realm);

struct PendingFrames(RefCell<Vec<Pending>>);

// SAFETY: as for `Registry`.
unsafe impl Sync for PendingFrames {}

static PENDING: PendingFrames = PendingFrames(RefCell::new(Vec::new()));

// SAFETY: page windows are made and used only on the thread that runs the
// application's windows, which alone touches the registry.
unsafe impl Sync for Registry {}

static WINDOWS: Registry = Registry(RefCell::new(Vec::new()));

fn registered(found: impl Fn(&PageWindow) -> bool) -> Option<Rc<PageWindow>> {
    let windows = WINDOWS.0.borrow();
    windows
        .iter()
        .filter_map(alloc::rc::Weak::upgrade)
        .find(|window| found(window))
}

fn register(window: &Rc<PageWindow>) {
    {
        let mut windows = WINDOWS.0.borrow_mut();
        windows.retain(|known| known.strong_count() > 0);
        windows.push(Rc::downgrade(window));
    }
    // Frames that started before this window existed now show in it.
    let waiting: Vec<Pending> = {
        let mut pending = PENDING.0.borrow_mut();
        let (mine, others) = core::mem::take(&mut *pending)
            .into_iter()
            .partition(|(parent, node, ..)| *parent == window.realm && window.shows(NodeId(*node)));
        *pending = others;
        mine
    };
    for (_, node, page, realm) in waiting {
        show_frame(window, node, page, realm);
    }
    // So do the blank windows its page opened before.
    if window.page.root() == Dom::DOCUMENT {
        let blanks: Vec<WaitingBlank> = {
            let mut waiting = WAITING_BLANKS.0.borrow_mut();
            let (mine, others) = core::mem::take(&mut *waiting)
                .into_iter()
                .partition(|(opener, ..)| *opener == window.realm);
            *waiting = others;
            mine
        };
        for (_, root, hwnd, measurer) in blanks {
            // SAFETY: `open_blank_page`'s caller keeps the window live and
            // the realm valid.
            unsafe { show_blank_page(window, root, hwnd, measurer) };
        }
    }
}

fn show_frame(host: &Rc<PageWindow>, node: u32, page: Rc<DocumentPage>, realm: *mut Realm) {
    let Ok(window) = nativeboat_win32::create_child(host.window) else {
        return;
    };
    page.attach_window(window);
    let frame = Rc::new(PageWindow::new(
        page,
        realm,
        window,
        Some(Rc::downgrade(host)),
    ));
    frame.busy.set(host.busy.get());
    register(&frame);
    host.frames.borrow_mut().push((NodeId(node), frame));
}

/// Shows a frame's page, whose scripts run in `realm`, in a window inside
/// the window of the page whose realm is `parent`, at the box of that
/// page's `<iframe>` element `node`.
///
/// # Safety
/// `realm` must stay valid until [`detach_frame`] is called with it.
pub unsafe fn attach_frame(
    parent: *mut Realm,
    node: u32,
    page: Rc<DocumentPage>,
    realm: *mut Realm,
) {
    match registered(|window| window.realm == parent && window.shows(NodeId(node))) {
        Some(host) => show_frame(&host, node, page, realm),
        None => PENDING.0.borrow_mut().push((parent, node, page, realm)),
    }
}

/// Pages of windows that pages opened blank, for the host to keep with
/// its windows: the native window, its page and the page's window.
type BlankPage = (usize, Rc<DocumentPage>, Rc<PageWindow>);

struct BlankPages(RefCell<Vec<BlankPage>>);

// SAFETY: as for the registry.
unsafe impl Sync for BlankPages {}

static BLANK_PAGES: BlankPages = BlankPages(RefCell::new(Vec::new()));

/// A blank window waiting for its opener's page window: the opener's
/// realm, the document, the native window and its text measurer.
type WaitingBlank = (
    *mut Realm,
    NodeId,
    usize,
    Rc<dyn nativeboat_layout::TextMeasurer>,
);

struct WaitingBlanks(RefCell<Vec<WaitingBlank>>);

// SAFETY: as for the registry.
unsafe impl Sync for WaitingBlanks {}

static WAITING_BLANKS: WaitingBlanks = WaitingBlanks(RefCell::new(Vec::new()));

/// Shows `root`, a document of the tree of the page whose realm is
/// `opener`, in the native window `hwnd`, which the page opened blank and
/// builds from its realm: a page of the same tree, at the opener's URL, with
/// the style sheets the opener's scripts imported (which a page copies
/// into a window it builds), whose input reaches the opener's realm.
/// [`take_blank_pages`] gives the host the page, at once or, for a page
/// whose own window does not show it yet (its first scripts open the
/// window), once it does.
///
/// # Safety
/// `opener` must stay valid while the window is open, and `hwnd` must be a
/// live top-level window of this thread.
pub unsafe fn open_blank_page(
    opener: *mut Realm,
    root: u32,
    hwnd: usize,
    measurer: Rc<dyn nativeboat_layout::TextMeasurer>,
) {
    let root = NodeId(root);
    match registered(|window| window.realm == opener && window.page.root() == Dom::DOCUMENT) {
        // SAFETY: guaranteed by the caller.
        Some(host) => unsafe { show_blank_page(&host, root, hwnd, measurer) },
        None => WAITING_BLANKS
            .0
            .borrow_mut()
            .push((opener, root, hwnd, measurer)),
    }
}

/// Makes the page of a blank window of the page `host` shows.
///
/// # Safety
/// As [`open_blank_page`].
unsafe fn show_blank_page(
    host: &PageWindow,
    root: NodeId,
    hwnd: usize,
    measurer: Rc<dyn nativeboat_layout::TextMeasurer>,
) {
    let Some(document) = host.page.document() else {
        return;
    };
    let viewport = nativeboat_native::app_host::client_size(
        nativeboat_native::app_host::Window::from_raw(hwnd),
    )
    .unwrap_or((800.0, 600.0));
    let page = Rc::new(DocumentPage::new(
        Rc::new(nativeboat_native::web::BlankPage {
            url: host.page.url(),
            viewport,
        }),
        measurer,
    ));
    page.set_document(document);
    page.set_reduced_motion(nativeboat_native::app_host::prefers_reduced_motion());
    page.set_root(root);
    page.extend_stylesheets(host.page.stylesheets());
    let opener = host.realm;
    // SAFETY: guaranteed by the caller.
    unsafe { (*opener).show_document_page(root, page.clone()) };
    // SAFETY: guaranteed by the caller.
    let Ok(window) = (unsafe { PageWindow::adopt(page.clone(), opener, hwnd as *mut c_void) })
    else {
        // SAFETY: as above.
        unsafe { (*opener).hide_document_page(root.0) };
        return;
    };
    BLANK_PAGES
        .0
        .borrow_mut()
        .push((hwnd, page, Rc::new(window)));
}

/// Forgets the blank windows of the page whose realm is `opener`, which
/// ends, that wait for its window.
pub fn forget_blank_pages(opener: *mut Realm) {
    WAITING_BLANKS
        .0
        .borrow_mut()
        .retain(|(waiting, ..)| *waiting != opener);
    BLANK_PAGES
        .0
        .borrow_mut()
        .retain(|(_, _, window)| window.realm != opener);
}

/// Whether the page a native window shows may unload, as its
/// `beforeunload` decides: true for a window without a page, or whose page
/// is running.
pub fn before_unload(window: usize) -> bool {
    let Some(page) = registered(|page| {
        nativeboat_win32::hwnd(page.window).is_some_and(|hwnd| hwnd as usize == window)
    }) else {
        return true;
    };
    if page.busy.get() {
        return true;
    }
    page.busy.set(true);
    // SAFETY: as in `run`.
    let realm = unsafe { &mut *page.realm };
    // A page without the Web APIs, or that throws, lets the window close.
    let allowed = match page
        .page
        .in_own_document(|| realm.web_call("beforeUnload", &[]))
    {
        Ok(Value::Undefined) | Err(_) => true,
        Ok(allowed) => nativeboat_native::ops::to_boolean(&allowed),
    };
    page.busy.set(false);
    page.flush();
    allowed
}

/// The pages [`open_blank_page`] made since the last call.
pub fn take_blank_pages() -> Vec<BlankPage> {
    core::mem::take(&mut *BLANK_PAGES.0.borrow_mut())
}

/// Ends the window of the frame whose realm is `realm`, and those of its
/// own frames, before the realm goes away.
pub fn detach_frame(realm: *mut Realm) {
    PENDING
        .0
        .borrow_mut()
        .retain(|(_, _, _, waiting)| *waiting != realm);
    let Some(frame) = registered(|window| window.realm == realm) else {
        return;
    };
    if let Some(host) = frame.parent.as_ref().and_then(alloc::rc::Weak::upgrade) {
        host.frames
            .borrow_mut()
            .retain(|(_, known)| !Rc::ptr_eq(known, &frame));
    }
    frame.close_frames();
}

impl PageWindow {
    /// Whether this window's page shows the document of `node`.
    fn shows(&self, node: NodeId) -> bool {
        let root = self.page.root();
        let Some(document) = self.page.document() else {
            return root == Dom::DOCUMENT;
        };
        document.try_borrow().map_or(root == Dom::DOCUMENT, |dom| {
            !dom.exists(node) || dom.root_node(node, true) == root
        })
    }

    /// Shows `page`, whose scripts run in `realm`, in the native window
    /// `hwnd`, which another host created and keeps.
    ///
    /// # Safety
    /// `realm` must stay valid for the life of the returned window, and be
    /// used by others only within [`PageWindow::run`]; `hwnd` must be a live
    /// top-level window of this thread.
    pub unsafe fn adopt(
        page: Rc<DocumentPage>,
        realm: *mut Realm,
        hwnd: *mut c_void,
    ) -> Result<PageWindow, nativeboat_win32::Error> {
        // SAFETY: the caller's window is live and kept by its host.
        let window = unsafe { nativeboat_win32::adopt(hwnd) }?;
        page.attach_window(window);
        page.set_transparent(nativeboat_win32::is_transparent(window));
        let window = PageWindow::new(page, realm, window, None);
        // The page's first scripts, which run before its first frame, see
        // the window controls overlay: VS Code marks its title bar's
        // controls by `navigator.windowControlsOverlay.visible` once.
        window.update_titlebar_area();
        Ok(window)
    }

    fn new(
        page: Rc<DocumentPage>,
        realm: *mut Realm,
        window: WindowId,
        parent: Option<alloc::rc::Weak<PageWindow>>,
    ) -> PageWindow {
        let dump = nativeboat_native::platform::environment_value(&nativeboat_native::JsStr::from(
            "NATIVEBOAT_DUMP_PAGE",
        ))
        .map(|path| path.to_rust_lossy())
        .map(|path| match parent {
            Some(_) => frame_dump_path(&path),
            // A window a page opened describes its own document.
            None if page.root() != Dom::DOCUMENT => window_dump_path(&path),
            None => path,
        });
        PageWindow {
            page,
            realm,
            window,
            painted: RefCell::new(None),
            rendered: Cell::new(None),
            pressed: Cell::new(None),
            resizing: Cell::new(None),
            scrollbar: Cell::new(None),
            holding: Cell::new(None),
            pointed: Cell::new(None),
            cursor: Cell::new(Cursor::Auto),
            busy: Cell::new(false),
            queued: RefCell::new(Vec::new()),
            traced: nativeboat_native::platform::environment_value(
                &nativeboat_native::JsStr::from("NATIVEBOAT_TRACE_INPUT"),
            )
            .is_some(),
            dump,
            dumped: Cell::new(None),
            rendered_viewport: Cell::new(None),
            observed: Cell::new(None),
            memory_reported: Cell::new(
                nativeboat_native::platform::environment_value(&nativeboat_native::JsStr::from(
                    "NATIVEBOAT_TRACE_MEMORY",
                ))
                .map(|_| f64::MIN),
            ),
            released_at: Cell::new(0),
            frames: RefCell::new(Vec::new()),
            parent,
            covers: RefCell::new((Vec::new(), None, None)),
            placed: Cell::new(None),
            frame_pointer: Cell::new(None),
        }
    }

    /// Destroys the windows of this frame and of its frames.
    fn close_frames(&self) {
        for (_, frame) in core::mem::take(&mut *self.frames.borrow_mut()) {
            frame.close_frames();
        }
        if self.parent.is_some() {
            nativeboat_win32::destroy(self.window);
        }
    }

    /// The native window.
    pub fn id(&self) -> WindowId {
        self.window
    }

    /// The page.
    pub fn page(&self) -> &Rc<DocumentPage> {
        &self.page
    }

    /// Runs the page's realm; input that arrives meanwhile, from message
    /// loops that run inside it, is delivered afterwards.
    pub fn run<R>(&self, work: impl FnOnce(&mut Realm) -> R) -> R {
        self.enter();
        // SAFETY: `adopt`'s contract keeps the realm valid and unaliased.
        let result = work(unsafe { &mut *self.realm });
        self.leave();
        result
    }

    /// Marks the page's realm as running: input waits until [`leave`].
    ///
    /// [`leave`]: PageWindow::leave
    pub fn enter(&self) {
        self.busy.set(true);
        for (_, frame) in self.frames.borrow().iter() {
            frame.enter();
        }
    }

    /// Ends [`enter`] and delivers the input that waited.
    ///
    /// [`enter`]: PageWindow::enter
    pub fn leave(&self) {
        self.busy.set(false);
        self.flush();
        let frames: Vec<_> = self
            .frames
            .borrow()
            .iter()
            .map(|(_, frame)| frame.clone())
            .collect();
        for frame in frames {
            frame.leave();
        }
    }

    /// Delivers the input that waited for the realm.
    /// The frame the page's `<iframe>` element `node` shows took the
    /// keyboard focus, so the element becomes the page's focused one.
    fn frame_focused(&self, node: NodeId) {
        // A page that is running keeps the focus it moves to.
        if self.busy.get() {
            return;
        }
        self.busy.set(true);
        self.call("focusFrame", &[Value::Number(f64::from(node.0))]);
        self.busy.set(false);
        self.flush();
    }

    fn flush(&self) {
        loop {
            let queued = core::mem::take(&mut *self.queued.borrow_mut());
            if queued.is_empty() {
                return;
            }
            for event in queued {
                self.handle(&event);
            }
        }
    }

    /// The zoom the window's host asks for its page.
    fn host_zoom(&self) -> f32 {
        // A frame shows at its page's zoom.
        if let Some(host) = self.parent.as_ref().and_then(alloc::rc::Weak::upgrade) {
            return host.host_zoom();
        }
        nativeboat_win32::hwnd(self.window).map_or(1.0, |hwnd| {
            nativeboat_native::app_host::zoom(nativeboat_native::app_host::Window::from_raw(
                hwnd as usize,
            )) as f32
        })
    }

    /// Tells the page the part of the title bar the window's caption buttons
    /// leave it, in CSS pixels, while they show over it; frames have none.
    fn update_titlebar_area(&self) {
        if self.parent.is_some() {
            return;
        }
        let area = nativeboat_win32::hwnd(self.window).and_then(|hwnd| {
            nativeboat_native::app_host::titlebar_area(
                nativeboat_native::app_host::Window::from_raw(hwnd as usize),
            )
        });
        let zoom = self.host_zoom();
        self.page
            .set_titlebar_area(area.map(|area| area.map(|value| value / zoom)));
    }

    /// The window's client size and the room its root scrollbars take.
    fn size(&self) -> [f32; 4] {
        let (width, height) = nativeboat_win32::client_size(self.window);
        let (across, down) = nativeboat_win32::scrollbar_room(self.window);
        [width, height, across, down]
    }

    /// Scrolls again for an arrow button or track held down once its delay
    /// passed, as Chromium's scrollbars repeat their presses.
    fn repeat_scrollbar(&self, now: f64) {
        let Some((at, (x, y))) = self.holding.get() else {
            return;
        };
        if now < at {
            return;
        }
        let held = self.page.repeat_scrollbar(x, y);
        let next = now + f64::from(nativeboat_ir::scrollbar::REPEAT_DELAYS[1]);
        self.holding.set(held.then_some((next, (x, y))));
    }

    /// Brings the window up to date with the page.
    pub fn render(&self) {
        // A frame's animation frames run as it renders, as the host runs
        // its pages' before they render.
        if self.parent.is_some() && !self.busy.get() && self.has_animation_frames() {
            self.run(|realm| {
                if let Err(thrown) = realm.web_call("frame", &[]) {
                    realm.queue_host_error(thrown);
                }
            });
        }
        let now = nativeboat_native::platform::now();
        self.repeat_scrollbar(now);
        self.page.advance_frame(now);
        let zoom = self.host_zoom();
        if zoom != nativeboat_win32::zoom(self.window) {
            nativeboat_win32::set_zoom(self.window, zoom);
            // What is under a still pointer changes with the zoom.
            self.observed.set(None);
        }
        self.page.set_scale(nativeboat_win32::scale(self.window));
        let size = self.size();
        if size[0] > 0.0 && size[1] > 0.0 {
            self.page.set_viewport(size[0], size[1]);
            self.update_titlebar_area();
            // A zoom changes the viewport in CSS pixels while the window
            // keeps its size: the page learns of it from `resize`, as in
            // Chromium, as VS Code lays its workbench out again.
            // A frame rendered while the page runs leaves the change for the
            // next one.
            let viewport = (size[0], size[1]);
            let before = if self.busy.get() {
                None
            } else {
                self.rendered_viewport.replace(Some(viewport))
            };
            if before.is_some_and(|before| before != viewport) {
                self.busy.set(true);
                self.call("resize", &[]);
                self.busy.set(false);
                self.flush();
            }
        }
        self.page.set_scrollbar_room((size[2], size[3]));
        // Its resize and intersection observers look again whenever what
        // the page shows changed, not only after its scripts changed it.
        let revision = self.page.revision();
        if self.observed.get() != Some(revision) && !self.busy.get() {
            self.observed.set(Some(revision));
            self.busy.set(true);
            self.call("rendered", &[]);
            self.rehover();
            self.busy.set(false);
        }
        self.page.refresh_spelling();
        self.dump();
        self.report_memory(now);
        self.release_unreachable();
        self.rendered.set(Some((self.page.render_state(), size)));
        let Some(scene) = self.page.scene() else {
            return;
        };
        let mut painted = self.painted.borrow_mut();
        if !painted
            .as_ref()
            .is_some_and(|painted| Rc::ptr_eq(painted, &scene))
        {
            let empty = NativeTree::default();
            let before = painted.as_ref().map_or(&empty, |painted| &painted.tree);
            let changes = diff(before, &scene.tree);
            nativeboat_win32::apply(self.window, &changes);
            *painted = Some(scene);
        }
        drop(painted);
        // Selections apply after the text they select.
        let selections: Vec<_> = self
            .page
            .take_selections()
            .into_iter()
            .map(|(node, (start, end))| nativeboat_ir::Change::Select {
                id: node.index(),
                start,
                end,
            })
            .collect();
        if !selections.is_empty() {
            nativeboat_win32::apply(self.window, &selections);
        }
        // Controls exist once applied, so focus moves to them afterwards.
        if let Some(focused) = self.page.take_focus_request() {
            // Focusing an `<iframe>` element focuses the frame it shows.
            let frame = focused.and_then(|node| {
                self.frames
                    .borrow()
                    .iter()
                    .find(|(known, _)| *known == node)
                    .map(|(_, frame)| frame.window)
            });
            match frame {
                Some(frame) => nativeboat_win32::focus_frame(self.window, frame),
                None => nativeboat_win32::follow_focus(
                    self.window,
                    focused.map(|node| u64::from(node.0)),
                ),
            }
        }
        self.deliver_transition_events();
        // Frames show at the content boxes of their elements, above the
        // page; a frame whose element is not rendered is hidden.
        let frames: Vec<_> = self.frames.borrow().clone();
        for (node, frame) in frames {
            let rect = self.page.frame_rect(node);
            nativeboat_win32::place_child(frame.window, rect);
            if rect.is_some() {
                // Where the page paints above the frame, its window leaves
                // a hole the page shows through and takes the input of; a
                // frame's page paints over what shows behind its element.
                frame.page.set_base(Some(self.page.frame_backdrop(node)));
                {
                    let mut covers = frame.covers.borrow_mut();
                    covers.0 = self.page.frame_covers(node);
                    covers.1 = self.page.frame_clip(node);
                }
                frame.placed.set(rect);
                frame.render();
            }
        }
        // A frame sets its own window's region as it renders, so that what
        // its own page changes, such as a frame it shows, shows.
        if self.parent.is_some() {
            self.show_region();
        }
    }

    /// Shows a frame's window where its page paints, or all of it when the
    /// page paints a background, and where its own frames are, less what
    /// the page it is in paints above it.
    fn show_region(&self) {
        let shown = self.page.painted_areas().map(|mut areas| {
            let inner: Vec<_> = self
                .frames
                .borrow()
                .iter()
                .map(|(inner, _)| *inner)
                .collect();
            areas.extend(
                inner
                    .into_iter()
                    .filter_map(|inner| self.page.frame_rect(inner)),
            );
            areas
        });
        let mut covers = self.covers.borrow_mut();
        // The clips around the frame's element show only part of its box.
        let shown = match covers.1 {
            None => shown,
            Some(clip) => {
                let size = self.placed.get().map_or((0.0, 0.0), |(_, _, w, h)| (w, h));
                let areas = shown.unwrap_or_else(|| alloc::vec![(0.0, 0.0, size.0, size.1)]);
                Some(
                    areas
                        .into_iter()
                        .filter_map(|area| overlap_area(area, clip))
                        .collect(),
                )
            }
        };
        nativeboat_win32::set_child_region(self.window, shown.as_deref(), &covers.0);
        if nativeboat_native::frame::traced() {
            let line = alloc::format!(
                "nativeboat: frame {} at {:?} shows {} less {} covers\n",
                self.page.url(),
                self.placed.get(),
                shown.as_ref().map_or_else(
                    || alloc::string::String::from("all of its box"),
                    |areas| alloc::format!("{} areas", areas.len())
                ),
                covers.0.len()
            );
            if covers.2.as_ref() != Some(&line) {
                nativeboat_native::platform::write_stderr(&line);
                covers.2 = Some(line);
            }
        }
    }

    /// Fires the transition events of the frame at the page's elements; a
    /// frame rendered while the page's realm runs leaves them for the next.
    fn deliver_transition_events(&self) {
        if self.busy.get() {
            return;
        }
        let events = self.page.take_transition_events();
        if events.is_empty() {
            return;
        }
        self.run(|realm| {
            for event in events {
                let (method, name) = if event.kind.starts_with("animation") {
                    ("animation", Value::str(&event.name))
                } else {
                    ("transition", Value::str(event.property))
                };
                let _ = realm.web_call(
                    method,
                    &[
                        Value::Number(f64::from(event.node.0)),
                        Value::str(event.kind),
                        name,
                        Value::Number(event.elapsed),
                        Value::str(event.pseudo),
                    ],
                );
            }
        });
    }

    /// With `NATIVEBOAT_DUMP_PAGE` naming a file, writes the page's
    /// description there when it changed, at most once a second.
    fn dump(&self) {
        let Some(path) = &self.dump else {
            return;
        };
        let state = self.page.render_state();
        let now = nativeboat_native::platform::now();
        let mut last = self.dumped.get();
        if last.is_some_and(|(revision, time)| revision == state.0 || now - time < 1000.0) {
            return;
        }
        last = Some((state.0, now));
        self.dumped.set(last);
        nativeboat_native::platform::write_file(path, self.page.describe().as_bytes());
    }

    /// Whether the page's animation frame callbacks wait.
    fn has_animation_frames(&self) -> bool {
        // SAFETY: as in `run`.
        let realm = unsafe { &mut *self.realm };
        realm
            .web_call("hasFrames", &[])
            .is_ok_and(|pending| nativeboat_native::ops::to_boolean(&pending))
    }

    /// Whether the page or the window changed since the last rendering, or
    /// the page's description is out of date: it is written once its second
    /// has passed, so the last state of a page is described too.
    /// Hosts render at most once a frame, and wake for the next frame while
    /// this holds.
    pub fn needs_render(&self) -> bool {
        if self.frames.borrow().iter().any(|(_, frame)| {
            frame.needs_render() || (!frame.busy.get() && frame.has_animation_frames())
        }) {
            return true;
        }
        let size = self.size();
        let spelling = self
            .page
            .spelling_due()
            .is_some_and(|at| nativeboat_native::platform::now() >= at);
        spelling
            || self.holding.get().is_some()
            || self.page.animating()
            || self.page.selects_text()
            || self.rendered.get() != Some((self.page.render_state(), size))
            || self.host_zoom() != nativeboat_win32::zoom(self.window)
            || (self.dump.is_some()
                && self
                    .dumped
                    .get()
                    .is_some_and(|(revision, _)| revision != self.page.render_state().0))
    }

    /// When the page renders again without other changes: a pending spell
    /// check of the word typed last.
    pub fn wake_at(&self) -> Option<f64> {
        self.page.spelling_due()
    }

    /// Delivers platform input; returns whether the page cancelled its
    /// default action.
    pub fn handle(&self, event: &Event) -> bool {
        if self.busy.get() {
            if self.traced {
                nativeboat_native::platform::write_stderr(&alloc::format!(
                    "nativeboat: input waits for the page: {event:?}\n"
                ));
            }
            self.queued.borrow_mut().push(event.clone());
            return false;
        }
        self.busy.set(true);
        let cancelled = self.deliver(event);
        self.busy.set(false);
        self.flush();
        if let Some(select) = self.page.take_select_request() {
            self.show_options(select);
        }
        cancelled
    }

    /// Reports on standard error, at most every ten seconds, how many
    /// objects are alive, how many nodes the page's tree made, and what the
    /// prelude keeps for nodes, as `NATIVEBOAT_TRACE_MEMORY` asks.
    /// Empties the nodes of the trees no script can reach any more, once
    /// the document's tree grew by an eighth, and at least 4096 nodes, since
    /// the last time: its arena never frees a node.
    fn release_unreachable(&self) {
        if self.busy.get() || self.parent.is_some() {
            return;
        }
        let nodes = self
            .page
            .document()
            .and_then(|document| document.try_borrow().ok().map(|dom| dom.node_count()))
            .unwrap_or_default();
        let last = self.released_at.get();
        if nodes < last + (last / 8).max(4096) {
            return;
        }
        self.released_at.set(nodes);
        let released = nativeboat_native::gc::release_unreachable_nodes();
        if self.memory_reported.get().is_some() {
            nativeboat_native::platform::write_stderr(&alloc::format!(
                "nativeboat: emptied {released} unreachable of {nodes} nodes\n"
            ));
        }
    }

    fn report_memory(&self, now: f64) {
        let Some(last) = self.memory_reported.get() else {
            return;
        };
        if now - last < 10_000.0 || self.busy.get() || self.parent.is_some() {
            return;
        }
        self.memory_reported.set(Some(now));
        let nodes = self
            .page
            .document()
            .and_then(|document| document.try_borrow().ok().map(|dom| dom.node_count()))
            .unwrap_or_default();
        // SAFETY: as in `run`; the page's realm is not running.
        let realm = unsafe { &mut *self.realm };
        let kept = match realm.web_call("memoryStats", &[]) {
            Ok(Value::String(text)) => text.to_rust_lossy(),
            _ => alloc::string::String::new(),
        };
        nativeboat_native::platform::write_stderr(&alloc::format!(
            "nativeboat: memory at {:.0} s: objects {}, nodes {nodes}, {kept}\n",
            now / 1000.0,
            nativeboat_native::live_objects()
        ));
    }

    /// Gives the native control of a text field the value and selection
    /// its element has now, before the control takes an edit: scripts
    /// change them between renders (an editor empties its input after each
    /// character), and typing that arrives first edits what the document
    /// has, as in browsers.
    fn sync_control(&self, node: NodeId) {
        if self.busy.get() {
            return;
        }
        let Some(document) = self.page.document() else {
            return;
        };
        let value = {
            let Ok(dom) = document.try_borrow() else {
                return;
            };
            if !dom.exists(node) {
                return;
            }
            dom.value(node)
        };
        let selection = self
            .page
            .take_selection(node)
            .map(|(start, end)| (start as usize, end as usize));
        nativeboat_win32::sync_text(self.window, node.index(), &value, selection);
    }

    /// Shows the options of a select the page draws below it, the selected
    /// one checked; the one chosen reaches the page as the control's
    /// choice.
    fn show_options(&self, select: NodeId) {
        let Some((labels, selected, rect)) = self.page.select_options(select) else {
            return;
        };
        let items: Vec<MenuItem> = labels
            .into_iter()
            .enumerate()
            .map(|(index, label)| MenuItem {
                id: index as u16 + 1,
                // An ampersand shows as itself, not as an access key.
                label: label.replace('&', "&&"),
                kind: MenuKind::Radio,
                enabled: true,
                checked: selected == Some(index),
                ..MenuItem::default()
            })
            .collect();
        if items.is_empty() || items.len() >= 0xEFFF {
            return;
        }
        let chosen = nativeboat_win32::popup_menu(
            Some(self.window),
            core::ptr::null_mut(),
            &items,
            Some((rect.x, rect.y + rect.height)),
        );
        if let Some(id) = chosen {
            self.handle(&Event::Control {
                id: select.index(),
                event: ControlEvent::Select(alloc::vec![usize::from(id - 1)]),
            });
        }
    }

    /// Passes pointer and wheel input over an `<iframe>` element to its
    /// frame, as where the frame's page paints nothing its window lets the
    /// input through to this one; a press there holds the pointer for the
    /// frame until its buttons are released. `None` for input this page
    /// takes, which tells a frame the pointer was over that it left.
    fn forward_to_frame(&self, event: &Event) -> Option<bool> {
        let (x, y, kind, buttons) = match event {
            Event::Pointer {
                x,
                y,
                kind,
                buttons,
                ..
            } => (*x, *y, Some(*kind), *buttons),
            Event::Wheel { x, y, .. } => (*x, *y, None, 0),
            _ => return None,
        };
        let held = self
            .frame_pointer
            .get()
            .filter(|(_, pressed)| *pressed)
            .map(|(node, _)| node);
        let over = if kind == Some(PointerKind::Leave) {
            None
        } else {
            held.or_else(|| self.page.element_from_point(x, y))
        };
        let frame = over.and_then(|node| {
            self.frames
                .borrow()
                .iter()
                .find(|(known, _)| *known == node)
                .map(|(_, frame)| frame.clone())
        });
        let placed = frame.as_ref().and_then(|frame| frame.placed.get());
        let (Some(node), Some(frame), Some(placed)) = (over, frame, placed) else {
            // The pointer left the frame it was over.
            if let Some((node, _)) = self.frame_pointer.take() {
                let left = self
                    .frames
                    .borrow()
                    .iter()
                    .find(|(known, _)| *known == node)
                    .map(|(_, frame)| frame.clone());
                if let Some(left) = left {
                    left.handle(&Event::Pointer {
                        kind: PointerKind::Leave,
                        button: -1,
                        buttons: 0,
                        count: 0,
                        x: 0.0,
                        y: 0.0,
                        modifiers: Modifiers::default(),
                    });
                }
            }
            return None;
        };
        let pressed = match kind {
            Some(PointerKind::Down) => {
                nativeboat_win32::focus_frame(self.window, frame.window);
                true
            }
            Some(PointerKind::Up) => buttons != 0,
            _ => held.is_some(),
        };
        self.frame_pointer.set(Some((node, pressed)));
        let mut inner = event.clone();
        if let Event::Pointer { x, y, .. } | Event::Wheel { x, y, .. } = &mut inner {
            *x -= placed.0;
            *y -= placed.1;
        }
        Some(frame.handle(&inner))
    }

    fn deliver(&self, event: &Event) -> bool {
        if let Some(cancelled) = self.forward_to_frame(event) {
            return cancelled;
        }
        match event {
            Event::Pointer {
                kind,
                button,
                buttons,
                count,
                x,
                y,
                modifiers,
            } => self.pointer(*kind, *button, *buttons, *count, (*x, *y), modifiers),
            Event::Wheel {
                x,
                y,
                delta_x,
                delta_y,
                modifiers,
            } => {
                let hit = self.page.element_from_point(*x, *y);
                let target = node(hit);
                let init = self.init(
                    &[
                        ("clientX", *x),
                        ("clientY", *y),
                        ("deltaX", *delta_x),
                        ("deltaY", *delta_y),
                        ("deltaMode", 0.0),
                    ],
                    &[],
                    modifiers,
                );
                let cancelled = self.call("wheel", &[target, init]);
                // Ctrl and the wheel ask to zoom instead of scrolling, which
                // the application decides on, as Electron leaves it.
                if !cancelled && modifiers.ctrl && *delta_y != 0.0 {
                    if let Some(hwnd) = nativeboat_win32::hwnd(self.window) {
                        nativeboat_native::app_host::zoom_changed(
                            nativeboat_native::app_host::Window::from_raw(hwnd as usize),
                            *delta_y < 0.0,
                        );
                    }
                    return true;
                }
                // Scroll containers painted in place scroll here; native
                // ones scroll themselves.
                if !cancelled
                    && let Some(hit) = hit
                    && self.page.wheel_in_place(hit, (*delta_x, *delta_y))
                {
                    return true;
                }
                cancelled
            }
            Event::Key {
                down,
                key,
                code,
                repeat,
                modifiers,
                control,
            } => {
                let init = self.init(
                    &[],
                    &[
                        ("key", Value::str(key)),
                        ("code", Value::str(code)),
                        ("repeat", Value::Boolean(*repeat)),
                    ],
                    modifiers,
                );
                self.call(
                    "key",
                    &[
                        Value::Boolean(*down),
                        init,
                        Value::Boolean(control.is_some()),
                    ],
                )
            }
            Event::Text(text) => {
                // Text reaching the window while the page's focus is on a
                // text control belongs to the control.
                let focused = self
                    .page
                    .document()
                    .and_then(|document| document.borrow().focused());
                if focused.is_some_and(|node| {
                    nativeboat_win32::type_into_control(self.window, u64::from(node.0), text)
                }) {
                    return true;
                }
                self.call("text", &[Value::str(text)])
            }
            Event::Composition { kind, data, cursor } => {
                let kind = match kind {
                    CompositionKind::Start => "start",
                    CompositionKind::Update => "update",
                    CompositionKind::End => "end",
                };
                self.call(
                    "composition",
                    &[
                        Value::str(kind),
                        Value::str(data),
                        Value::Number(*cursor as f64),
                    ],
                )
            }
            Event::Scroll { surface, x, y } => {
                let target = (*surface != 0).then_some(NodeId(*surface as u32));
                if let Some(document) = self.page.document() {
                    let mut dom = document.borrow_mut();
                    if let Some(scrolled) = target.or_else(|| dom.document_element()) {
                        dom.set_scroll(scrolled, *x, *y);
                    }
                }
                self.call("scroll", &[node(target)]);
                false
            }
            Event::Control { id, event } => {
                let target = Value::Number(f64::from(*id as u32));
                match event {
                    ControlEvent::Click => self.call("activate", &[target]),
                    ControlEvent::Input(text) => self.call("input", &[target, Value::str(text)]),
                    ControlEvent::Select(indexes) => {
                        // SAFETY: as in `run`; the realm only makes the array.
                        let realm = unsafe { &mut *self.realm };
                        let indexes = indexes
                            .iter()
                            .map(|index| Value::Number(*index as f64))
                            .collect();
                        let indexes = Value::Object(realm.array(indexes));
                        self.call("select", &[target, indexes])
                    }
                    ControlEvent::Value(value) => {
                        self.call("value", &[target, Value::Number(*value)])
                    }
                    ControlEvent::Focus => self.call("focus", &[target]),
                    // A control loses the system's focus also when the page
                    // moved its focus to another element, as a click does:
                    // only a focus still on the control is taken away.
                    ControlEvent::Blur => {
                        let focused = self.page.document().is_some_and(|document| {
                            document.borrow().focused() == Some(NodeId(*id as u32))
                        });
                        focused && self.call("focus", &[Value::Null])
                    }
                };
                false
            }
            // The window's document gains or loses the focus; a frame that
            // gains it focuses its `<iframe>` element in the page it is in.
            Event::FocusWithin(inside) => {
                self.call("windowFocus", &[Value::Boolean(*inside)]);
                if *inside
                    && let Some(host) = self.parent.as_ref().and_then(alloc::rc::Weak::upgrade)
                {
                    let node = host
                        .frames
                        .borrow()
                        .iter()
                        .find(|(_, frame)| core::ptr::eq(frame.as_ref(), self))
                        .map(|(node, _)| *node);
                    if let Some(node) = node {
                        host.frame_focused(node);
                    }
                }
                false
            }
            Event::Resized { width, height } => {
                // What the page last heard of its viewport: a rendering
                // while it ran may have taken the new size without telling
                // it, as a zoom VS Code sets does.
                let before = self
                    .rendered_viewport
                    .get()
                    .unwrap_or_else(|| self.page.viewport());
                // A zoom reports the window's new size before the rendering
                // that took it tells the page its new scale: the page has
                // it first, as media queries and `devicePixelRatio` read
                // during `resize` see it in Chromium (Monaco sizes its
                // canvases by the ratio a resolution query's change gives).
                self.page.set_scale(nativeboat_win32::scale(self.window));
                self.page.set_viewport(*width, *height);
                self.update_titlebar_area();
                self.page
                    .set_scrollbar_room(nativeboat_win32::scrollbar_room(self.window));
                // A page learns its window changed size from `resize`
                // events, as VS Code lays its workbench out again.
                if before != (*width, *height) {
                    self.call("resize", &[]);
                }
                self.rendered_viewport.set(Some((*width, *height)));
                false
            }
            // Files dragged from Explorer: their paths while they hover,
            // their contents once dropped.
            Event::FileDrag {
                kind,
                paths,
                strings,
                x,
                y,
                modifiers,
            } => {
                let kind = match kind {
                    FileDragKind::Enter => "enter",
                    FileDragKind::Over => "over",
                    FileDragKind::Leave => "leave",
                };
                let target = node(self.page.element_from_point(*x, *y));
                let files = self.files(paths, false);
                let init = self.init(&[("clientX", *x), ("clientY", *y)], &[], modifiers);
                let strings = self.strings(strings);
                self.call(
                    "dragFiles",
                    &[Value::str(kind), target, files, init, strings],
                )
            }
            Event::FilesDropped {
                paths,
                strings,
                x,
                y,
            } => {
                let target = node(self.page.element_from_point(*x, *y));
                let files = self.files(paths, true);
                let init = self.init(
                    &[("clientX", *x), ("clientY", *y)],
                    &[],
                    &Modifiers::default(),
                );
                let strings = self.strings(strings);
                self.call("dropFiles", &[target, files, init, strings])
            }
            // Window, menu and system events are the main process's.
            _ => false,
        }
    }

    /// Hovers what is under a still pointer now that the page changed, as
    /// Chromium recomputes its hover state after layout, scrolling and
    /// removals: boundary events, without a move. A pressed button keeps
    /// what it pressed, as do a dragged scrollbar and a resize. After an
    /// HTML5 drag, until the pointer moves, the page sees the pointer where
    /// the drag started, as Chromium's last mouse event left it.
    fn rehover(&self) {
        let Some(pointed) = self.pointed.get() else {
            return;
        };
        // A zoom leaves the pointer where it is on the screen, at other CSS
        // pixels, where Chromium looks for what it hovers.
        let zoom = nativeboat_win32::zoom(self.window);
        let (x, y) = (
            pointed.x * pointed.zoom / zoom,
            pointed.y * pointed.zoom / zoom,
        );
        let Pointed {
            buttons, modifiers, ..
        } = pointed;
        self.pointed.set(Some(Pointed {
            x,
            y,
            zoom,
            ..pointed
        }));
        if buttons != 0 || self.scrollbar.get().is_some() || self.resizing.get().is_some() {
            return;
        }
        let Some(document) = self.page.document() else {
            return;
        };
        let (x, y) = document.borrow().frozen_pointer().unwrap_or((x, y));
        let target = self.page.element_from_point(x, y);
        // What held a removed element under the pointer hovers already,
        // and gets the boundary events of being newly under it.
        if document.borrow().hovered() == target && !document.borrow().hover_detached() {
            return;
        }
        document.borrow_mut().set_hovered(target);
        self.update_cursor(target, (x, y));
        let numbers = [
            ("clientX", x),
            ("clientY", y),
            ("screenX", x),
            ("screenY", y),
            ("button", 0.0),
            ("buttons", 0.0),
            ("detail", 0.0),
        ];
        let init = self.init(&numbers, &[], &modifiers);
        self.call("pointer", &[Value::str("hover"), node(target), init]);
    }

    fn pointer(
        &self,
        kind: PointerKind,
        button: i16,
        buttons: u16,
        count: u32,
        (x, y): (f32, f32),
        modifiers: &Modifiers,
    ) -> bool {
        let zoom = nativeboat_win32::zoom(self.window);
        self.pointed
            .set((kind != PointerKind::Leave).then_some(Pointed {
                x,
                y,
                buttons,
                modifiers: *modifiers,
                zoom,
            }));
        let target = if kind == PointerKind::Leave {
            None
        } else {
            self.page.element_from_point(x, y)
        };
        let document = self.page.document();
        // A drag holds the hover where it started, as the page's script
        // does.
        if let Some(document) = &document
            && document.borrow().frozen_pointer().is_none()
        {
            document.borrow_mut().set_hovered(target);
        }
        let numbers = [
            ("clientX", x),
            ("clientY", y),
            ("screenX", x),
            ("screenY", y),
            ("button", f32::from(button)),
            ("buttons", f32::from(buttons)),
            ("detail", count as f32),
        ];
        let init = self.init(&numbers, &[], modifiers);
        let send =
            |kind: &str, init: Value| self.call("pointer", &[Value::str(kind), node(target), init]);
        // A control in a rotated or skewed box is kept out of sight: the
        // pointer where its image shows reaches it.
        if let Some(control) = target.filter(|target| self.page.takes_pointer(*target))
            && nativeboat_win32::forward_to_control(
                self.window,
                control.index(),
                (kind, button, buttons, count),
                (x, y),
            )
        {
            return true;
        }
        match kind {
            PointerKind::Move => {
                // A pressed scrollbar keeps the pointer until it is released.
                if let Some(pressed) = self.scrollbar.get() {
                    match pressed {
                        Some(dragging) => self.page.drag_scrollbar(&dragging, x, y),
                        // A held arrow button or track repeats while the
                        // pointer is over it.
                        None => {
                            self.page.hover_scrollbar(Some((x, y)));
                            if let Some((at, _)) = self.holding.get() {
                                self.holding.set(Some((at, (x, y))));
                            }
                        }
                    }
                    return true;
                }
                match self.resizing.get() {
                    Some(resizing) => self.page.resize(&resizing, x, y),
                    None => {
                        self.page.hover_scrollbar(Some((x, y)));
                        self.update_cursor(target, (x, y));
                    }
                }
                send("move", init)
            }
            PointerKind::Leave => {
                if self.resizing.get().is_none() {
                    self.update_cursor(None, (x, y));
                }
                self.page.hover_scrollbar(None);
                send("leave", init)
            }
            PointerKind::Down => {
                // Pressing a resize grip starts resizing its box instead of
                // reaching the page, as in Chromium.
                if button == 0
                    && let Some(resizing) = self.page.start_resize(x, y)
                {
                    self.resizing.set(Some(resizing));
                    self.pressed.set(None);
                    return true;
                }
                // So does pressing the scrollbar of a scroll container the
                // page paints in place: it scrolls, or its thumb drags.
                if button == 0
                    && let Some(dragging) = self.page.press_scrollbar(x, y)
                {
                    self.scrollbar.set(Some(dragging));
                    if dragging.is_none() {
                        let delay = nativeboat_ir::scrollbar::REPEAT_DELAYS[0];
                        let at = nativeboat_native::platform::now() + f64::from(delay);
                        self.holding.set(Some((at, (x, y))));
                    }
                    self.pressed.set(None);
                    return true;
                }
                if let Some(document) = &document {
                    document.borrow_mut().set_active(target);
                }
                self.pressed.set(Some((target, button, count)));
                send("down", init)
            }
            PointerKind::Up => {
                if self.scrollbar.take().is_some() {
                    self.holding.set(None);
                    self.page.release_scrollbar();
                    return true;
                }
                if self.resizing.take().is_some() {
                    self.update_cursor(target, (x, y));
                }
                if let Some(document) = &document {
                    document.borrow_mut().set_active(None);
                }
                let cancelled = send("up", init);
                if let Some((pressed, pressed_button, clicks)) = self.pressed.take()
                    && pressed == target
                    && pressed_button == button
                {
                    let mut numbers = numbers;
                    numbers[6].1 = clicks as f32;
                    send("click", self.init(&numbers, &[], modifiers));
                    if clicks == 2 && button == 0 {
                        send("dblclick", self.init(&numbers, &[], modifiers));
                    }
                }
                cancelled
            }
        }
    }

    fn update_cursor(&self, target: Option<NodeId>, (x, y): (f32, f32)) {
        let cursor = target.map_or(Cursor::Auto, |target| {
            self.page
                .resize_cursor(x, y)
                .unwrap_or_else(|| self.page.cursor(target))
        });
        if cursor != self.cursor.replace(cursor) {
            nativeboat_win32::set_cursor(self.window, cursor);
        }
    }

    /// Dragged files for the page: their paths and, with `contents`, what
    /// they hold, in base64.
    fn files(&self, paths: &[alloc::string::String], contents: bool) -> Value {
        // SAFETY: as in `run`; the realm only makes the objects.
        let realm = unsafe { &mut *self.realm };
        let mut entries = Vec::with_capacity(paths.len());
        for path in paths {
            let entry = realm.object();
            entry.define(Key::name("path"), Property::data(Value::str(path)));
            if contents {
                let bytes = nativeboat_native::platform::read_file(path).unwrap_or_default();
                let encoded = nativeboat_native::base64_encode(&bytes, false);
                entry.define(Key::name("bytes"), Property::data(Value::str(&encoded)));
            }
            entries.push(Value::Object(entry));
        }
        Value::Object(realm.array(entries))
    }

    /// Dragged text for the page: `[type, text]` pairs.
    fn strings(&self, strings: &[(alloc::string::String, alloc::string::String)]) -> Value {
        // SAFETY: as in `run`; the realm only makes the arrays.
        let realm = unsafe { &mut *self.realm };
        let mut pairs = Vec::with_capacity(strings.len());
        for (kind, text) in strings {
            let pair = realm.array(alloc::vec![Value::str(kind), Value::str(text)]);
            pairs.push(Value::Object(pair));
        }
        Value::Object(realm.array(pairs))
    }

    /// An event init dictionary.
    fn init(
        &self,
        numbers: &[(&str, f32)],
        values: &[(&str, Value)],
        modifiers: &Modifiers,
    ) -> Value {
        // SAFETY: as in `run`; the realm only makes the object.
        let realm = unsafe { &mut *self.realm };
        let init = realm.object();
        let flags = [
            ("ctrlKey", modifiers.ctrl),
            ("shiftKey", modifiers.shift),
            ("altKey", modifiers.alt),
            ("metaKey", modifiers.meta),
        ];
        let entries = numbers
            .iter()
            .map(|(name, number)| (*name, Value::Number(f64::from(*number))))
            .chain(values.iter().cloned())
            .chain(flags.map(|(name, flag)| (name, Value::Boolean(flag))));
        for (name, value) in entries {
            init.define(Key::name(name), Property::data(value));
        }
        Value::Object(init)
    }

    /// Calls the renderer interface; uncaught errors are reported as the
    /// page's, and a true result cancels the input's default action.
    fn call(&self, method: &str, args: &[Value]) -> bool {
        // SAFETY: as in `run`.
        let realm = unsafe { &mut *self.realm };
        // A window showing another document of its realm's tree handles
        // input with that document the current one.
        let outcome = self.page.in_own_document(|| realm.web_call(method, args));
        if self.traced {
            // Pointer and wheel events name their target element.
            let target = matches!(method, "pointer" | "wheel" | "contextMenu")
                .then(|| {
                    args.iter().find_map(|argument| match argument {
                        Value::Number(id) => Some(NodeId(*id as u32)),
                        _ => None,
                    })
                })
                .flatten()
                .and_then(|id| {
                    let document = self.page.document()?;
                    let dom = document.borrow();
                    let name = alloc::string::String::from(dom.local_name(id)?);
                    let mut described = alloc::format!("<{name}");
                    for attribute in ["id", "class"] {
                        if let Some(value) = dom.get_attribute(id, attribute) {
                            described.push_str(&alloc::format!(" {attribute}=\"{value}\""));
                        }
                    }
                    described.push('>');
                    Some(described)
                });
            trace(realm, method, args, &outcome);
            if let Some(target) = target {
                nativeboat_native::platform::write_stderr(&alloc::format!(
                    "nativeboat: input target {target}
"
                ));
            }
        }
        match outcome {
            Ok(value) => matches!(value, Value::Boolean(true)),
            Err(thrown) => {
                realm.queue_host_error(thrown);
                false
            }
        }
    }
}

impl core::fmt::Debug for PageWindow {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("PageWindow")
            .field("window", &self.window)
            .finish_non_exhaustive()
    }
}

/// Where a frame's description goes: beside its top page's, numbered in
/// the order frames open, as `page.frame1.txt` beside `page.txt`.
fn frame_dump_path(path: &str) -> alloc::string::String {
    static FRAMES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    numbered_frame_path(
        path,
        FRAMES.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1,
    )
}

/// Where the description of a window a page opened goes: as a frame's, as
/// `page.window1.txt` beside `page.txt`.
fn window_dump_path(path: &str) -> alloc::string::String {
    static WINDOWS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    numbered_path(
        path,
        "window",
        WINDOWS.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1,
    )
}

fn numbered_frame_path(path: &str, number: u32) -> alloc::string::String {
    numbered_path(path, "frame", number)
}

fn numbered_path(path: &str, kind: &str, number: u32) -> alloc::string::String {
    let name_start = path.rfind(['\\', '/']).map_or(0, |at| at + 1);
    match path[name_start..].rfind('.') {
        Some(dot) => {
            let dot = name_start + dot;
            alloc::format!("{}.{kind}{number}{}", &path[..dot], &path[dot..])
        }
        None => alloc::format!("{path}.{kind}{number}"),
    }
}

impl core::fmt::Debug for PageWindows {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_tuple("PageWindows")
            .field(&self.0.borrow().len())
            .finish()
    }
}

/// Reports a call of the renderer interface: its primitive arguments, the
/// key and position of input objects, and its outcome.
fn trace(realm: &mut Realm, method: &str, args: &[Value], outcome: &nativeboat_native::Completion) {
    let mut line = alloc::format!("nativeboat: input {method}");
    for argument in args {
        line.push(' ');
        if let Value::Object(_) = argument {
            line.push('{');
            for name in ["key", "clientX", "clientY", "button", "detail"] {
                let value = nativeboat_native::ops::get(realm, argument, &Key::name(name))
                    .unwrap_or(Value::Undefined);
                if !matches!(value, Value::Undefined) {
                    line.push_str(&alloc::format!(" {name}={}", text(realm, &value)));
                }
            }
            line.push_str(" }");
        } else {
            line.push_str(&text(realm, argument));
        }
    }
    match outcome {
        Ok(value) => line.push_str(&alloc::format!(" -> {}", text(realm, value))),
        Err(thrown) => line.push_str(&alloc::format!(" threw {}", text(realm, &thrown.0))),
    }
    line.push('\n');
    nativeboat_native::platform::write_stderr(&line);
}

fn text(realm: &mut Realm, value: &Value) -> alloc::string::String {
    nativeboat_native::ops::to_string(realm, value)
        .map_or_else(|_| "?".into(), |text| text.to_rust_lossy())
}

fn node(node: Option<NodeId>) -> Value {
    node.map_or(Value::Null, |node| Value::Number(f64::from(node.0)))
}

/// The pages of a process's windows, which receive their input.
#[derive(Clone, Default)]
pub struct PageWindows(Rc<RefCell<Vec<Rc<PageWindow>>>>);

impl PageWindows {
    /// Adds a window and makes these windows receive platform input.
    pub fn add(&self, window: Rc<PageWindow>) {
        register(&window);
        self.0.borrow_mut().push(window);
        nativeboat_win32::set_handler(Box::new(self.clone()));
        // The win32 handler keeps a clone, so the list outlives the loop.
        nativeboat_native::app_host::set_page_text_handler(
            Rc::as_ptr(&self.0).cast_mut().cast(),
            Some(page_text),
        );
        nativeboat_native::app_host::set_frame_handler(
            Rc::as_ptr(&self.0).cast_mut().cast(),
            Some(frame_request),
        );
    }

    /// Removes the page of a native window, by its handle, as the window
    /// navigates to another page.
    pub fn remove(&self, window: usize) {
        self.0.borrow_mut().retain(|page| {
            nativeboat_win32::hwnd(page.window).is_none_or(|hwnd| hwnd as usize != window)
        });
    }

    /// The window showing a native window.
    pub fn get(&self, window: WindowId) -> Option<Rc<PageWindow>> {
        self.0
            .borrow()
            .iter()
            .find(|candidate| candidate.window == window)
            .cloned()
            .or_else(|| registered(|candidate| candidate.window == window))
    }
}

/// Calls a text method of the page shown in a native window.
///
/// # Safety
/// `context` is the list of a live `PageWindows`, used on its UI thread.
unsafe fn page_text(context: *mut c_void, window: usize, method: &str, text: &[u16]) -> bool {
    // SAFETY: guaranteed by the caller.
    let windows = unsafe { &*context.cast::<RefCell<Vec<Rc<PageWindow>>>>() };
    let page = windows
        .borrow()
        .iter()
        .find(|page| {
            nativeboat_win32::hwnd(page.window).is_some_and(|hwnd| hwnd as usize == window)
        })
        .cloned()
        .or_else(|| {
            registered(|page| {
                nativeboat_win32::hwnd(page.window).is_some_and(|hwnd| hwnd as usize == window)
            })
        });
    page.is_some_and(|page| {
        page.call(
            method,
            &[Value::String(nativeboat_native::JsStr::from_units(text))],
        )
    })
}

/// Answers a question about the frames of the page shown in a native
/// window.
///
/// # Safety
/// `context` is the list of a live `PageWindows`, used on its UI thread.
unsafe fn frame_request(
    context: *mut c_void,
    window: usize,
    request: &nativeboat_native::app_host::FrameRequest<'_>,
) -> nativeboat_native::app_host::FrameAnswer {
    use nativeboat_native::app_host::{FrameAnswer, FrameRequest};
    // SAFETY: guaranteed by the caller.
    let windows = unsafe { &*context.cast::<RefCell<Vec<Rc<PageWindow>>>>() };
    let shows = |page: &PageWindow| {
        nativeboat_win32::hwnd(page.window).is_some_and(|hwnd| hwnd as usize == window)
    };
    let page = windows
        .borrow()
        .iter()
        .find(|page| shows(page))
        .cloned()
        .or_else(|| registered(|page| shows(page)));
    let Some(page) = page else {
        return FrameAnswer::None;
    };
    match *request {
        FrameRequest::Names => FrameAnswer::Names(page.frame_names()),
        FrameRequest::Find {
            name,
            text,
            forward,
            next,
        } => page.named_frame(name).map_or(FrameAnswer::None, |frame| {
            let (matches, active) = frame.find(text, forward, next);
            FrameAnswer::Found { matches, active }
        }),
        FrameRequest::StopFind { name, keep } => {
            if let Some(frame) = page.named_frame(name) {
                frame.stop_find(keep);
            }
            FrameAnswer::None
        }
    }
}

impl PageWindow {
    /// The names of this page's frames, as their `<iframe>` elements give
    /// them.
    fn frame_names(&self) -> Vec<String> {
        let Some(document) = self.page.document() else {
            return Vec::new();
        };
        let dom = document.borrow();
        self.frames
            .borrow()
            .iter()
            .filter_map(|(node, _)| dom.get_attribute(*node, "name").map(String::from))
            .collect()
    }

    /// The frame of this page whose `<iframe>` has a name.
    fn named_frame(&self, name: &str) -> Option<Rc<PageWindow>> {
        let document = self.page.document()?;
        let dom = document.borrow();
        self.frames
            .borrow()
            .iter()
            .find(|(node, _)| dom.get_attribute(*node, "name") == Some(name))
            .map(|(_, frame)| frame.clone())
    }

    /// Finds text in this page, or else in its frames, as Electron's
    /// `findInFrame` does: how many matches there are and which of them,
    /// from 1, is selected.
    fn find(&self, text: &str, forward: bool, next: bool) -> (u32, u32) {
        let found = self.run(|realm| {
            let answer = realm.web_call(
                "findInFrame",
                &[
                    Value::str(text),
                    Value::Boolean(forward),
                    Value::Boolean(next),
                ],
            )?;
            let mut numbers = [0_u32; 2];
            for (index, number) in numbers.iter_mut().enumerate() {
                let value = nativeboat_native::ops::get(realm, &answer, &Key::Index(index as u32))?;
                *number = nativeboat_native::ops::to_number(realm, &value)? as u32;
            }
            Ok::<_, nativeboat_native::Thrown>(numbers)
        });
        if let Ok([matches, active]) = found
            && matches > 0
        {
            return (matches, active);
        }
        let frames: Vec<_> = self
            .frames
            .borrow()
            .iter()
            .map(|(_, frame)| frame.clone())
            .collect();
        for frame in frames {
            let found = frame.find(text, forward, next);
            if found.0 > 0 {
                return found;
            }
        }
        (0, 0)
    }

    /// Ends finding in this page and its frames, keeping or clearing what
    /// it selected.
    fn stop_find(&self, keep: bool) {
        let _ = self.run(|realm| realm.web_call("stopFindInFrame", &[Value::Boolean(keep)]));
        let frames: Vec<_> = self
            .frames
            .borrow()
            .iter()
            .map(|(_, frame)| frame.clone())
            .collect();
        for frame in frames {
            frame.stop_find(keep);
        }
    }
}

impl Handler for PageWindows {
    fn event(&mut self, window: WindowId, event: Event) -> bool {
        if matches!(event, Event::Destroyed) {
            self.0
                .borrow_mut()
                .retain(|candidate| candidate.window != window);
            WINDOWS.0.borrow_mut().retain(|known| {
                known
                    .upgrade()
                    .is_some_and(|candidate| candidate.window != window)
            });
            return false;
        }
        let Some(page) = self.get(window) else {
            if nativeboat_native::platform::environment_value(&nativeboat_native::JsStr::from(
                "NATIVEBOAT_TRACE_INPUT",
            ))
            .is_some()
            {
                nativeboat_native::platform::write_stderr(&alloc::format!(
                    "nativeboat: input for a window without a page: {event:?}\n"
                ));
            }
            return false;
        };
        page.handle(&event)
    }

    fn before_edit(&mut self, window: WindowId, control: u64) {
        if let Some(page) = self.get(window) {
            page.sync_control(NodeId(control as u32));
        }
    }

    fn idle(&mut self) -> Option<Duration> {
        None
    }

    fn above_control(&mut self, window: WindowId, control: u64, x: f32, y: f32) -> bool {
        let (Some(page), Ok(id)) = (self.get(window), u32::try_from(control)) else {
            return false;
        };
        let above = page.page.above_control(NodeId(id), x, y);
        // Input traces say why a press reaches a native control or the page.
        if page.traced {
            let described = page.page.describe_control_hit(NodeId(id), x, y);
            nativeboat_native::platform::write_stderr(&alloc::format!(
                "nativeboat: input above control {control} at {x:.1},{y:.1}: {above} ({described})\n"
            ));
        }
        above
    }
}

/// The host loop's key filter: offers keys for the pages' windows to the
/// main realm's `before-input-event` listeners, which may keep them from the
/// page. `context` is the main realm.
///
/// # Safety
/// `context` is null or points to the live main `Realm`, used only on the UI
/// thread between its own runs.
pub unsafe extern "system" fn electron_before_input(
    context: *mut c_void,
    hwnd: usize,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> bool {
    if context.is_null() {
        return false;
    }
    let Some((window, input)) = nativeboat_win32::keyboard_input(hwnd, message, wparam, lparam)
    else {
        return false;
    };
    let Some(root) = nativeboat_win32::hwnd(window) else {
        return false;
    };
    // SAFETY: guaranteed by the caller.
    let realm = unsafe { &mut *context.cast::<Realm>() };
    realm.electron_before_input(
        root as usize,
        &nativeboat_native::electron_window::KeyInput {
            down: input.down,
            key: &input.key,
            code: &input.code,
            repeat: input.repeat,
            composing: input.composing,
            shift: input.modifiers.shift,
            control: input.modifiers.ctrl,
            alt: input.modifiers.alt,
            meta: input.modifiers.meta,
            location: input.location,
            caps_lock: input.caps_lock,
            num_lock: input.num_lock,
        },
    )
}

#[cfg(test)]
mod tests;
