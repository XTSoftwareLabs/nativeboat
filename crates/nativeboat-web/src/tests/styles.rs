use super::*;

#[test]
fn inline_and_computed_styles() {
    let mut page = fixture("<p id=p style='color: blue'>x</p>");
    page.check(
        r#"
        const p = ids('#p');
        const style = p.style;
        eq(style.color, 'blue', 'camel get'); eq(style.cssText, 'color: blue;', 'text'); eq(style.length, 1, 'length');
        style.backgroundColor = 'red'; eq(p.getAttribute('style').includes('background-color: red'), true, 'camel set');
        style.setProperty('margin-top', '4px', 'important'); eq(style.getPropertyPriority('margin-top'), 'important', 'priority');
        eq(style.getPropertyValue('margin-top'), '4px', 'value'); eq(style.item(0), 'color', 'item'); eq(style[0], 'color', 'index'); eq(style.item(99), '', 'no item');
        eq(style.removeProperty('color'), 'blue', 'remove'); style.setProperty('padding', ''); style.setProperty('padding', null); style.width = '';
        style.cssFloat = 'left'; eq(style.cssFloat, 'left', 'float'); style.WebkitTransform = 'none';
        style.setProperty('--brand', 'red'); eq(style.getPropertyValue('--brand'), 'red', 'custom'); eq(style['--brand'], 'red', 'custom get');
        assert('color' in style && 'cssText' in style && !(Symbol.iterator in {}), 'has'); eq([...style].length, style.length, 'iterate');
        style.cssText = 'width: 10px'; eq(p.getAttribute('style'), 'width: 10px', 'set text');
        style[Symbol.toStringTag] = 'x'; eq(style.parentRule, null, 'parent rule');
        p.style = 'height: 5px'; eq(p.style.height, '5px', 'assign style'); eq(p.style, style, 'cached');
        throws(() => new CSSStyleDeclaration(), 'TypeError', 'illegal');
        const computed = getComputedStyle(p); eq(computed.color, 'rgb(255, 0, 0)', 'computed'); eq(computed.length, 2, 'computed length');
        eq(computed.cssText, 'color: rgb(255, 0, 0); position: relative;', 'computed text'); eq(computed.getPropertyPriority('color'), '', 'computed priority');
        eq(computed.margin, '', 'computed missing');
        throws(() => { computed.color = 'red'; }, 'NoModificationAllowedError', 'read only');
        throws(() => computed.removeProperty('color'), 'NoModificationAllowedError', 'read only remove');
        throws(() => { computed.cssText = ''; }, 'NoModificationAllowedError', 'read only text');
        eq(getComputedStyle(document).length, 0, 'not an element');
        "#,
    );
}

#[test]
fn style_sheets() {
    let mut page = fixture("<style>p { color: red } /* note */ .a { margin: 0 }</style><p>x</p>");
    page.check(
        r#"
        const element = document.querySelector('style'); const sheet = element.sheet; eq(sheet, document.styleSheets[0], 'sheets');
        eq(document.styleSheets.item(0), sheet, 'item'); eq(document.styleSheets.item(5), null, 'no item');
        eq(sheet.cssRules.length, 2, 'rules'); eq(sheet.cssRules[0].selectorText, 'p', 'selector'); eq(sheet.cssRules[0].style.color, 'red', 'rule style');
        eq(sheet.cssRules[0].style.cssText, 'color: red', 'rule text'); eq(sheet.cssRules[0].style.length, 1, 'rule length'); eq(sheet.cssRules[0].style.margin, '', 'no value');
        throws(() => { sheet.cssRules[0].style.color = 'x'; }, 'NoModificationAllowedError', 'rule read only');
        eq(sheet.cssRules[1].cssText, '.a { margin: 0 }', 'comment stripped'); eq(sheet.rules.length, 2, 'rules alias');
        eq(sheet.insertRule('@media print { p { color: black } }', 2), 2, 'insert'); eq(sheet.cssRules[2].type, 4, 'media');
        sheet.insertRule('@import url(x.css);', 2); eq(sheet.cssRules[2].type, 3, 'import');
        sheet.insertRule('@layer x;', 2); eq(sheet.cssRules[2].type, 0, 'unknown at');
        sheet.addRule('i', 'color: green'); eq(sheet.cssRules.length, 6, 'add rule'); sheet.deleteRule(2); sheet.removeRule(2);
        throws(() => sheet.insertRule('x {}', 99), 'IndexSizeError', 'insert range'); throws(() => sheet.deleteRule(0), 'IndexSizeError', 'delete own');
        // The list is live, and its rules stay the same objects.
        const live = sheet.cssRules, first = live[0]; sheet.insertRule('u {}', 3);
        eq([live.length, live[3].selectorText, sheet.cssRules === live, sheet.cssRules[0] === first], [5, 'u', true, true], 'live list');
        sheet.deleteRule(3); eq(live.length, 4, 'live delete');
        // A change of the owner's text makes its rules again on the next read, with the inserted ones after them.
        element.textContent = 'q { color: blue }'; const again = sheet.cssRules;
        eq([again === live, again.length, again[0].selectorText, again[1].type], [true, 3, 'q', 4], 'new text');
        element.textContent = 'p { color: red } /* note */ .a { margin: 0 }';
        eq(sheet.ownerNode, element, 'owner'); eq(sheet.type + sheet.href + sheet.disabled, 'text/cssnullfalse', 'props'); eq(sheet.media.length, 0, 'media');
        eq(web.styleSheets()[0][1].includes('@media print'), true, 'renderer text'); eq(web.styleSheets()[0][1].split('\n').length, 3, 'inserted lines');
        const constructed = new CSSStyleSheet(); constructed.replaceSync('a { color: red } b { color: blue }'); eq(constructed.cssRules.length, 2, 'replace');
        eq(constructed.ownerNode, null, 'no owner'); constructed.insertRule('c {}'); constructed.deleteRule(0);
        throws(() => new StyleSheet(), 'TypeError', 'style sheet'); throws(() => new CSSRule(), 'TypeError', 'rule');
        constructed.replace('d { x: "}" }').then((result) => { globalThis.replaced = result.cssRules.length; });
        eq(document.createElement('style').sheet, null, 'detached sheet'); eq(document.createElement('link').sheet, null, 'link sheet');
        const quoted = document.createElement('style'); quoted.textContent = 'a::after { content: "}" } b { c: d '; document.head.appendChild(quoted);
        eq(quoted.sheet.cssRules.length, 1, 'quoted brace'); eq(web.styleSheets().length, 2, 'two sheets'); eq(web.styleSheets()[1][1], quoted.textContent, 'plain text');
        const escaped = document.createElement('style'); escaped.textContent = "a { content: '\\'' } /* open"; document.head.appendChild(escaped);
        eq(escaped.sheet.cssRules.length, 1, 'escaped');
        "#,
    );
    page.check("eq(replaced, 1, 'async replace');");
    let rules: Vec<String> = page
        .page
        .calls
        .borrow()
        .iter()
        .filter(|call| call.starts_with("rules "))
        .map(|call| call.split(' ').nth(2).unwrap().to_owned())
        .collect();
    assert_eq!(rules, ["1", "2", "3", "4", "3", "2", "3", "2"]);
}

/// Documents and shadow roots adopt constructed style sheets: the sheets
/// apply as style elements kept in step with their rules, also when the
/// list changes in place, as VS Code's notebook outputs push to it.
#[test]
fn adopted_style_sheets() {
    let mut page = fixture("<div id=host></div>");
    page.check(
        r#"
        const sheet = new CSSStyleSheet(); sheet.replaceSync('p { color: red }');
        eq(document.adoptedStyleSheets.length, 0, 'none');
        document.adoptedStyleSheets = [sheet];
        const adopted = () => [...document.querySelectorAll('style')].map((style) => style.textContent);
        eq(adopted(), ['p { color: red }'], 'adopted'); eq(document.head.lastChild.localName, 'style', 'at the end of the head');
        sheet.replaceSync('p { color: blue }'); eq(adopted(), ['p { color: blue }'], 'kept in step');
        const root = ids('#host').attachShadow({ mode: 'open' });
        root.adoptedStyleSheets.push(sheet); eq(root.lastChild.textContent, 'p { color: blue }', 'pushed into a shadow root');
        eq(root.adoptedStyleSheets.includes(sheet), true, 'includes');
        document.adoptedStyleSheets = []; eq(adopted(), [], 'removed');
        throws(() => { document.adoptedStyleSheets = [document.createElement('style')]; }, 'TypeError', 'not a sheet');
        const owned = document.createElement('style'); document.head.appendChild(owned);
        throws(() => { document.adoptedStyleSheets = [owned.sheet]; }, 'NotAllowedError', 'not constructed');
        "#,
    );
}
