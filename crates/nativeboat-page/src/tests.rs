use super::*;
use alloc::{string::ToString, vec};
use nativeboat_layout::FontMetrics;
use nativeboat_native::web::BlankPage;

struct Measurer;
impl TextMeasurer for Measurer {
    fn width(&self, text: &str, _: &nativeboat_ir::Font) -> f32 {
        text.chars().count() as f32 * 8.0
    }
    fn metrics(&self, _: &nativeboat_ir::Font) -> FontMetrics {
        FontMetrics {
            ascent: 12.0,
            descent: 4.0,
        }
    }
}

fn page(html: &str) -> (DocumentPage, Rc<RefCell<Dom>>) {
    let page = DocumentPage::new(
        Rc::new(BlankPage {
            url: "file:///editor.html".to_string(),
            viewport: (800.0, 600.0),
        }),
        Rc::new(Measurer),
    );
    let dom = Rc::new(RefCell::new(Dom::from_document(
        &nativeboat_html::parse_document(html),
    )));
    page.set_document(dom.clone());
    (page, dom)
}

#[test]
fn absolute_boxes_in_transformed_boxes_report_rects_in_their_corner() {
    // VS Code's dialog: the box is static but translated by nothing, so its
    // toolbar row, absolutely positioned at its top right, sits in its
    // corner in client rects too, not in the window's.
    let css = "body { margin: 0; width: 1024px; height: 720px } \
               .block { position: fixed; height: 100%; width: 100%; left: 0; top: 0; z-index: 2575; \
               display: flex; justify-content: center; align-items: center; background: rgba(0, 0, 0, 0.5) } \
               .shadow { box-shadow: 0 0 8px black } \
               .box { display: flex; flex-direction: column-reverse; width: min-content; min-width: 440px; \
               max-width: 90vw; max-height: 90vh; min-height: 75px; padding: 4px; \
               transform: translate3d(0px, 0px, 0px); border-radius: 12px; box-shadow: 0 0 4px black; \
               background-color: rgb(32, 33, 34); outline: 1px solid gray } \
               .buttons { display: flex; height: 50px } \
               .message { display: flex; flex-grow: 1; height: 105px; overflow: hidden } \
               .toolbar { height: 20px; padding-bottom: 4px; position: absolute; top: 8px; right: 8px } \
               .actions { display: flex; justify-content: flex-end; margin: 0; padding: 0 } \
               .actions li { list-style: none; width: 22px; height: 22px }";
    let (page, dom) = page(&alloc::format!(
        "<style>{css}</style><div class='block'><div class='shadow'><div class='box' tabindex='-1'>\
         <div class='buttons'></div><div class='message'></div>\
         <div class='toolbar' id='toolbar'><div class='bar'><ul class='actions'><li></li></ul></div></div>\
         </div></div></div>"
    ));
    page.set_viewport(1024.0, 720.0);
    let toolbar = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "toolbar")
        .unwrap();
    let rect = page.rect(toolbar).unwrap();
    // The box is 448 by 163, centred at (288, 279) in whole pixels; the
    // row sits 8 in from its top right corner.
    assert_eq!(rect.width, 22.0);
    assert_eq!((rect.x, rect.y), (706.0, 287.0));
    // VS Code adds the row to a dialog that has laid out already: the row
    // still takes the transformed box as its containing block.
    let r#box = dom.borrow().parent(toolbar).unwrap();
    let late = dom.borrow_mut().create_element("div").unwrap();
    dom.borrow_mut()
        .set_attribute(late, "class", "toolbar")
        .unwrap();
    let list = dom.borrow_mut().create_element("ul").unwrap();
    dom.borrow_mut()
        .set_attribute(list, "class", "actions")
        .unwrap();
    let item = dom.borrow_mut().create_element("li").unwrap();
    dom.borrow_mut().append_child(list, item).unwrap();
    dom.borrow_mut().append_child(late, list).unwrap();
    dom.borrow_mut().append_child(r#box, late).unwrap();
    let rect = page.rect(late).unwrap();
    assert_eq!((rect.x, rect.y, rect.width), (706.0, 287.0, 22.0));
}

#[test]
fn rows_of_a_token_inspector_table_have_client_rects() {
    // VS Code's token inspector, with its style: a widget in an editor's
    // overflowing widgets, then a table of key and value cells built by
    // script.
    let (page, dom) = page(
        "<div class=editor style='position: relative; overflow: visible'>\
         <div class=guard style='position: absolute; overflow: hidden; contain: strict; width: 300px; height: 200px'></div>\
         <div class=overflowing style='position: absolute; top: 0; left: 0'>\
         <div id=widget style='position: absolute; z-index: 50; padding: 10px; top: 40px; left: 60px; max-width: 500px'>\
         <h2>Text</h2><hr></div></div></div>",
    );
    page.extend_stylesheets(vec![
        "body { margin: 0 } table { width: 100% } \
         .key { width: 1px; min-width: 150px; padding-right: 10px; white-space: nowrap; vertical-align: top } \
         .value { font-family: monospace; word-break: break-word }"
            .to_string(),
    ]);
    let id = |name: &str| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    let widget = id("widget");
    assert!(page.rect(widget).is_some());
    let element = |name: &str| dom.borrow_mut().create_element(name).unwrap();
    let table = element("table");
    dom.borrow_mut()
        .set_attribute(table, "class", "tiw-metadata-table")
        .unwrap();
    let group = element("tbody");
    let mut rows = Vec::new();
    for (key, value) in [("language", "markdown"), ("standard token type", "Other")] {
        let row = element("tr");
        for (class, text) in [("key", key), ("value", value)] {
            let cell = element("td");
            dom.borrow_mut()
                .set_attribute(cell, "class", class)
                .unwrap();
            let content = dom.borrow_mut().create_text(text);
            dom.borrow_mut().append_child(cell, content).unwrap();
            dom.borrow_mut().append_child(row, cell).unwrap();
        }
        dom.borrow_mut().append_child(group, row).unwrap();
        rows.push(row);
    }
    dom.borrow_mut().append_child(table, group).unwrap();
    dom.borrow_mut().append_child(widget, table).unwrap();
    for row in rows {
        let cell = dom.borrow().first_child(row).unwrap();
        let cell = page.rect(cell).unwrap();
        assert_eq!(
            page.rect(row).map(|row| (row.x, row.y, row.height)),
            Some((cell.x, cell.y, cell.height)),
            "{}",
            page.describe()
        );
    }
    assert!(page.rect(group).is_some());
}

#[test]
fn table_rows_built_after_layout_have_client_rects() {
    // VS Code's token inspector builds its table of rows in a widget laid
    // out already; the rows and their group span their cells, as
    // Chromium's row boxes do.
    let (page, dom) = page(
        "<div id=widget style='position: absolute; z-index: 50; padding: 10px; left: 20px; top: 30px'>\
         <table><tbody id=static-group><tr id=static-row>\
         <td id=static-cell style='width: 1px; min-width: 150px; white-space: nowrap'>a</td><td>b</td>\
         </tr></tbody></table></div>",
    );
    page.extend_stylesheets(vec!["body { margin: 0 }".to_string()]);
    let id = |name: &str| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    let widget = id("widget");
    let cell = page.rect(id("static-cell")).unwrap();
    let row = page.rect(id("static-row")).unwrap();
    assert_eq!((row.x, row.y, row.height), (cell.x, cell.y, cell.height));
    assert!(page.rect(id("static-group")).is_some());
    // The same table, built by scripts.
    let element = |name: &str| dom.borrow_mut().create_element(name).unwrap();
    let table = element("table");
    let group = element("tbody");
    let row = element("tr");
    let mut cells = Vec::new();
    for text in ["language", "markdown"] {
        let cell = element("td");
        let content = dom.borrow_mut().create_text(text);
        dom.borrow_mut().append_child(cell, content).unwrap();
        dom.borrow_mut().append_child(row, cell).unwrap();
        cells.push(cell);
    }
    dom.borrow_mut().append_child(group, row).unwrap();
    dom.borrow_mut().append_child(table, group).unwrap();
    dom.borrow_mut().append_child(widget, table).unwrap();
    let cell = page.rect(cells[0]).unwrap();
    let built = page.rect(row);
    assert_eq!(
        built.map(|row| (row.x, row.y, row.height)),
        Some((cell.x, cell.y, cell.height))
    );
    assert!(page.rect(group).is_some());
    // The page's description shows them there too.
    let described = page.describe();
    assert!(
        described
            .lines()
            .filter(|line| line.trim_start().starts_with("<tr"))
            .all(|line| line.contains(" @")),
        "{described}"
    );
    // A row group without cells has no rect, and its description says so.
    let empty = element("tbody");
    dom.borrow_mut().append_child(table, empty).unwrap();
    assert_eq!(page.rect(empty), None);
    let described = page.describe();
    assert!(
        described
            .lines()
            .any(|line| line.trim_start().starts_with("<tbody> norect:no-cells")),
        "{described}"
    );
}

#[test]
fn descriptions_list_open_shadow_trees_before_light_children() {
    // VS Code's menus are in open shadow trees, which the description
    // shows, as DevTools does; closed ones stay hidden.
    let (page, dom) = page("<div id=host><p id=light>a</p></div><div id=closed></div>");
    let id = |name: &str| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    let (host, closed) = (id("host"), id("closed"));
    let open = dom
        .borrow_mut()
        .attach_shadow(host, nativeboat_dom::ShadowRootMode::Open, false)
        .unwrap();
    let hidden = dom
        .borrow_mut()
        .attach_shadow(closed, nativeboat_dom::ShadowRootMode::Closed, false)
        .unwrap();
    for (root, name) in [(open, "menu"), (hidden, "secret")] {
        let inner = dom.borrow_mut().create_element("span").unwrap();
        dom.borrow_mut().set_attribute(inner, "id", name).unwrap();
        dom.borrow_mut().append_child(root, inner).unwrap();
    }
    let slot = dom.borrow_mut().create_element("slot").unwrap();
    dom.borrow_mut().append_child(open, slot).unwrap();
    let described = page.describe();
    let lines: Vec<&str> = described
        .lines()
        .filter(|line| line.contains("id=\"") || line.trim_start().starts_with("<slot"))
        .collect();
    let indent = |line: &str| line.len() - line.trim_start().len();
    let host_line = lines
        .iter()
        .position(|line| line.contains("id=\"host\""))
        .unwrap();
    assert!(lines[host_line + 1].contains("id=\"menu\""), "{described}");
    assert!(
        lines[host_line + 2].trim_start().starts_with("<slot"),
        "{described}"
    );
    assert!(lines[host_line + 3].contains("id=\"light\""), "{described}");
    for line in &lines[host_line + 1..=host_line + 3] {
        assert_eq!(indent(line), indent(lines[host_line]) + 2, "{described}");
    }
    assert!(!described.contains("secret"), "{described}");
}

#[test]
fn svg_elements_have_client_rects_from_their_geometry() {
    // As Chromium gives them: VS Code's source control graph measures its
    // circles, whose bounding boxes leave their strokes out.
    let (page, dom) = page(
        "<svg id=graph width=22 height=22><circle id=outer cx=11 cy=11 r=7 stroke-width=2 />\
         <circle id=inner cx=11 cy=11 r=2 stroke-width=4 /></svg>\
         <svg id=scaled width=40 height=40 viewBox='0 0 20 20'><g transform='translate(5 0)'>\
         <rect id=rect x=1 y=2 width=4 height=3 transform='translate(0 1)' /></g>\
         <defs><rect id=defined width=5 height=5 /></defs>\
         <svg x=2 y=2 width=10 height=10 viewBox='0 0 5 5'><rect id=nested width=1 height=1 /></svg>\
         <g style='display:none'><rect id=hidden width=5 height=5 /></g></svg>",
    );
    page.extend_stylesheets(vec![
        "body { margin: 0 } svg { display: block; padding: 1px }".to_string(),
    ]);
    let id = |name: &str| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    let bounds = |name: &str| {
        page.rect(id(name))
            .map(|rect| (rect.x, rect.y, rect.width, rect.height))
    };
    assert_eq!(bounds("graph"), Some((0.0, 0.0, 24.0, 24.0)));
    assert_eq!(bounds("outer"), Some((5.0, 5.0, 14.0, 14.0)));
    assert_eq!(bounds("inner"), Some((10.0, 10.0, 4.0, 4.0)));
    // The `viewBox` doubles the rectangle, moved by both transforms.
    assert_eq!(bounds("rect"), Some((13.0, 31.0, 8.0, 6.0)));
    assert_eq!(bounds("defined"), None);
    // A nested `<svg>` doubles its content again.
    assert_eq!(bounds("nested"), Some((5.0, 29.0, 4.0, 4.0)));
    assert_eq!(bounds("hidden"), None);
    // The page's description shows them there too.
    let described = page.describe();
    assert!(
        described
            .lines()
            .any(|line| line.contains("id=\"outer\"") && line.contains("> @5,5 14x14")),
        "{described}"
    );
    // It tells why an SVG element has none.
    assert!(
        described
            .lines()
            .any(|line| line.contains("id=\"hidden\"") && line.contains(" norect:")),
        "{described}"
    );
}

#[test]
fn svg_elements_in_list_rows_have_client_rects() {
    // VS Code's source control graph: its list renderer builds each row's
    // `<svg>`, sized by its style, with paths and then circles, in rows
    // positioned in a translated, strictly contained list.
    let (page, dom) = page(
        "<div class='monaco-list' style='position: relative; width: 253px; height: 282px'>\
         <div class='scrollable' style='position: relative; overflow: hidden; height: 100%'>\
         <div class='rows' style='transform: translate3d(0px, 0px, 0px); contain: strict; \
         overflow: hidden; height: 22px; left: 0px; top: -0px; position: relative'>\
         <div class='row' style='position: absolute; top: 0px; height: 22px; line-height: 22px; \
         width: 100%; padding-left: 4px'><div class='tl-row' style='position: relative; height: 100%'>\
         <div class='history-item' style='display: flex; height: 22px' id=item></div>\
         </div></div></div></div></div>",
    );
    page.extend_stylesheets(vec![
        "body { margin: 0 } .graph-container { display: flex; flex-shrink: 0; height: 22px }"
            .to_string(),
    ]);
    let item = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "item")
        .unwrap();
    assert!(page.rect(item).is_some());
    let svg_namespace = nativeboat_dom::Namespace::Svg;
    let (outer, inner) = {
        let mut tree = dom.borrow_mut();
        let container = tree.create_element("div").unwrap();
        tree.set_attribute(container, "class", "graph-container current")
            .unwrap();
        let svg = tree.create_element_ns(svg_namespace, "svg").unwrap();
        tree.set_attribute(svg, "class", "graph").unwrap();
        tree.set_attribute(svg, "style", "height: 22px; width: 22px;")
            .unwrap();
        let path = tree.create_element_ns(svg_namespace, "path").unwrap();
        tree.set_attribute(path, "d", "M 11 11 V 22").unwrap();
        tree.append_child(svg, path).unwrap();
        let mut circle = |radius: &str, stroke: &str| {
            let circle = tree.create_element_ns(svg_namespace, "circle").unwrap();
            tree.set_attribute(circle, "cx", "11").unwrap();
            tree.set_attribute(circle, "cy", "11").unwrap();
            tree.set_attribute(circle, "r", radius).unwrap();
            tree.set_attribute(circle, "style", stroke).unwrap();
            tree.append_child(svg, circle).unwrap();
            circle
        };
        let outer = circle("7", "stroke-width: 2px; fill: red;");
        let inner = circle("3", "stroke-width: 4px;");
        tree.append_child(container, svg).unwrap();
        tree.append_child(item, container).unwrap();
        (outer, inner)
    };
    let bounds = |node| {
        page.rect(node)
            .map(|rect| (rect.x, rect.y, rect.width, rect.height))
    };
    // The row's padding moves the graph 4 in, as in VS Code's at (53, 400)
    // in a list at (49, 400).
    assert_eq!(bounds(outer), Some((8.0, 4.0, 14.0, 14.0)));
    assert_eq!(bounds(inner), Some((12.0, 8.0, 6.0, 6.0)));
}

#[test]
fn geometry_styles_and_painting_retain_the_live_document_ids() {
    let (page, dom) = page("<main id='editor'>hello</main>");
    page.extend_stylesheets(vec!["body { margin: 0 } #editor { box-sizing: border-box; width: 200px; height: 100px; padding: 10px; border: 2px solid black; --accent: red; color: red }".to_string()]);
    let editor = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "editor")
        .unwrap();
    let bounds = page.rect(editor).unwrap();
    assert_eq!((bounds.width, bounds.height), (200.0, 100.0));
    assert_eq!(
        page.client(editor),
        Some(Rect {
            x: 2.0,
            y: 2.0,
            width: 196.0,
            height: 96.0
        })
    );
    assert_eq!(page.computed_style_value(editor, "--accent"), "red");
    assert!(
        page.computed_style(editor)
            .iter()
            .any(|(name, _)| name == "color")
    );
    assert_eq!(page.element_from_point(20.0, 20.0), Some(editor));
    assert!(page.scene().unwrap().client_rect(editor).is_some());
    let style = page
        .rendered
        .borrow()
        .as_ref()
        .unwrap()
        .styles
        .get(editor)
        .unwrap()
        .clone();
    let text = dom.borrow().first_child(editor).unwrap();
    dom.borrow_mut().set_data(text, "world");
    assert_eq!(page.rect(editor).unwrap().width, 200.0);
    let cached = page.rendered().unwrap();
    assert!(Rc::ptr_eq(&style, cached.styles.get(editor).unwrap()));
    assert_eq!(cached.layout.runs[0].text, "world");
    let scene_before = page.scene().unwrap();
    dom.borrow_mut()
        .set_attribute(editor, "style", "width: 300px")
        .unwrap();
    assert_eq!(page.rect(editor).unwrap().width, 300.0);
    assert_eq!(scene_before.client_rect(editor).unwrap().width, 200.0);
}

#[test]
fn viewport_and_cssom_changes_invalidate_cached_geometry() {
    let (page, dom) = page(
        "<style id='theme'>body { margin: 0 } #editor { width: 50vw; height: 30px }</style><main id='editor'></main>",
    );
    let editor = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "editor")
        .unwrap();
    let theme = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "theme")
        .unwrap();
    assert_eq!(page.rect(editor).unwrap().width, 400.0);
    page.set_viewport(400.0, 300.0);
    assert_eq!(page.rect(editor).unwrap().width, 200.0);
    assert!(page.match_media("(max-width: 500px)"));
    page.sheet_rules(theme, "#editor { width: 120px }");
    assert_eq!(page.rect(editor).unwrap().width, 120.0);
    // Rules inserted after it win; a deleted one no longer applies, and
    // indexes past the end insert last or delete nothing.
    page.sheet_rule_inserted(theme, 5, "#editor { width: 140px }");
    assert_eq!(page.rect(editor).unwrap().width, 140.0);
    page.sheet_rule_inserted(theme, 0, "#editor { width: 90px }");
    assert_eq!(page.rect(editor).unwrap().width, 140.0);
    page.sheet_rule_deleted(theme, 2);
    page.sheet_rule_deleted(theme, 9);
    assert_eq!(page.rect(editor).unwrap().width, 120.0);
    page.sheet_rules(theme, "");
    page.sheet_rule_deleted(theme, 0);
    assert_eq!(page.rect(editor).unwrap().width, 200.0);
    let mut environment = page.environment.get();
    environment.media.dark = true;
    page.set_environment(environment);
    assert!(page.match_media("(prefers-color-scheme: dark)"));
}

#[test]
fn the_titlebar_area_sets_environment_variables() {
    let (page, dom) = page(
        "<style>body { margin: 0 } #bar { width: env(titlebar-area-width, 10px); height: 1px }</style><div id='bar'></div>",
    );
    let bar = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "bar")
        .unwrap();
    assert_eq!(page.rect(bar).unwrap().width, 10.0);
    assert_eq!(Page::titlebar_area(&page), None);
    page.set_titlebar_area(Some([0.0, 0.0, 663.0, 34.0]));
    assert_eq!(page.rect(bar).unwrap().width, 663.0);
    assert_eq!(Page::titlebar_area(&page), Some([0.0, 0.0, 663.0, 34.0]));
}

#[test]
fn pseudo_elements_have_computed_styles_with_or_without_content() {
    // As Chromium gives them to getComputedStyle: VS Code measures its
    // connected tab's shoulders from `::after` and `::before` widths.
    let (page, dom) = page(
        "<style>#fill { width: 130px } #fill::after { content: ''; width: 7px } #fill::before { width: 6px }</style><div id='fill'></div>",
    );
    let fill = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "fill")
        .unwrap();
    let value = |pseudo: &str, name: &str| page.computed_pseudo_style_value(fill, pseudo, name);
    assert_eq!(value("::after", "width"), "7px");
    assert_eq!(value("::after", "content"), "\"\"");
    assert_eq!(value("::before", "width"), "6px");
    assert_eq!(value("::before", "content"), "none");
    assert_eq!(value(":before", "width"), "6px");
    assert_eq!(value("after", "width"), "7px");
    // Nothing styles `::marker` here: it inherits from the element.
    assert_eq!(value("::marker", "width"), "auto");
    assert_eq!(value("::nope", "width"), "");
    assert!(page.computed_pseudo_style(fill, "::nope").is_empty());
    assert!(
        page.computed_pseudo_style(fill, "::after")
            .contains(&("width".to_string(), "7px".to_string()))
    );
    assert_eq!(page.computed_style_value(fill, "width"), "130px");
}

#[test]
fn transforms_resolve_to_their_matrices() {
    // As Chromium gives them to getComputedStyle: percentages resolve
    // against the border box, and translations are unzoomed. VS Code's
    // composite bar items read `matrix(1, 0, 0, 1, 0, -12)` in Electron.
    let (page, dom) = page(
        "<style>body { margin: 0 } div { width: 10px; height: 10px } \
         #a { width: 80px; height: 24px; transform: translate(0px, -50%) } \
         #b { transform: translate(-50%, 4px) scale(2) } #z { zoom: 2 } \
         #d { transform: translateX(5px) }</style>\
         <div id='a'></div><div id='b'></div><div id='c'></div><div id='z'><div id='d'></div></div>",
    );
    let value = |id: &str| {
        let node = dom.borrow().get_element_by_id(Dom::DOCUMENT, id).unwrap();
        page.computed_style_value(node, "transform")
    };
    assert_eq!(value("a"), "matrix(1, 0, 0, 1, 0, -12)");
    assert_eq!(value("b"), "matrix(2, 0, 0, 2, -5, 4)");
    assert_eq!(value("c"), "none");
    assert_eq!(value("d"), "matrix(1, 0, 0, 1, 5, 0)");
    assert!(
        page.describe()
            .contains("transform:matrix(1, 0, 0, 1, 0, -12)")
    );
}

#[test]
fn generated_boxes_resolve_their_sizes_against_their_layout() {
    // As Chromium's: an automatic size is the used one, in pixels.
    let (page, dom) = page(
        "<style>#e { width: 130px } #e::after { content: ''; display: block; height: 3px } \
         #e::before { content: 'ab'; width: 10px }</style><div id='e'></div>",
    );
    let e = dom.borrow().get_element_by_id(Dom::DOCUMENT, "e").unwrap();
    let value = |pseudo: &str, name: &str| page.computed_pseudo_style_value(e, pseudo, name);
    assert_eq!(value("::after", "width"), "130px");
    assert_eq!(value("::after", "height"), "3px");
    // An inline one has no box of its own: its specified width stands.
    assert_eq!(value("::before", "width"), "10px");
    // Nothing is generated without content.
    assert_eq!(value("::marker", "width"), "auto");
}

#[test]
fn reduced_motion_restyles_the_page() {
    let (page, dom) = page(
        "<style>body { margin: 0 } #box { height: 10px } @media (prefers-reduced-motion: reduce) { #box { height: 20px } }</style><div id='box'></div>",
    );
    let id = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "box")
        .unwrap();
    assert_eq!(page.rect(id).unwrap().height, 10.0);
    assert!(!page.match_media("(prefers-reduced-motion: reduce)"));
    page.set_reduced_motion(true);
    assert_eq!(page.rect(id).unwrap().height, 20.0);
    assert!(page.match_media("(prefers-reduced-motion: reduce)"));
}

#[test]
fn the_windows_scrollbars_leave_media_queries_and_viewport_units_the_whole_window() {
    // As in Chromium: the root lays out in what the window's scrollbars
    // leave, and its client width is that, while media queries, `vw` and
    // the viewport itself include the bars.
    let (page, dom) = page("<main id='editor'></main><div id='wide'></div>");
    page.extend_stylesheets(vec![
        "body { margin: 0 } #wide { width: 100vw; height: 1px }          @media (min-width: 800px) { #editor { height: 10px } }"
            .to_string(),
    ]);
    let id = |name: &str| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    let root = dom.borrow().document_element().unwrap();
    page.set_scrollbar_room((15.0, 15.0));
    assert_eq!(page.rect(id("editor")).unwrap().width, 785.0);
    assert_eq!(page.rect(id("editor")).unwrap().height, 10.0);
    assert_eq!(page.rect(id("wide")).unwrap().width, 800.0);
    let client = page.client(root).unwrap();
    assert_eq!((client.width, client.height), (785.0, 585.0));
    assert_eq!(page.viewport(), (800.0, 600.0));
    assert!(page.match_media("(min-width: 800px)"));
    page.set_scrollbar_room((0.0, 0.0));
    assert_eq!(page.rect(id("editor")).unwrap().width, 800.0);
}

#[test]
fn sizes_are_read_from_the_layout_without_painting_it() {
    let (page, dom) = page("<main id='editor'>text</main>");
    page.extend_stylesheets(vec![
        "main { width: 120px; height: 30px; padding: 5px }".to_string(),
    ]);
    let editor = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "editor")
        .unwrap();
    let client = page.client(editor).unwrap();
    assert_eq!((client.width, client.height), (130.0, 40.0));
    assert!(page.scroll_size(editor).is_some());
    assert_eq!(page.computed_style_value(editor, "width"), "120px");
    assert!(page.rendered.borrow().is_none());
    // The scene is painted from the same layout.
    let laid_out = page.laid_out().unwrap();
    assert!(page.scene().is_some());
    assert!(Rc::ptr_eq(
        &page.rendered.borrow().as_ref().unwrap().layout,
        &laid_out
    ));
    // A new document version is laid out again.
    dom.borrow_mut()
        .set_attribute(editor, "style", "width: 60px")
        .unwrap();
    assert_eq!(page.client(editor).unwrap().width, 70.0);
    assert!(!Rc::ptr_eq(&page.laid_out().unwrap(), &laid_out));
}

#[test]
fn transparent_frames_show_their_scrollbars() {
    let (page, _) = page("<p>loose</p>");
    page.set_transparent(true);
    let painted = page.painted_areas().unwrap();
    assert!(!painted.iter().any(|area| area.0 >= 780.0));
    page.set_scrollbar_room((15.0, 17.0));
    let painted = page.painted_areas().unwrap();
    assert!(painted.contains(&(783.0, 0.0, 17.0, 600.0)));
    assert!(painted.contains(&(0.0, 585.0, 783.0, 15.0)));
}

#[test]
fn transparent_windows_leave_the_canvas_clear() {
    let (page, _) = page("<p>loose</p>");
    let canvas = |page: &DocumentPage| match page.scene().unwrap().tree.root.items.first() {
        Some(DisplayItem::Fill { color, .. }) => *color,
        other => panic!("the canvas fill: {other:?}"),
    };
    assert_eq!(canvas(&page), Color::WHITE);
    page.set_transparent(true);
    page.set_transparent(true);
    assert_eq!(canvas(&page), Color::TRANSPARENT);
    page.set_transparent(false);
    assert_eq!(canvas(&page), Color::WHITE);
}

#[test]
fn text_queries_and_color_parsing_use_the_native_scene() {
    let (page, dom) = page("<main id='editor'>hello</main>");
    page.extend_stylesheets(vec![
        "body { margin: 0 } main { font: 16px monospace; line-height: 16px }".to_string(),
    ]);
    let editor = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "editor")
        .unwrap();
    let text = dom.borrow().first_child(editor).unwrap();
    assert!(!page.text_rects(text, 0, 5).is_empty());
    assert!(page.caret_from_point(8.0, 8.0).is_some());
    assert!(page.scroll_size(editor).is_some());
    assert_eq!(page.parse_color("#ff0000"), Some([255.0, 0.0, 0.0, 1.0]));
    assert!(page.parse_color("invalid-color").is_none());
}

#[test]
fn scrolling_honors_alignment_and_native_scroll_limits() {
    let (page, dom) = page(
        "<div id='container'><div style='height:180px'></div><div id='target' style='height:20px'></div><div style='height:200px'></div></div>",
    );
    page.extend_stylesheets(vec![
        "body{margin:0} #container{width:100px;height:100px;overflow:auto}".to_string(),
    ]);
    let container = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "container")
        .unwrap();
    let target = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "target")
        .unwrap();
    for (alignment, expected) in [
        (ScrollAlign::Start, 180.0),
        (ScrollAlign::Center, 140.0),
        (ScrollAlign::End, 100.0),
        (ScrollAlign::Nearest, 100.0),
    ] {
        dom.borrow_mut().set_scroll(container, 0.0, 0.0);
        page.scroll_into_view(target, alignment, ScrollAlign::Nearest);
        assert_eq!(dom.borrow().scroll(container).1, expected, "{alignment:?}");
    }
    let revision = page.revision();
    page.set_viewport(800.0, 600.0);
    assert_eq!(page.revision(), revision);
}

#[test]
fn only_the_containing_block_chain_scrolls_to_an_element() {
    // VS Code's menubar: focusing an item of a menu fixed inside a clipped
    // bar leaves the bar where it is, as an absolute box inside a scroller
    // that does not hold it does; one it holds still scrolls.
    let (page, dom) = page(
        "<div id='bar'><div class='wide'></div><div id='menu'><a id='item'></a></div></div>\
         <div id='outer'><div id='scroller'><div class='wide'></div><b id='lost'></b></div></div>\
         <div id='holder'><div class='wide'></div><b id='held'></b></div>\
         <div id='shift'><div class='wide'></div><div id='moved'><a id='inner'></a></div></div>",
    );
    page.extend_stylesheets(vec![
        "body { margin: 0 } .wide { width: 300px; height: 10px } \
         #bar, #scroller, #holder, #shift { width: 100px; height: 40px; overflow: hidden } \
         #menu { position: fixed; top: 50px; left: 250px } a, b { display: block; width: 10px; height: 10px } \
         #outer { position: relative } #lost { position: absolute; left: 250px; top: 0 } \
         #holder { position: relative } #held { position: absolute; left: 250px; top: 0 } \
         #shift { transform: translateX(0) } #moved { position: fixed; left: 250px; top: 0 }"
            .to_string(),
    ]);
    let id = |name: &str| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    for (target, scroller, left) in [
        ("item", "bar", 0.0),
        ("lost", "scroller", 0.0),
        ("held", "holder", 160.0),
        ("inner", "shift", 160.0),
    ] {
        page.scroll_into_view(id(target), ScrollAlign::Nearest, ScrollAlign::Nearest);
        assert_eq!(dom.borrow().scroll(id(scroller)).0, left, "{target}");
    }
}

#[test]
fn app_regions_mark_the_parts_of_a_frameless_window_that_drag_it() {
    let (page, _) = page(
        "<header id='title'><span>MarkText</span><button>x</button></header><main>text</main>",
    );
    page.extend_stylesheets(vec!["body { margin: 0 } header { height: 30px; -webkit-app-region: drag } button { width: 20px; height: 20px; app-region: no-drag }".to_string()]);
    assert!(page.drags(5.0, 5.0));
    assert!(page.drags(100.0, 25.0));
    assert!(!page.drags(1.0, 40.0));
    assert!(!page.drags(500.0, 500.0));

    let empty = DocumentPage::new(
        Rc::new(BlankPage {
            url: "file:///editor.html".to_string(),
            viewport: (800.0, 600.0),
        }),
        Rc::new(Measurer),
    );
    assert!(!empty.drags(5.0, 5.0));
}

#[test]
fn content_painted_over_a_native_control_takes_the_pointer() {
    // VS Code's editor keeps a transparent text area of `z-index: -10`
    // under its lines of text: a press on the text reaches the page.
    let (page, dom) = page(
        "<div id=editor><textarea id=hidden></textarea><span id=line>text</span></div>\
         <textarea id=field></textarea>",
    );
    page.extend_stylesheets(vec![
        "body { margin: 0 } #editor { position: relative; z-index: 0; height: 40px } \
         #hidden { position: absolute; left: 0; top: 0; width: 100px; height: 30px; z-index: -10 } \
         #line { position: absolute; left: 0; top: 0; width: 60px; height: 20px; display: block } \
         #field { display: block; width: 100px; height: 30px }"
            .to_string(),
    ]);
    let id = |name: &str| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    assert!(!page.drags(5.0, 5.0));
    assert!(page.above_control(id("hidden"), 10.0, 10.0));
    assert!(!page.above_control(id("hidden"), 80.0, 10.0));
    assert!(!page.above_control(id("field"), 10.0, 50.0));
}

#[test]
fn selections_and_the_caret_paint_over_editable_text() {
    let (page, dom) = page("<div id='editor' contenteditable>hello world</div>");
    page.extend_stylesheets(vec!["body { margin: 0 }".to_string()]);
    let items = |page: &DocumentPage| page.scene().unwrap().tree.root.items.clone();
    let (editor, text) = {
        let dom = dom.borrow();
        let editor = dom.get_element_by_id(Dom::DOCUMENT, "editor").unwrap();
        (editor, dom.first_child(editor).unwrap())
    };
    let fills = |items: &[nativeboat_ir::DisplayItem]| {
        items
            .iter()
            .filter(|item| matches!(item, nativeboat_ir::DisplayItem::Fill { .. }))
            .count()
    };
    let unselected = fills(&items(&page));
    // A selection over "world".
    {
        let mut dom = dom.borrow_mut();
        let range = dom.create_range((text, 6), (text, 11));
        dom.set_selection(Some(range));
    }
    assert_eq!(fills(&items(&page)), unselected + 1);
    // A collapsed selection in the focused editing host is a caret.
    {
        let mut dom = dom.borrow_mut();
        let range = dom.create_range((text, 2), (text, 2));
        dom.set_selection(Some(range));
        dom.set_focus(Some(editor), false);
    }
    assert!(
        items(&page)
            .iter()
            .any(|item| matches!(item, nativeboat_ir::DisplayItem::Caret { .. }))
    );
}

#[test]
fn uncommon_queries_and_scroll_positions_follow_the_document() {
    let (page, dom) = page(
        "<div id='container'><div style='height:180px'></div><div id='target' style='height:20px'></div><div id='tall' style='height:150px'></div><div style='height:200px'></div><p id='hidden'>x</p></div>",
    );
    page.extend_stylesheets(vec![
        "body{margin:0} #container{width:100px;height:100px;overflow:auto;scroll-padding-top:10px} #hidden{display:none} #target{color:blue}".to_string(),
    ]);
    assert!(alloc::format!("{page:?}").contains("DocumentPage"));
    let element = |id| dom.borrow().get_element_by_id(Dom::DOCUMENT, id).unwrap();
    let (container, target, tall, hidden) = (
        element("container"),
        element("target"),
        element("tall"),
        element("hidden"),
    );
    // Content above the scrollport scrolls back by the nearest edge; the
    // scroll padding keeps room at the top.
    dom.borrow_mut().set_scroll(container, 0.0, 250.0);
    page.scroll_into_view(target, ScrollAlign::Nearest, ScrollAlign::Nearest);
    assert_eq!(dom.borrow().scroll(container).1, 170.0);
    // Content taller than the scrollport aligns its end when that is in view.
    dom.borrow_mut().set_scroll(container, 0.0, 280.0);
    page.scroll_into_view(tall, ScrollAlign::Nearest, ScrollAlign::Nearest);
    assert!(dom.borrow().scroll(container).1 < 280.0);
    // Elements without boxes do not scroll.
    page.scroll_into_view(hidden, ScrollAlign::Start, ScrollAlign::Start);
    let root = dom.borrow().document_element().unwrap();
    assert_eq!(page.scroll_size(root), Some((800.0, 600.0)));
    assert_eq!(page.computed_style_value(target, "color"), "rgb(0, 0, 255)");
    assert_eq!(page.device_pixel_ratio(), 1.0);
    assert_eq!(page.parse_color("red blue"), None);
    assert_eq!(page.parse_color("currentcolor"), Some([0.0, 0.0, 0.0, 1.0]));
    // A page without a document scrolls nothing.
    let blank = DocumentPage::new(
        Rc::new(BlankPage {
            url: "file:///blank.html".to_string(),
            viewport: (10.0, 10.0),
        }),
        Rc::new(Measurer),
    );
    blank.scroll_into_view(target, ScrollAlign::Start, ScrollAlign::Start);
    assert_eq!(blank.url(), "file:///blank.html");
}

#[test]
fn descriptions_tell_the_containing_blocks_of_out_of_flow_boxes() {
    // Which box placed an absolutely positioned one, for finding why it
    // sits where it does in an application's page.
    let (page, _) = page(
        "<style>body { margin: 0 } .dialog, .plain { transform: translateX(0) } \
         .row, #bare, #fixed, #unclassed { position: absolute; top: 0; width: 4px; height: 4px } \
         #fixed { position: fixed }</style>\
         <div class='dialog box'><div class=row id=row></div></div>\
         <div><div id=bare></div></div><div id=fixed></div>\
         <section><div class=plain><div id=plain></div></div></section>\
         <p style='position: relative'><span id=unclassed></span></p>",
    );
    let described = page.describe();
    let line = |id: &str| {
        described
            .lines()
            .find(|line| line.contains(&alloc::format!("id=\"{id}\"")))
            .unwrap_or_default()
            .to_string()
    };
    assert!(line("row").ends_with(" in:div.dialog.box"), "{described}");
    assert!(line("bare").ends_with(" in:viewport"), "{described}");
    assert!(line("fixed").ends_with(" in:viewport"), "{described}");
    assert!(line("unclassed").ends_with(" in:p"), "{described}");
    assert!(!line("plain").contains(" in:"), "{described}");
}

#[test]
fn images_that_fail_to_load_lay_out_broken() {
    // A local picture that does not load is broken at once; a network one
    // waits for its download, which may fail or be cancelled, as VS Code's
    // main process cancels remote SVG images.
    let (page, dom) = page(
        "<img id=local src=missing.png width=300>\
         <img id=remote src='https://host/badge.svg' width=300>",
    );
    page.extend_stylesheets(vec!["body { margin: 0 }".to_string()]);
    let id = |name: &str| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    let size = |name: &str| page.rect(id(name)).map(|rect| (rect.width, rect.height));
    assert_eq!(size("local"), Some((16.0, 16.0)));
    assert_eq!(size("remote"), Some((300.0, 0.0)));
    nativeboat_native::web::Page::image_failed(&page, "https://host/badge.svg");
    // Learning it again changes nothing.
    nativeboat_native::web::Page::image_failed(&page, "https://host/badge.svg");
    assert_eq!(size("remote"), Some((16.0, 16.0)));
}

#[test]
fn style_queries_skip_layout_and_new_style_elements_parse_alone() {
    let (page, dom) = page("<head><style>p { color: red }</style></head><p id='p'>text</p>");
    page.extend_stylesheets(vec!["body { margin: 0 }".to_string()]);
    let p = dom.borrow().get_element_by_id(Dom::DOCUMENT, "p").unwrap();
    assert!(page.scene().is_some());
    let first_sheets = page.parsed.borrow().as_ref().unwrap().sheets.clone();
    // A style query after a change computes styles, not the layout.
    dom.borrow_mut()
        .set_attribute(p, "style", "color: blue")
        .unwrap();
    assert_eq!(page.computed_style_value(p, "color"), "rgb(0, 0, 255)");
    let laid_out = page.rendered.borrow().as_ref().unwrap().styles.clone();
    let styled = page.styled.borrow().as_ref().unwrap().styles.clone();
    assert!(!Rc::ptr_eq(&laid_out, &styled));
    // A new `<style>` element is parsed; the others are reused.
    let head = dom
        .borrow()
        .document_element()
        .and_then(|html| dom.borrow().first_child(html))
        .unwrap();
    let style = dom.borrow_mut().create_element("style").unwrap();
    let text = dom.borrow_mut().create_text("p { margin: 1px }");
    dom.borrow_mut().append_child(style, text).unwrap();
    dom.borrow_mut().append_child(head, style).unwrap();
    assert!(page.scene().is_some());
    let sheets = page.parsed.borrow().as_ref().unwrap().sheets.clone();
    assert_eq!(sheets.len(), 3);
    assert!(Rc::ptr_eq(&sheets[0], &first_sheets[0]));
    assert!(Rc::ptr_eq(&sheets[1], &first_sheets[1]));
}

#[test]
fn zoomed_elements_report_geometry_in_their_own_coordinates() {
    // VS Code counter-zooms its title bar in a zoomed window: the bar's
    // content lays out larger, and scripts measure it unzoomed.
    let (page, dom) = page(
        "<div id=bar><div id=counter><span id=item>File</span></div></div><p id=plain>x</p>\
         <iframe id=frame></iframe>",
    );
    page.extend_stylesheets(vec![
        "body { margin: 0 } #plain { margin: 0 } #bar { height: 42px } \
         #counter { zoom: 1.2; height: 100%; width: 50%; display: flex } \
         #item { display: block; width: 35px; height: 20px; margin-top: 5px; padding: 0 5px } \
         #frame { zoom: 2; border: 0 }"
            .to_string(),
    ]);
    let id = |name: &str| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    let bounds = |name: &str| {
        page.rect(id(name)).map(|rect| {
            let round = |value: f32| (value * 100.0).round() / 100.0;
            (
                round(rect.x),
                round(rect.y),
                round(rect.width),
                round(rect.height),
            )
        })
    };
    // Percentages take the parent's size as laid out, so the counter
    // zoomed bar is as tall as its parent: 42 laid out, 35 its own.
    assert_eq!(bounds("bar"), Some((0.0, 0.0, 800.0, 42.0)));
    assert_eq!(bounds("counter"), Some((0.0, 0.0, 333.33, 35.0)));
    // Boxes lay out in whole device pixels, so these sizes scale to whole
    // pixels: 5 and 20 by 1.2 are 6 and 24.
    assert_eq!(bounds("item"), Some((0.0, 5.0, 45.0, 20.0)));
    assert_eq!(
        page.client(id("item")),
        Some(Rect {
            x: 0.0,
            y: 0.0,
            width: 45.0,
            height: 20.0
        })
    );
    assert_eq!(page.computed_style_value(id("item"), "width"), "35px");
    assert_eq!(page.computed_style_value(id("item"), "margin-top"), "5px");
    assert_eq!(page.computed_style_value(id("counter"), "zoom"), "1.2");
    assert_eq!(bounds("plain").map(|bounds| bounds.1), Some(42.0));
    // Zoom multiplies a replaced element's natural size, so in its own
    // coordinates a frame keeps its 300 by 150.
    assert_eq!(
        bounds("frame").map(|bounds| (bounds.2, bounds.3)),
        Some((300.0, 150.0))
    );
    let described = page.describe();
    assert!(
        described
            .lines()
            .any(|line| line.contains("id=\"item\"") && line.contains("> @0,5 45x20")),
        "{described}"
    );
}

#[test]
fn printing_lays_out_print_styles_between_margins_and_breaks_between_lines() {
    let lines: String = (0..10)
        .map(|index| alloc::format!("<p>line {index}</p>"))
        .collect();
    let (page, _) = page(&alloc::format!("<main id=screen>screen only</main>{lines}"));
    page.extend_stylesheets(vec![
        "body { margin: 0 } p { margin: 0; line-height: 30px } \
         @media print { #screen { display: none } } \
         @page { margin: 10px 20px }"
            .to_string(),
    ]);
    let screen = page.environment.get();
    let layout = page.print_layout((240.0, 120.0), [None; 4]).unwrap();
    assert_eq!(layout.margins, [10.0, 20.0, 10.0, 20.0]);
    assert_eq!(layout.content, (200.0, 100.0));
    // The line from 90 to 120 starts the second page instead of being cut.
    assert_eq!(&layout.breaks[..3], [0.0, 90.0, 180.0]);
    let texts: Vec<&str> = layout
        .tree
        .root
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        !texts.iter().any(|text| text.contains("screen")),
        "{texts:?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("line 9")),
        "{texts:?}"
    );
    // The screen layout comes back.
    assert_eq!(page.environment.get(), screen);
    assert!(
        page.scene()
            .unwrap()
            .tree
            .root
            .items
            .iter()
            .any(|item| matches!(
                item,
                DisplayItem::Text { text, .. } if text.contains("screen")
            ))
    );
    // Given margins win, and the default is a centimetre.
    let layout = page
        .print_layout((240.0, 120.0), [Some(0.0), None, Some(0.0), Some(0.0)])
        .unwrap();
    assert_eq!(layout.margins, [0.0, 20.0, 0.0, 0.0]);
    let (bare, _) = self::page("<p>x</p>");
    let layout = bare.print_layout((400.0, 400.0), [None; 4]).unwrap();
    assert_eq!(layout.margins, [96.0 / 2.54; 4]);
    assert_eq!(layout.breaks, [0.0]);
}

#[test]
fn pages_print_into_pdf_documents() {
    use nativeboat_native::app_host::{PrintOutcome, PrintRequest, PrintTarget};
    let (page, _) = self::page("<h1>Printed</h1><p>A page printed into a PDF.</p>");
    let mut request = PrintRequest {
        target: PrintTarget::Pdf,
        paper: Some((210.0, 297.0)),
        landscape: false,
        margins: [None; 4],
        name: "Test document".into(),
        background: true,
    };
    match print_page(&page, 0, &request) {
        Ok(PrintOutcome::Pdf(bytes)) => assert!(bytes.starts_with(b"%PDF")),
        // Windows images without the PDF printer cannot print.
        Err(message) => assert!(message.contains("open the printer"), "{message}"),
        Ok(other) => panic!("{other:?}"),
    }
    request.target = PrintTarget::Printer("No Such Printer 12345".into());
    assert!(
        print_page(&page, 0, &request)
            .unwrap_err()
            .contains("open the printer")
    );
    // A page without a document has nothing to print.
    let blank = DocumentPage::new(
        Rc::new(BlankPage {
            url: "file:///blank.html".to_string(),
            viewport: (10.0, 10.0),
        }),
        Rc::new(Measurer),
    );
    request.target = PrintTarget::Pdf;
    if let Err(message) = print_page(&blank, 0, &request) {
        assert!(
            message.contains("no document") || message.contains("open the printer"),
            "{message}"
        );
    }
}

#[test]
fn printing_without_backgrounds_leaves_out_fills_and_gradients() {
    use nativeboat_ir::{Rect, Surface};
    let fill = DisplayItem::Fill {
        rect: Rect::new(0.0, 0.0, 1.0, 1.0),
        color: nativeboat_css::Color::rgb(1, 2, 3),
        radii: [nativeboat_ir::Corner::SQUARE; 4],
    };
    let gradient = DisplayItem::Gradient {
        rect: Rect::new(0.0, 0.0, 1.0, 1.0),
        angle: 0.0,
        stops: vec![],
        radii: [nativeboat_ir::Corner::SQUARE; 4],
    };
    let mut surface = Surface {
        items: vec![fill.clone(), DisplayItem::PopClip],
        children: vec![Surface {
            items: vec![gradient, DisplayItem::PopOpacity],
            ..Surface::default()
        }],
        ..Surface::default()
    };
    without_backgrounds(&mut surface);
    assert_eq!(surface.items, [DisplayItem::PopClip]);
    assert_eq!(surface.children[0].items, [DisplayItem::PopOpacity]);
}

#[test]
fn background_images_load_for_painting() {
    let url = "data:image/bmp;base64,Qk1GAAAAAAAAADYAAAAoAAAAAgAAAAIAAAABABgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD/AP8AAAD/AAD///8AAA==";
    let inline = url.replace(",", ", ");
    let (page, _) = self::page(&alloc::format!(
        "<i style='display:inline-block;width:16px;height:16px;background:url({url}) no-repeat'></i><span style=\"background:url('{inline}')\">x</span>"
    ));
    let _ = nativeboat_win32::init();
    page.scene().unwrap();
    assert_eq!(nativeboat_win32::image_size(url), Some((2.0, 2.0)));
    assert_eq!(nativeboat_win32::image_size(&inline), Some((2.0, 2.0)));
}

#[test]
fn network_background_images_are_wanted_once_and_shown_when_added() {
    let url = "https://example.test/thumb.bmp";
    let (page, _) = self::page(&alloc::format!(
        "<i style='display:inline-block;width:16px;height:16px;background:url({url})'></i>"
    ));
    let _ = nativeboat_win32::init();
    page.scene().unwrap();
    assert_eq!(page.take_wanted_images(), [url]);
    // Asked for once: later renderings wait for the download.
    page.scene().unwrap();
    assert!(page.take_wanted_images().is_empty());
    let bytes = assets::fetch("", "data:image/bmp;base64,Qk1GAAAAAAAAADYAAAAoAAAAAgAAAAIAAAABABgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD/AP8AAAD/AAD///8AAA==").unwrap();
    assert!(page.image_pixels(url).is_none());
    assert!(page.add_image(url, &bytes));
    assert_eq!(page.image_size(url), Some((2.0, 2.0)));
    // A notification shows the downloaded image's pixels, the top row's
    // second one white.
    let (width, height, pixels) = page.image_pixels(url).unwrap();
    assert_eq!((width, height, pixels.len()), (2, 2, 16));
    assert_eq!(pixels[4..8], [255, 255, 255, 255]);
}

#[test]
fn translucent_overlays_show_what_lies_beneath_them() {
    let (page, _) = self::page(
        "<div id=app><div class=editor>Editor text</div><div class=overlay><div class=dialog>Dialog</div></div></div>",
    );
    page.extend_stylesheets(vec!["html,body{margin:0;height:100%} body{position:fixed;width:100%} body.hidden{overflow:hidden} .editor{position:absolute;inset:0} .overlay{position:fixed;inset:0;z-index:2007;background:rgba(0,0,0,.5);overflow:auto} .dialog{width:100px;height:50px;background:white;margin:40px auto}".to_string()]);
    let document = page.document().unwrap();
    let body = document
        .borrow()
        .get_elements_by_tag_name(nativeboat_dom::Dom::DOCUMENT, "body")[0];
    document
        .borrow_mut()
        .set_attribute(body, "class", "hidden")
        .unwrap();
    let scene = page.scene().unwrap();
    // The overlay scrolls on a surface of its own, which shows what lies
    // beneath it instead of an opaque backdrop.
    let overlay = &scene.tree.root.children[0];
    assert_eq!(overlay.items.first(), Some(&DisplayItem::Beneath));
    // An opaque scroller keeps its backdrop.
    assert!(matches!(
        scene.tree.root.items.first(),
        Some(DisplayItem::Fill { .. })
    ));
}

#[link(name = "ole32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut core::ffi::c_void, model: u32) -> i32;
}

#[test]
fn misspelled_words_of_the_focused_editor_are_underlined() {
    use nativeboat_native::spelling;
    // SAFETY: initializes COM for this test thread, as window loops do.
    unsafe { CoInitializeEx(core::ptr::null_mut(), 2) };
    if !spelling::available_languages()
        .iter()
        .any(|language| language == "en-US")
    {
        return;
    }
    spelling::set_languages(&["en-US".to_string()]);
    let (page, dom) = page(
        "<div id='editor' contenteditable>helo wrld <span id='code' spellcheck='false'>wrld</span></div>",
    );
    page.extend_stylesheets(vec!["body { margin: 0 }".to_string()]);
    let waves = |page: &DocumentPage| {
        page.scene()
            .unwrap()
            .tree
            .root
            .items
            .iter()
            .filter(|item| {
                matches!(
                    item,
                    nativeboat_ir::DisplayItem::Path {
                        stroke: Some(_),
                        ..
                    }
                )
            })
            .count()
    };
    assert_eq!(waves(&page), 0);
    let (editor, text) = {
        let dom = dom.borrow();
        let editor = dom.get_element_by_id(Dom::DOCUMENT, "editor").unwrap();
        (editor, dom.first_child(editor).unwrap())
    };
    {
        let mut dom = dom.borrow_mut();
        dom.set_focus(Some(editor), false);
        let range = dom.create_range((text, 10), (text, 10));
        dom.set_selection(Some(range));
    }
    // "helo" and "wrld", not the text that spellcheck=false excludes.
    assert_eq!(waves(&page), 2);
    // The word being typed at the caret is not marked yet.
    {
        let mut dom = dom.borrow_mut();
        let range = dom.create_range((text, 2), (text, 2));
        dom.set_selection(Some(range));
    }
    assert_eq!(waves(&page), 1);
    assert!(page.spelling_due().is_some());
    // Once typing pauses, the word at the caret is marked too.
    page.spelling_due.set(Some(0.0));
    page.refresh_spelling();
    assert_eq!(waves(&page), 2);
    assert_eq!(page.spelling_due(), None);
    // Context menus find the word a point is in, marked or not yet.
    assert_eq!(page.misspelling(text, 2), Some((0, 4)));
    assert_eq!(page.misspelling(text, 9), Some((5, 9)));
    assert_eq!(page.misspelling(editor, 0), None);
    spelling::set_enabled(false);
    dom.borrow_mut().set_data(text, "helo wrld again");
    assert_eq!(waves(&page), 0);
    spelling::set_enabled(true);
    spelling::set_languages(&[]);
}

#[test]
fn scales_change_the_resolution_and_lay_out_again() {
    let (page, _dom) = page("<p>text</p>");
    page.extend_stylesheets(vec!["body { margin: 0 }".to_string()]);
    let before = page.scene().unwrap();
    page.set_scale(2.0);
    assert!(page.match_media("(min-resolution: 2dppx)"));
    page.set_scale(2.0);
    assert!(!Rc::ptr_eq(&before, &page.scene().unwrap()));
}

#[test]
fn text_changes_keep_styles_and_lay_out_again() {
    let (page, dom) = page("<span id='word'>a</span>");
    page.extend_stylesheets(vec!["body { margin: 0 }".to_string()]);
    let word = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "word")
        .unwrap();
    let before = page.rect(word).unwrap().width;
    let styles = page.styled().unwrap().styles.clone();
    let text = dom.borrow().first_child(word).unwrap();
    dom.borrow_mut().set_data(text, "a longer word");
    // No selector sees the text, so the styles stay; the layout does not.
    assert!(Rc::ptr_eq(&page.styled().unwrap().styles, &styles));
    assert!(page.rect(word).unwrap().width > before);
    dom.borrow_mut().set_attribute(word, "class", "x").unwrap();
    assert!(!Rc::ptr_eq(&page.styled().unwrap().styles, &styles));
}

#[test]
fn style_sheet_links_apply_in_document_order_with_urls_from_their_files() {
    // The sheet is a file in the temporary directory, which the page, in a
    // folder below it, links by a relative path.
    let sheet = nativeboat_win32::temporary_output("css");
    assert!(nativeboat_native::platform::write_file(
        &sheet,
        b"\xef\xbb\xbfp { color: rgb(1, 2, 3); background-image: url('img/x.png') } em { color: rgb(9, 9, 9) }",
    ));
    let (folder, name) = sheet.rsplit_once('\\').unwrap();
    let folder = folder.replace('\\', "/");
    let page = DocumentPage::new(
        Rc::new(BlankPage {
            url: alloc::format!("file:///{folder}/app/index.html"),
            viewport: (800.0, 600.0),
        }),
        Rc::new(Measurer),
    );
    let dom = Rc::new(RefCell::new(Dom::from_document(
        &nativeboat_html::parse_document(&alloc::format!(
            "<head><style>em {{ color: rgb(5, 5, 5) }}</style><link rel=stylesheet href='../{name}'>\
             <link rel='alternate stylesheet' href='../{name}'><link rel=stylesheet media=print href='missing.css'>\
             <style>p {{ color: rgb(4, 4, 4) }}</style></head><p id=p>text <em id=em>e</em></p>"
        )),
    )));
    page.set_document(dom.clone());
    let id = |name: &str| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    // A later `<style>` wins over the link before it, the link over the
    // `<style>` before it.
    assert_eq!(page.computed_style_value(id("p"), "color"), "rgb(4, 4, 4)");
    assert_eq!(page.computed_style_value(id("em"), "color"), "rgb(9, 9, 9)");
    // `url()`s are the sheet's.
    let image = page.computed_style_value(id("p"), "background-image");
    assert!(
        image.contains(&alloc::format!("{folder}/img/x.png")),
        "{image}"
    );
    // Restyles keep the sheet a link loaded; another `media` or `href`
    // loads it again.
    let link = dom.borrow().get_elements_by_tag_name(Dom::DOCUMENT, "link")[0];
    let paragraph = id("p");
    dom.borrow_mut()
        .set_attribute(paragraph, "class", "x")
        .unwrap();
    assert_eq!(page.computed_style_value(id("em"), "color"), "rgb(9, 9, 9)");
    dom.borrow_mut()
        .set_attribute(link, "media", "print")
        .unwrap();
    assert_eq!(page.computed_style_value(id("em"), "color"), "rgb(5, 5, 5)");
    dom.borrow_mut().remove_attribute(link, "media");
    assert_eq!(page.computed_style_value(id("em"), "color"), "rgb(9, 9, 9)");
    dom.borrow_mut()
        .set_attribute(link, "href", "missing.css")
        .unwrap();
    assert_eq!(page.computed_style_value(id("em"), "color"), "rgb(5, 5, 5)");
}

#[test]
fn style_sheets_import_the_sheets_they_name() {
    // Three files in the temporary directory: the linked sheet imports the
    // second beside it, and a `<style>` element imports the third.
    let first = nativeboat_win32::temporary_output("css");
    let second = nativeboat_win32::temporary_output("css");
    let third = nativeboat_win32::temporary_output("css");
    let name = |path: &str| String::from(path.rsplit_once('\\').unwrap().1);
    let folder = first.rsplit_once('\\').unwrap().0.replace('\\', "/");
    let write = |path: &str, text: String| {
        assert!(nativeboat_native::platform::write_file(
            path,
            text.as_bytes()
        ));
    };
    write(
        &first,
        alloc::format!(
            "@charset 'utf-8'; /* a comment */ @import url(\"{}\") screen; @import '{}' print; p {{ color: rgb(1, 1, 1) }}",
            name(&second),
            name(&third)
        ),
    );
    write(
        &second,
        String::from("p, em { color: rgb(2, 2, 2) } em { background-image: url(x.png) }"),
    );
    write(&third, String::from("em { color: rgb(3, 3, 3) }"));
    let page = DocumentPage::new(
        Rc::new(BlankPage {
            url: alloc::format!("file:///{folder}/index.html"),
            viewport: (800.0, 600.0),
        }),
        Rc::new(Measurer),
    );
    let dom = Rc::new(RefCell::new(Dom::from_document(
        &nativeboat_html::parse_document(&alloc::format!(
            "<head><link rel=stylesheet href='{}'><style>@import '{}'; strong {{ color: rgb(4, 4, 4) }}</style></head>\
             <p id=p>p <em id=em>em</em> <strong id=s>s</strong></p>",
            name(&first),
            name(&third)
        )),
    )));
    page.set_document(dom.clone());
    let id = |name: &str| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    // The importing sheet's own rules follow what it imports; the print
    // import does not apply; the `<style>` element's import does.
    assert_eq!(page.computed_style_value(id("p"), "color"), "rgb(1, 1, 1)");
    assert_eq!(page.computed_style_value(id("em"), "color"), "rgb(3, 3, 3)");
    assert_eq!(page.computed_style_value(id("s"), "color"), "rgb(4, 4, 4)");
    let image = page.computed_style_value(id("em"), "background-image");
    assert!(image.contains(&alloc::format!("{folder}/x.png")), "{image}");
}

#[test]
fn empty_inline_elements_alone_on_a_line_sit_where_the_content_starts() {
    // Chromium reports an empty rectangle at the content box's start, as an
    // editor's empty code line, rather than no rectangle.
    let (page, dom) = page(
        "<div id=block><code><span id=empty></span></code></div><div id=gone style='display:none'><span id=hidden></span></div>",
    );
    page.extend_stylesheets(vec![
        "body { margin: 0 } #block { margin-top: 30px; padding: 5px 7px; border: 2px solid }"
            .to_string(),
    ]);
    let id = |name| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    assert_eq!(
        page.rect(id("empty")),
        Some(Rect {
            x: 9.0,
            y: 37.0,
            width: 0.0,
            height: 0.0
        })
    );
    assert_eq!(page.rect(id("hidden")), None);
    assert_eq!(page.rect(id("gone")), None);
}

#[test]
fn container_query_units_follow_their_containers_laid_out_size() {
    let (page, dom) = page(
        "<style>body { margin: 0 } #column { container-type: inline-size; width: 50%; padding: 0 10px }\
         #half { width: 50cqw; height: 10px } #free { width: 10cqw; height: 10px }</style>\
         <div id='column'><div id='half'></div></div><div id='free'></div>",
    );
    let id = |name| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    // Half the column's 400px content box; outside any container the
    // units take the viewport's size.
    assert_eq!(page.rect(id("half")).unwrap().width, 200.0);
    assert_eq!(page.rect(id("free")).unwrap().width, 80.0);
    page.set_viewport(400.0, 300.0);
    assert_eq!(page.rect(id("half")).unwrap().width, 100.0);
    assert_eq!(page.rect(id("free")).unwrap().width, 40.0);
}

#[test]
fn container_rules_apply_by_their_query_containers_size() {
    let (page, dom) = page(
        "<style>body { margin: 0 } .card { container: card / inline-size } #wide { width: 300px } #narrow { width: 100px }\
         .item { width: 10px; height: 10px }\
         @container card (max-width: 200px) { .item { width: 20px } }\
         @container (min-width: 250px) { .item { height: 30px } }\
         @container other (min-width: 1px) { .item { width: 40px } }\
         @container (height > 0px) { .item { height: 50px } }</style>\
         <div class='card' id='wide'><div class='item' id='a'></div></div>\
         <div class='card' id='narrow'><div class='item' id='b'></div></div>\
         <div class='item' id='c'></div>",
    );
    let id = |name| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    let size = |name| {
        let rect = page.rect(id(name)).unwrap();
        (rect.width, rect.height)
    };
    // Named queries choose containers with that name; an element outside
    // any container, and a height query of an inline-size container, match
    // nothing.
    assert_eq!(size("a"), (10.0, 30.0));
    assert_eq!(size("b"), (20.0, 10.0));
    assert_eq!(size("c"), (10.0, 10.0));
}

#[test]
fn container_rules_style_pseudo_elements_of_their_containers() {
    let (page, dom) = page(
        "<style>body { margin: 0 } #box { container-type: inline-size; width: 100px }\
         #box::before { content: ''; display: block; height: 5px }\
         @container (max-width: 150px) { #box::before { height: 25px } }</style>\
         <div id='box'><div id='after'>x</div></div>",
    );
    let id = |name| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    // The pseudo-element's own element is its query container.
    assert_eq!(page.rect(id("after")).unwrap().y, 25.0);
    page.set_viewport(400.0, 300.0);
    assert_eq!(page.rect(id("after")).unwrap().y, 25.0);
}

/// A pseudo-element of a page with container rules keeps the rules outside
/// them its element matched, and follows them as the element changes.
#[test]
fn container_pages_restyle_pseudo_elements_from_their_rules() {
    let (page, dom) = page(
        "<style>body { margin: 0 } #box { container-type: inline-size; width: 100px }         #box::before { content: ''; display: block; height: 5px }         #box.tall::before { height: 15px }         @container (max-width: 150px) { #box::before { width: 10px } }</style>         <div id='box'><div id='after'>x</div></div>",
    );
    let id = |name| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    let boxed = id("box");
    assert_eq!(page.rect(id("after")).unwrap().y, 5.0);
    dom.borrow_mut()
        .set_attribute(boxed, "class", "tall")
        .unwrap();
    assert_eq!(page.rect(id("after")).unwrap().y, 15.0);
    dom.borrow_mut().set_attribute(boxed, "class", "").unwrap();
    assert_eq!(page.rect(id("after")).unwrap().y, 5.0);
}

/// Grid items placed by area name go where `grid-template-areas` names
/// them; a single name in `grid-area` gives all four lines.
#[test]
fn grid_items_are_placed_in_named_areas() {
    let (page, dom) = page(
        "<style>body { margin: 0 } #grid { display: grid; width: 200px;         grid-template-columns: 50px 150px; grid-template-rows: 10px 30px;         grid-template-areas: 'head head' 'side main' }         #a { grid-area: main } #b { grid-area: head } #c { grid-row: side; grid-column: side }</style>         <div id='grid'><div id='a'></div><div id='b'></div><div id='c'></div></div>",
    );
    let id = |name| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    let place = |name| {
        let rect = page.rect(id(name)).unwrap();
        (rect.x, rect.y, rect.width, rect.height)
    };
    assert_eq!(place("a"), (50.0, 10.0, 150.0, 30.0));
    assert_eq!(place("b"), (0.0, 0.0, 200.0, 10.0));
    assert_eq!(place("c"), (0.0, 10.0, 50.0, 30.0));
}

#[test]
fn transitions_present_frame_values_and_report_their_events() {
    let (page, dom) = page("<div id='box'></div>");
    page.extend_stylesheets(vec![
        "body { margin: 0 } #box { width: 100px; height: 10px; transition: width 1s linear } #box.wide { width: 300px } #box::before { content: ''; opacity: 0; transition: opacity 1s linear } #box.wide::before { opacity: 1 }"
            .to_string(),
    ]);
    let node = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "box")
        .unwrap();
    assert_eq!(page.rect(node).unwrap().width, 100.0);
    assert!(!page.animating());
    dom.borrow_mut()
        .set_attribute(node, "class", "wide")
        .unwrap();
    // The change starts transitions, which show from the next frame.
    let started = nativeboat_native::platform::now();
    assert_eq!(page.rect(node).unwrap().width, 100.0);
    assert!(page.animating());
    page.advance_frame(started + 500.0);
    let width = page.rect(node).unwrap().width;
    assert!((190.0..=220.0).contains(&width), "{width}");
    let computed: f32 = page
        .computed_style_value(node, "width")
        .trim_end_matches("px")
        .parse()
        .unwrap();
    assert!((computed - width).abs() < 1.0, "{computed} {width}");
    page.advance_frame(started + 2000.0);
    assert_eq!(page.rect(node).unwrap().width, 300.0);
    let events: Vec<_> = page
        .take_transition_events()
        .into_iter()
        .map(|event| (event.kind, event.pseudo, event.property))
        .collect();
    for event in [
        ("transitionrun", "", "width"),
        ("transitionrun", "::before", "opacity"),
        ("transitionstart", "", "width"),
        ("transitionend", "", "width"),
        ("transitionend", "::before", "opacity"),
    ] {
        assert!(events.contains(&event), "{event:?} in {events:?}");
    }
    assert!(!page.animating());
}

#[test]
fn keyframe_animations_run_from_the_pages_style_sheets() {
    let (page, dom) = page("<div id='spinner'></div>");
    page.extend_stylesheets(vec![
        "@keyframes grow { from { width: 100px } to { width: 300px } } body { margin: 0 } #spinner { height: 10px; animation: grow 1s linear infinite }"
            .to_string(),
    ]);
    let node = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "spinner")
        .unwrap();
    let started = nativeboat_native::platform::now();
    page.rect(node);
    assert!(page.animating());
    page.advance_frame(started + 2500.0);
    let width = page.rect(node).unwrap().width;
    assert!((190.0..=215.0).contains(&width), "{width}");
    let events: Vec<_> = page
        .take_transition_events()
        .into_iter()
        .map(|event| (event.kind, event.name))
        .collect();
    assert!(events.contains(&("animationstart", "grow".to_string())));
    assert!(
        events.contains(&("animationiteration", "grow".to_string())),
        "{events:?}"
    );
    assert!(page.animating());
}

#[test]
fn downloaded_images_are_laid_out_once_they_arrive() {
    // A 2x3 PNG.
    const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 3, 8, 2,
        0, 0, 0, 54, 136, 73, 214, 0, 0, 0, 16, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 68,
        12, 40, 20, 0, 68, 208, 5, 251, 164, 207, 222, 128, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66,
        96, 130,
    ];
    let url = "https://images.example/downloaded.png";
    let (page, dom) = page(&alloc::format!("<img id='picture' src='{url}'>"));
    let picture = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "picture")
        .unwrap();
    // Nothing is known of a network image until it is downloaded.
    assert_eq!(page.image_size(url), None);
    let before = page.rect(picture).unwrap();
    assert_ne!((before.width, before.height), (2.0, 3.0));
    assert!(!page.add_image(url, b"not an image"));
    assert!(page.add_image(url, PNG));
    assert_eq!(page.image_size(url), Some((2.0, 3.0)));
    let after = page.rect(picture).unwrap();
    assert_eq!((after.width, after.height), (2.0, 3.0));
}

/// A page names what shows behind an `<iframe>`, the background of its
/// nearest painting ancestor, and the rectangles it paints above the
/// frame relative to the frame's box; a frame's page paints over the color
/// it is given.
#[test]
fn frames_show_behind_and_under_what_their_pages_paint() {
    let (page, dom) = page("<div id=editor><iframe id=frame></iframe><div id=cell></div></div>");
    page.extend_stylesheets(vec!["body { margin: 0; background: white } #editor { position: relative; background: rgb(30, 30, 30) } iframe { display: block; width: 200px; height: 100px; border: 0; margin: 5px } #cell { position: absolute; left: 15px; top: 25px; width: 40px; height: 10px; background: red }".to_string()]);
    let id = |name| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    let frame = id("frame");
    assert_eq!(
        page.frame_backdrop(frame),
        nativeboat_css::Color::rgb(30, 30, 30)
    );
    // The frame's top margin collapses through its parent, which moves the
    // cell down with it.
    assert_eq!(page.frame_covers(frame), [(10.0, 25.0, 40.0, 10.0)]);
    assert!(page.frame_covers(id("cell")).is_empty());
    // Without an ancestor that paints, the page's own base shows.
    let (bare, bare_dom) = super::tests::page("<iframe id=frame></iframe>");
    let bare_frame = bare_dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "frame")
        .unwrap();
    bare.set_base(Some(nativeboat_css::Color::rgb(1, 2, 3)));
    assert_eq!(
        bare.frame_backdrop(bare_frame),
        nativeboat_css::Color::rgb(1, 2, 3)
    );
    bare.set_base(None);
    assert_eq!(
        bare.frame_backdrop(bare_frame),
        nativeboat_css::Color::WHITE
    );
}

/// A frame whose element is `visibility: hidden` shows nothing, as a page
/// keeps a frame it loads hidden until it is ready.
#[test]
fn hidden_frames_have_no_place() {
    let (page, dom) = page("<iframe id=shown></iframe><iframe id=hidden></iframe>");
    page.extend_stylesheets(vec!["body { margin: 0 } iframe { display: block; width: 200px; height: 100px; border: 0 } #hidden { visibility: hidden }".to_string()]);
    let id = |name| dom.borrow().get_element_by_id(Dom::DOCUMENT, name).unwrap();
    assert_eq!(page.frame_rect(id("shown")), Some((0.0, 0.0, 200.0, 100.0)));
    assert_eq!(page.frame_rect(id("hidden")), None);
}

/// A page may show another document of its tree than the first, as a
/// window its opener builds does: it lays out that document's elements,
/// which the page of the first document does not.
#[test]
fn pages_show_other_documents_of_their_tree() {
    let (first, dom) = page("<main id='editor'>first</main>");
    let (other, panel) = {
        let mut tree = dom.borrow_mut();
        let other = tree.clone_node(Dom::DOCUMENT, false);
        let html = tree.create_element("html").unwrap();
        let body = tree.create_element("body").unwrap();
        let panel = tree.create_element("div").unwrap();
        tree.append_child(other, html).unwrap();
        tree.append_child(html, body).unwrap();
        tree.append_child(body, panel).unwrap();
        tree.set_attribute(panel, "style", "width: 120px; height: 40px")
            .unwrap();
        tree.show_document(other, true);
        (other, panel)
    };
    let second = DocumentPage::new(
        Rc::new(BlankPage {
            url: "about:blank".to_string(),
            viewport: (400.0, 300.0),
        }),
        Rc::new(Measurer),
    );
    second.set_document(dom.clone());
    second.set_root(other);
    assert_eq!(second.root(), other);
    let bounds = second.rect(panel).unwrap();
    assert_eq!((bounds.width, bounds.height), (120.0, 40.0));
    let editor = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "editor")
        .unwrap();
    assert!(first.rect(editor).is_some());
    assert!(first.rect(panel).is_none());
    assert!(second.rect(editor).is_none());
    // Each page left the tree's current document the first.
    assert_eq!(dom.borrow().document(), Dom::DOCUMENT);
}

/// The `page` natives of a tree whose other document a second page shows
/// ask that page about the document's nodes, and the page of the chosen
/// or current document for the rest.
#[test]
fn page_natives_ask_the_page_showing_each_document() {
    use nativeboat_native::{Key, Realm, Value, ops, web::PRELUDE_ARGUMENTS};
    let mut realm = Realm::new();
    let first = Rc::new(DocumentPage::new(
        Rc::new(BlankPage {
            url: "file:///editor.html".to_string(),
            viewport: (800.0, 600.0),
        }),
        Rc::new(Measurer),
    ));
    let dom = realm.install_web("<main id='editor'>first</main>", first.clone());
    first.set_document(dom.clone());
    let (other, panel) = {
        let mut tree = dom.borrow_mut();
        let other = tree.clone_node(Dom::DOCUMENT, false);
        let html = tree.create_element("html").unwrap();
        let body = tree.create_element("body").unwrap();
        let panel = tree.create_element("div").unwrap();
        tree.append_child(other, html).unwrap();
        tree.append_child(html, body).unwrap();
        tree.append_child(body, panel).unwrap();
        tree.set_attribute(panel, "style", "width: 120px; height: 40px")
            .unwrap();
        tree.show_document(other, true);
        (other, panel)
    };
    let second = Rc::new(DocumentPage::new(
        Rc::new(BlankPage {
            url: "about:blank".to_string(),
            viewport: (400.0, 300.0),
        }),
        Rc::new(Measurer),
    ));
    second.set_document(dom.clone());
    second.set_root(other);
    realm.show_document_page(other, second.clone());
    let global = Value::Object(realm.global_object());
    let arguments = ops::get(&mut realm, &global, &Key::name(PRELUDE_ARGUMENTS)).unwrap();
    let natives = ops::get(&mut realm, &arguments, &Key::Index(2)).unwrap();
    let call = |realm: &mut Realm, name: &str, args: &[Value]| {
        let function = ops::get(realm, &natives, &Key::name(name)).unwrap();
        ops::call(realm, &function, natives.clone(), args).unwrap()
    };
    let number = |realm: &mut Realm, value: &Value, index: u32| match ops::get(
        realm,
        value,
        &Key::Index(index),
    )
    .unwrap()
    {
        Value::Number(number) => number,
        other => panic!("not a number: {other:?}"),
    };
    let editor = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "editor")
        .unwrap();
    let bounds = call(&mut realm, "rect", &[Value::Number(f64::from(panel.0))]);
    assert_eq!(number(&mut realm, &bounds, 2), 120.0);
    let bounds = call(&mut realm, "rect", &[Value::Number(f64::from(editor.0))]);
    assert!(!matches!(bounds, Value::Null));
    let viewport = call(&mut realm, "viewport", &[]);
    assert_eq!(number(&mut realm, &viewport, 0), 800.0);
    call(
        &mut realm,
        "useDocument",
        &[Value::Number(f64::from(other.0))],
    );
    let viewport = call(&mut realm, "viewport", &[]);
    assert_eq!(number(&mut realm, &viewport, 0), 400.0);
    call(&mut realm, "useDocument", &[Value::Null]);
    let viewport = call(&mut realm, "viewport", &[]);
    assert_eq!(number(&mut realm, &viewport, 0), 800.0);
    realm.hide_document_page(other.0);
    let bounds = call(&mut realm, "rect", &[Value::Number(f64::from(panel.0))]);
    assert!(matches!(bounds, Value::Null));
}

#[test]
fn sheet_changes_name_the_sheets_parsed_again() {
    let kept = Rc::new(parse_stylesheet("p {}").0);
    let sources: Vec<(Rc<str>, u32)> =
        vec![(Rc::from("p {}"), 0), (Rc::from("a {\n color: red }"), 7)];
    let before = BTreeMap::from([(("p {}", 0), &kept), (("b {}", 0), &kept)]);
    assert_eq!(
        sheet_changes(&sources, &before),
        "sheets: 1 of 2 new (2 before)\n  scope 7, 17 bytes: a {  color: red }"
    );
}

/// VS Code's menubar measures how much room it has with its overflow class
/// removed, then sets it again when few menus fit: each measurement sees
/// the class as it is, so the menus come back once there is room.
#[test]
fn class_changes_reach_the_next_size_read() {
    let (page, dom) = page(
        "<div class='tc has-center'><div class='left'><a class='icon'></a>\
         <div class='menubar' id='menubar'><div class='b' style='width: 35px'></div>\
         <div class='b' style='width: 38px'></div><div class='b' style='width: 68px'></div>\
         <div class='b' style='width: 43px'></div><div class='b' style='width: 33px'></div>\
         <div class='b' style='width: 39px'></div><div class='b' style='width: 64px'></div></div></div>\
         <div class='center'><div style='width: 390px'></div></div>\
         <div class='right'><div style='width: 106px'></div><div style='width: 115px'></div></div></div>",
    );
    page.extend_stylesheets(vec![
        "body { margin: 0 } .tc { display: flex; width: 853.33px; height: 35px } \
         .left, .center, .right { display: flex; height: 100% } \
         .has-center > .left { width: 20%; flex-grow: 2 } \
         .has-center > .center { width: 60%; max-width: fit-content; min-width: 0; margin: 0 10px } \
         .has-center > .right { width: 20%; min-width: min-content; flex-grow: 2 } \
         .icon { width: 35px; flex-shrink: 0 } \
         .menubar { display: flex; flex-shrink: 1; height: 100%; overflow: hidden } \
         .menubar.overflow-menu-only { width: 38px } .b { flex-shrink: 0 }"
            .to_string(),
    ]);
    let menubar = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "menubar")
        .unwrap();
    let width = || page.client(menubar).unwrap().width;
    let room = width();
    // As in Electron.
    assert_eq!(room, 187.0);
    dom.borrow_mut()
        .set_attribute(menubar, "class", "menubar overflow-menu-only")
        .unwrap();
    assert_eq!(width(), 38.0);
    dom.borrow_mut()
        .set_attribute(menubar, "class", "menubar")
        .unwrap();
    assert_eq!(width(), room);
}

#[test]
fn canvas_text_measures_as_page_text_does() {
    // Chromium's `measureText` gives the font's advances, as text in the
    // page takes them: xterm sizes its cells by them.
    let (page, _) = page("<p>x</p>");
    let font = page.parse_font("14px Consolas, monospace").unwrap();
    let [width, ascent, descent] = page.measure_text(&font, "WWW");
    assert_eq!(width, 24.0);
    assert!(ascent > 0.0 && descent > 0.0);
    assert_eq!(page.measure_text("not json", "ab")[0], 16.0);
}

#[test]
fn positioned_pseudo_elements_report_widths_from_variables() {
    // VS Code's connected editor tab: an absolutely positioned `::after`
    // past its fill's right edge, sized by a radius variable with a
    // fallback plus the stroke thickness; it reveals the tab by that width.
    let css = "body { margin: 0 } \
               :root { --radius-medium: 6px; --radius-small: 4px; --stroke: 1px } \
               #strip { --tab-radius: var(--radius-medium, var(--radius-small)); \
               --shoulder: calc(var(--tab-radius) + var(--stroke)); display: flex; width: 402px; overflow: hidden } \
               .tab { position: relative; flex: none; width: 130px; height: 31px } \
               .fill { position: absolute; inset: 0 } \
               .tab.active > .fill::after { content: ''; position: absolute; bottom: 0; left: 100%; \
               width: var(--shoulder); height: var(--shoulder); box-sizing: border-box; \
               border-left: var(--stroke) solid red; border-bottom: var(--stroke) solid red; \
               border-bottom-left-radius: var(--shoulder); clip-path: inset(0); pointer-events: none; \
               box-shadow: calc(var(--shoulder) / -2) calc(var(--shoulder) / 2) 0 calc(var(--shoulder) / 2) blue }";
    let (page, dom) = page(&alloc::format!(
        "<style>{css}</style><div id='strip'><div class='tab'><div class='fill'></div></div>\
         <div class='tab active'><div class='fill' id='fill'></div></div></div>"
    ));
    let fill = dom
        .borrow()
        .get_element_by_id(Dom::DOCUMENT, "fill")
        .unwrap();
    assert_eq!(
        page.computed_pseudo_style_value(fill, "::after", "width"),
        "7px"
    );
    assert_eq!(
        page.computed_pseudo_style_value(fill, "::after", "height"),
        "7px"
    );
}
