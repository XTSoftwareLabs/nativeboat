use super::*;

#[test]
fn external_file_hover_exposes_protected_metadata_and_negotiates_copy() {
    let mut page =
        fixture("<div id=a>Import</div><div id=b>Move only</div><div id=c>Ignored drop</div>");
    let a = node(&mut page, "#a");
    let b = node(&mut page, "#b");
    let c = node(&mut page, "#c");
    let script=r#"
        const a=ids('#a'),b=ids('#b'),c=ids('#c');
        globalThis.externalLog=[];globalThis.heldHover=[];globalThis.droppedText='';
        const protectedEvent=e=>{
          const d=e.dataTransfer;
          assert(e.isTrusted,'trusted external event');eq(d.types,['Files'],'formats');
          eq([...d.items].map(i=>[i.kind,i.type]),[['file','text/plain'],['file','application/pdf']],'metadata');
          eq(d.files.length,0,'protected files');eq(d.items[0].getAsFile(),null,'protected file');
          eq(d.getData('text/plain'),'','no string data');eq(d.effectAllowed,'copy','copy source');
          d.setData('text','forbidden');eq(d.items.add('x','text'),null,'protected writes');
          heldHover.push([d,d.items[0]]);
          externalLog.push(e.type+':'+e.currentTarget.id);
        };
        for(const target of [a,b,c])for(const type of ['dragenter','dragover','dragleave'])target.addEventListener(type,protectedEvent);
        a.addEventListener('dragover',e=>{e.preventDefault();a.classList.add('hover')});
        a.addEventListener('dragleave',()=>a.classList.remove('hover'));
        a.addEventListener('drop',e=>{
          e.preventDefault();a.classList.remove('hover');
          eq(e.dataTransfer.files[0].path,'C:\\drop\\a.txt','dropped path');
          eq(e.dataTransfer.files[0].size,5,'dropped bytes');
          e.dataTransfer.files[0].text().then(text=>droppedText=text);
          externalLog.push('drop:a');
        });
        b.addEventListener('dragover',e=>{e.preventDefault();e.dataTransfer.dropEffect='move'});
        c.addEventListener('dragover',e=>e.preventDefault());
        const paths=[{path:'C:\\drop\\a.txt'},{path:'C:\\drop\\b.pdf'}];
        assert(!web.dragFiles('over',$A,paths,{}),'over without enter');
        assert(web.dragFiles('enter',$A,paths,{ctrlKey:true,clientX:4}),'accepted enter');
        assert(a.classList.contains('hover'),'hover feedback');
        assert(web.dragFiles('over',$A,paths,{}),'accepted over');
        assert(!web.dragFiles('over',$B,paths,{}),'move effect rejected');
        assert(!a.classList.contains('hover'),'previous target cleared');
        assert(!web.dragFiles('leave',null,[],{}),'leave');
        eq(externalLog,['dragenter:a','dragover:a','dragover:a','dragenter:b','dragleave:a','dragover:b','dragleave:b'],'target lifecycle');
        for(const [d,item] of heldHover){eq(d.types,[],'expired view');eq(item.kind,'','expired item')}
        assert(web.dragFiles('enter',$A,paths,{}),'second enter');
        assert(web.dropFiles($A,[{path:'C:\\drop\\a.txt',bytes:'aGVsbG8='},{path:'C:\\drop\\b.pdf',bytes:''}],{}),'accepted drop');
        assert(!a.classList.contains('hover'),'drop feedback cleared');eq(externalLog.at(-1),'drop:a','drop delivered');
        assert(!web.dragFiles('over',$A,paths,{}),'finished external drag');
        assert(web.dragFiles('enter',$C,paths,{}),'ignored target over accepts');
        assert(!web.dropFiles($C,[{path:'C:\\drop\\a.txt',bytes:''}],{}),'uncanceled drop has no copy effect');
        "#.replace("$A",&a.to_string()).replace("$B",&b.to_string()).replace("$C",&c.to_string());
    page.check(&script);
    page.settle();
    page.check("eq(droppedText,'hello','asynchronous drop reading')");
    assert!(
        page.printed().is_empty(),
        "external listeners reported an error"
    );
}

/// Popovers show in the top layer and hide as Chromium's do: auto popovers
/// close those they are not inside, and a press outside them or Escape
/// closes them; manual ones close only when asked. VS Code hosts a text
/// field's menu as a manual popover in its quick input, which closed when
/// the menu went elsewhere.
#[test]
fn popovers_show_and_hide_as_chromium_shows_them() {
    let mut page = fixture(
        "<div id=plain>x</div><div id=m popover=manual>m</div><div id=a popover><div id=inner popover=auto>i</div></div><div id=b popover>b</div><button id=out>o</button>",
    );
    let out = node(&mut page, "#out");
    let inner = node(&mut page, "#inner");
    page.check(
        r#"
        const [plain, m, a, inner, b] = ['#plain', '#m', '#a', '#inner', '#b'].map(ids);
        const open = () => [m, a, inner, b].filter((element) => element.matches(':popover-open')).map((element) => element.id);
        globalThis.popLog = [];
        for (const element of [m, a, inner, b]) {
          element.addEventListener('beforetoggle', (event) => popLog.push(element.id + ':' + event.newState + (event.cancelable ? '?' : '')));
          element.addEventListener('toggle', (event) => popLog.push('toggle ' + element.id + ':' + event.oldState + '>' + event.newState));
        }
        eq([plain.popover, m.popover, a.popover, inner.popover], [null, 'manual', 'auto', 'auto'], 'states');
        plain.popover = 'HINT'; eq(plain.popover, 'hint', 'hint'); plain.popover = 'other'; eq(plain.popover, 'manual', 'other values are manual');
        plain.popover = null; assert(!plain.hasAttribute('popover'), 'null removes');
        throws(() => plain.showPopover(), 'NotSupportedError', 'no popover');
        throws(() => plain.togglePopover(), 'NotSupportedError', 'no popover to toggle');
        const loose = document.createElement('div'); loose.popover = 'auto';
        throws(() => loose.showPopover(), 'InvalidStateError', 'disconnected'); loose.hidePopover();
        m.showPopover(); m.showPopover(); a.showPopover(); inner.showPopover();
        eq(open(), ['m', 'a', 'inner'], 'an auto popover opens inside another');
        b.showPopover({ source: ids('#out') }); eq(open(), ['m', 'b'], 'another closes the autos it is not in');
        eq(popLog, ['m:open?', 'a:open?', 'inner:open?', 'b:open?', 'inner:closed', 'a:closed'], 'before toggles');
        a.addEventListener('beforetoggle', (event) => event.preventDefault(), { once: true });
        a.showPopover(); eq(open(), ['m', 'b'], 'cancelled');
        eq([a.togglePopover(), a.togglePopover(true), a.togglePopover({ force: false }), a.togglePopover({})], [true, true, false, true], 'toggles');
        eq(open(), ['m', 'a'], 'toggled');
        "#,
    );
    page.settle();
    page.check(&format!(
        r#"
        const [m, a, inner] = ['#m', '#a', '#inner'].map(ids);
        const open = () => ['#m', '#a', '#inner', '#b'].map(ids).filter((element) => element.matches(':popover-open')).map((element) => element.id);
        eq(popLog.filter((entry) => entry.startsWith('toggle')).sort(), ['toggle a:closed>open', 'toggle b:closed>closed', 'toggle inner:closed>closed', 'toggle m:closed>open'], 'coalesced toggles');
        inner.showPopover();
        web.pointer('down', {inner}, {{ button: 0, buttons: 1 }}); web.pointer('up', {inner}, {{ button: 0 }});
        eq(open(), ['m', 'a', 'inner'], 'a press inside keeps them');
        web.pointer('down', {out}, {{ button: 0, buttons: 1 }}); web.pointer('up', {out}, {{ button: 0 }});
        eq(open(), ['m'], 'a press outside closes the autos');
        a.showPopover(); inner.showPopover(); eq(web.key(true, {{ key: 'Escape' }}), true, 'escape');
        eq(open(), ['m', 'a'], 'escape closes the topmost'); web.key(true, {{ key: 'Escape' }}); eq(web.key(true, {{ key: 'Escape' }}), false, 'nothing to close');
        m.remove(); document.body.append(m); eq(open(), [], 'removal hides');
        m.showPopover(); m.popover = 'auto'; eq(open(), [], 'a new state hides');
        m.popover = 'manual'; m.showPopover(); m.hidePopover(); eq(open(), [], 'hidden');
        "#
    ));
}

#[test]
fn disclosure_notifications_are_async_coalesced_and_follow_mutations() {
    let mut page = fixture(
        "<details id=a><summary id=s>Summary</summary>content</details><details id=b></details>",
    );
    page.check(
        r#"
        const a=ids('#a'),b=ids('#b');globalThis.disclosureLog=[];
        new MutationObserver(()=>disclosureLog.push('mutation')).observe(a,{attributes:true});
        document.addEventListener('toggle',e=>disclosureLog.push('capture:'+e.target.id),true);
        document.addEventListener('toggle',()=>disclosureLog.push('bubble'));
        for(const d of [a,b])d.ontoggle=e=>{
          assert(e instanceof ToggleEvent,'toggle class');assert(e.isTrusted,'trusted');
          eq([e.bubbles,e.cancelable,e.composed,e.source],[false,false,false,null],'event flags');
          assert(e.target===d,'target');assert(e.currentTarget===d,'current target');
          e.preventDefault();assert(!e.defaultPrevented,'not cancelable');
          disclosureLog.push([d.id,e.oldState,e.newState]);
        };
        a.open=true;b.open=true;a.open=false;a.open=true;
        a.setAttribute('open','false');a.toggleAttribute('open',true);
        eq(disclosureLog,[],'no synchronous toggle');
        Promise.resolve().then(()=>disclosureLog.push('microtask'));
        "#,
    );
    page.settle();
    page.check(r#"
        eq(disclosureLog,['mutation','microtask','capture:b',['b','closed','open'],'capture:a',['a','closed','open']],'coalescing and task rescheduling');
        disclosureLog.length=0;a.removeAttribute('open');a.open=true;a.open=false;
        "#);
    page.settle();
    page.check(
        r#"
        eq(disclosureLog,['mutation','capture:a',['a','open','closed']],'closed state');
        disclosureLog.length=0;a.open=true;a.open=false;
        "#,
    );
    page.settle();
    page.check(r#"
        eq(disclosureLog,['mutation','capture:a',['a','closed','closed']],'net zero changes still notify');
        disclosureLog.length=0;ids('#s').click();assert(a.open,'summary opens immediately');
        eq(disclosureLog,[],'summary toggle is async');
        "#);
    page.settle();
    page.check(
        r#"
        eq(disclosureLog,['mutation','capture:a',['a','closed','open']],'summary notification');
        ids('#s').addEventListener('click',e=>e.preventDefault(),{once:true});
        disclosureLog.length=0;ids('#s').click();assert(a.open,'canceling click prevents change');
        "#,
    );
    page.settle();
    page.check("eq(disclosureLog,[],'no toggle on canceled click')");
    assert!(
        page.printed().is_empty(),
        "disclosure listener reported an error"
    );
}

#[test]
fn disclosure_parser_cloning_insertion_and_named_groups_notify() {
    let mut page = fixture(
        "<details id=a name=g open><summary>A</summary></details><details id=b name=g open><summary>B</summary></details><details id=c></details>",
    );
    page.check(r#"
        const a=ids('#a'),b=ids('#b');globalThis.groupLog=[];
        for(const d of [a,b])d.addEventListener('toggle',e=>groupLog.push([d.id,e.oldState,e.newState]));
        assert(a.open&&!b.open,'parser first member stays open');eq(a.name,'g','name reflection');
        "#);
    page.settle();
    page.check(r#"
        eq(groupLog,[['a','closed','open'],['b','closed','closed']],'parser notifications coalesce');
        groupLog.length=0;b.open=true;assert(b.open&&!a.open,'opening closes existing member');
        const c=ids('#c');c.open=true;c.name='g';assert(!c.open&&b.open,'changing name closes joining member');
        const copy=b.cloneNode(true);copy.id='copy';
        copy.addEventListener('toggle',e=>groupLog.push(['copy',e.oldState,e.newState]));
        const wrapper=document.createElement('section');wrapper.appendChild(copy);
        assert(copy.open,'detached tree has independent group');
        document.body.appendChild(wrapper);assert(!copy.open&&b.open,'subtree insertion closes new member');
        "#);
    page.settle();
    page.check(r#"
        eq(groupLog,[['b','closed','open'],['a','open','closed'],['copy','closed','closed']],'group and clone notifications');
        const detached=document.createElement('details');globalThis.detachedLog=[];
        detached.addEventListener('toggle',e=>detachedLog.push([e.oldState,e.newState]));
        detached.open=true;
        const parsed=document.createElement('section');
        parsed.innerHTML='<details id=fragment name=g open><summary>Fragment</summary></details>';
        const fragment=parsed.firstElementChild;
        fragment.addEventListener('toggle',e=>groupLog.push(['fragment',e.oldState,e.newState]));
        document.body.appendChild(parsed);assert(!fragment.open,'fragment insertion respects group');
        "#);
    page.settle();
    page.check(
        r#"
        eq(detachedLog,[['closed','open']],'detached notification');
        eq(groupLog.at(-1),['fragment','closed','closed'],'parsed fragment notification');
        "#,
    );
    assert!(
        page.printed().is_empty(),
        "group listener reported an error"
    );
}

#[test]
fn toggle_events_have_readonly_states_and_support_reentrant_changes() {
    let mut page = fixture("<details id=a></details>");
    page.check(r#"
        const a=ids('#a'),empty=new ToggleEvent('toggle');
        eq([empty.oldState,empty.newState,empty.source,empty.isTrusted],['','',null,false],'defaults');
        eq(Object.prototype.toString.call(empty),'[object ToggleEvent]','event tag');
        const event=new ToggleEvent('toggle',{oldState:0,newState:null,source:a,bubbles:true});
        eq([event.oldState,event.newState,event.source===a,event.bubbles],['0','null',true,true],'dictionary coercion');
        throws(()=>new ToggleEvent(),'TypeError','missing type');
        throws(()=>new ToggleEvent('toggle',{source:document}),'TypeError','source type');
        eq(new ToggleEvent('toggle',null).oldState,'','null dictionary');
        eq(new ToggleEvent('toggle',{source:undefined}).source,null,'undefined source');
        throws(()=>{ 'use strict';event.oldState='changed' },'TypeError','readonly old state');
        throws(()=>{ 'use strict';event.newState='changed' },'TypeError','readonly new state');
        throws(()=>{ 'use strict';event.source=null },'TypeError','readonly source');
        globalThis.reentrantLog=[];
        a.ontoggle=e=>{
          reentrantLog.push([e.oldState,e.newState]);
          if(reentrantLog.length===1)a.open=false;
        };
        a.open=true;
        "#);
    page.settle();
    page.check("eq(reentrantLog,[['closed','open'],['open','closed']],'listener changes notify in fresh task')");
    assert!(
        page.printed().is_empty(),
        "reentrant listener reported an error"
    );
}

#[test]
fn a_disclosure_listener_can_coalesce_another_already_due_notification() {
    let mut page = fixture("<details id=a></details><details id=b></details>");
    page.check(
        r#"
        const a=ids('#a'),b=ids('#b');globalThis.dueLog=[];
        a.ontoggle=()=>{dueLog.push('a');b.open=false};
        b.ontoggle=e=>dueLog.push([e.oldState,e.newState]);
        a.open=true;b.open=true;
        "#,
    );
    page.settle();
    page.check("eq(dueLog,['a',['closed','closed']],'old queued task is canceled')");
    assert!(page.printed().is_empty(), "due listener reported an error");
}

#[test]
fn drag_data_views_are_protected_readonly_and_disconnected_between_events() {
    let mut page = fixture("<div id=source draggable=true>drag</div><div id=target>drop</div>");
    let source = node(&mut page, "#source");
    let target = node(&mut page, "#target");
    let script = r#"
        const source=ids('#source'), target=ids('#target');
        const held=[], modes=[], file=new File(['hello'],'a.txt',{type:'text/plain'});
        globalThis.transferResults={strings:[],forbiddenCallbacks:0};
        const remember=d=>held.push([d,d.items,d.files,d.items[0],d.items[1]]);
        const protectedView=e=>{
          const d=e.dataTransfer; modes.push(e.type);
          eq(d.types,['text/plain','Files'],'protected types');
          eq([...d.items].map(item=>[item.kind,item.type]),[['string','text/plain'],['file','text/plain']],'protected metadata');
          eq(d.getData('text'),'','protected string');eq(d.files.length,0,'protected files');
          eq(d.items[1].getAsFile(),null,'protected file item');
          d.items[0].getAsString(()=>transferResults.forbiddenCallbacks++);
          d.setData('text','changed');d.clearData();d.items.clear();
          eq(d.items.add('new','other'),null,'protected add');
          throws(()=>d.items.remove(0),'InvalidStateError','protected remove');
          d.effectAllowed='link';eq(d.effectAllowed,'move','protected effects');
          remember(d);
        };
        source.addEventListener('dragstart',e=>{
          const d=e.dataTransfer;d.effectAllowed='move';d.setData('text','original');d.items.add(file);
          eq(d.getData('text'),'original','writable');eq(d.files[0],file,'writable file');
          assert(d.items===d.items,'same item list');assert(d.files===d.files,'same file list');
          d.effectAllowed='invalid';eq(d.effectAllowed,'move','invalid allowed effect');
          remember(d);
        });
        source.addEventListener('drag',protectedView);
        source.addEventListener('dragend',e=>{protectedView(e);eq(e.dataTransfer.dropEffect,'move','final effect')});
        target.addEventListener('dragenter',protectedView);
        target.addEventListener('dragover',e=>{protectedView(e);e.preventDefault()});
        target.addEventListener('drop',e=>{
          const d=e.dataTransfer;modes.push('drop');
          eq(d.getData('text'),'original','read-only string');eq(d.files[0],file,'read-only file');
          assert(d.files instanceof FileList,'file list type');eq(d.files.item(0),file,'item');eq(d.files.item(9),null,'missing item');
          eq(d.items[1].getAsFile(),file,'read-only file item');
          d.items[0].getAsString(value=>transferResults.strings.push(value));
          d.setData('text','changed');d.clearData('text');d.items.clear();
          eq(d.items.add(file),null,'read-only add');throws(()=>d.items.remove(0),'InvalidStateError','read-only remove');
          eq(d.getData('text'),'original','writes ignored');eq(d.files.length,1,'file clear ignored');
          d.effectAllowed='all';eq(d.effectAllowed,'move','read-only effects');
          d.dropEffect='move';d.dropEffect='invalid';eq(d.dropEffect,'move','invalid drop effect');
          remember(d);e.preventDefault();
        });
        web.pointer('down',$SOURCE,{button:0,clientX:0,clientY:0});
        web.pointer('move',$TARGET,{buttons:1,clientX:20,clientY:0});
        web.pointer('up',$TARGET,{button:0});
        assert(modes.includes('drag')&&modes.includes('dragenter')&&modes.includes('dragover')&&modes.includes('drop')&&modes.includes('dragend'),'all modes');
        assert(new Set(held.map(view=>view[0])).size===held.length,'event views are distinct');
        for(const [d,items,files,stringItem,fileItem] of held){
          eq(d.types,[],'disconnected types');eq(d.getData('text'),'','disconnected data');
          eq(items.length,0,'disconnected items');eq(files.length,0,'disconnected files');
          eq([stringItem.kind,stringItem.type,fileItem.kind,fileItem.type],['','','',''],'disconnected metadata');
          eq(fileItem.getAsFile(),null,'disconnected file');
          stringItem.getAsString(()=>transferResults.forbiddenCallbacks++);
          d.setData('text','changed');d.clearData();items.clear();eq(items.add(file),null,'disconnected add');
          throws(()=>items.remove(0),'InvalidStateError','disconnected remove');
        }
        "#.replace("$SOURCE", &source.to_string()).replace("$TARGET", &target.to_string());
    page.check(&script);
    page.settle();
    page.check("eq(transferResults,{strings:['original'],forbiddenCallbacks:0},'readable callback captures data before disconnection')");
    assert!(
        page.printed().is_empty(),
        "drag listeners reported an error"
    );
}

#[test]
fn user_drag_decides_what_dragging_drags() {
    let mut page = fixture(
        "<a id=link href=x style='-webkit-user-drag: none'>link</a><div id=box style='-webkit-user-drag: element'>box</div><div id=target>drop</div>",
    );
    let link = node(&mut page, "#link");
    let boxed = node(&mut page, "#box");
    let target = node(&mut page, "#target");
    // The fake page computes what the elements' styles set.
    for (id, value) in [(link, "none"), (boxed, "element")] {
        page.page
            .styles
            .borrow_mut()
            .insert(id, vec![("-webkit-user-drag".to_owned(), value.to_owned())]);
    }
    let script = r#"
        const started = [];
        document.addEventListener('dragstart', (event) => started.push(event.target.id));
        for (const source of [$LINK, $BOX]) {
          web.pointer('down', source, {button:0, clientX:0, clientY:0});
          web.pointer('move', $TARGET, {buttons:1, clientX:20, clientY:0});
          web.pointer('up', $TARGET, {button:0});
        }
        eq(started, ['box'], 'only the element that user-drag lets go drags');
        "#
    .replace("$LINK", &link.to_string())
    .replace("$BOX", &boxed.to_string())
    .replace("$TARGET", &target.to_string());
    page.check(&script);
}

#[test]
fn elements_that_are_not_rendered_take_no_focus() {
    let mut page = fixture(
        "<div id=gone><input id=inside></div><input id=hidden><input id=shown><div id=host></div>",
    );
    let gone = node(&mut page, "#gone");
    let hidden = node(&mut page, "#hidden");
    // The fake page computes what the elements' styles set.
    for (id, name, value) in [(gone, "display", "none"), (hidden, "visibility", "hidden")] {
        page.page
            .styles
            .borrow_mut()
            .insert(id, vec![(name.to_owned(), value.to_owned())]);
    }
    page.check(
        r#"
        const shown = document.querySelector('#shown');
        shown.focus(); eq(document.activeElement, shown, 'rendered');
        document.querySelector('#inside').focus(); eq(document.activeElement, shown, 'inside display: none');
        document.querySelector('#hidden').focus(); eq(document.activeElement, shown, 'hidden');
        const root = document.querySelector('#host').attachShadow({ mode: 'open' }); root.innerHTML = '<input id=deep>';
        root.querySelector('#deep').focus(); assert(document.activeElement !== shown, 'in a shadow tree');
        shown.focus(); eq(document.activeElement, shown, 'already focused');
        const wrapper = document.createElement('div'); wrapper.innerHTML = '<textarea></textarea>';
        wrapper.firstChild.focus(); eq(document.activeElement, shown, 'outside the document');
        document.body.append(wrapper); wrapper.firstChild.focus();
        eq(document.activeElement, wrapper.firstChild, 'once attached');
        "#,
    );
}

#[test]
fn transfer_item_order_live_files_and_removed_item_references() {
    let mut page = fixture("<div></div>");
    page.check(r#"
        const data=new DataTransfer(), files=data.files, items=data.items;
        throws(()=>new FileList(),'TypeError','illegal FileList constructor');
        eq(Object.prototype.toString.call(files),'[object FileList]','file list tag');
        assert(!Array.isArray(files),'FileList is not an array');
        const file=new File(['hello'],'a.txt',{type:'text/plain'}), fileItem=items.add(file);
        const textItem=items.add('first','text/plain');items.add('html','text/html');
        eq([...items].map(item=>item.kind),['file','string','string'],'insertion order');
        assert(files===data.files,'same live file list');assert(items===data.items,'same live item list');
        eq(files.length,1,'live addition');eq(files[0],file,'index');eq(files[1],undefined,'missing index');eq(files['00'],undefined,'canonical index');
        assert(items[0]!==items[0],'indexed reads create new item wrappers');
        data.setData('text','second');eq([textItem.kind,textItem.type],['',''],'replacement removes old item');
        eq([...items].map(item=>item.type),['text/plain','text/html','text/plain'],'replacement appends its new item');
        globalThis.orderedTransferValues=[];items[2].getAsString(value=>orderedTransferValues.push(value));
        const snapshot=data.types;assert(Object.isFrozen(snapshot),'frozen types');
        data.clearData('text');eq([textItem.kind,textItem.type],['',''],'removed item');
        textItem.getAsString(()=>orderedTransferValues.push('removed'));
        data.setData('text','new');textItem.getAsString(()=>orderedTransferValues.push('resurrected'));
        eq(snapshot,['text/html','text/plain','Files'],'types are a snapshot');
        data.setData('url','# comment\r\n\r\nhttps://one.example/\r\nhttps://two.example/');
        eq(data.getData('URL'),'https://one.example/','legacy url returns first URI');
        data.clearData();eq(data.types,['Files'],'clearData retains files');
        items.remove(-1);eq(files.length,1,'negative index converts to unsigned');
        items.clear();eq(files.length,0,'live clear');eq(fileItem.getAsFile(),null,'removed file item');
        data.effectAllowed='copyMove';eq(data.effectAllowed,'none','constructed transfers have no platform drag effects');
        data.dropEffect='link';eq(data.dropEffect,'none','constructed transfer drop effect');
    "#);
    page.settle();
    page.check("eq(orderedTransferValues,['second'],'async callback captures the replacement before removal')");
    assert!(
        page.printed().is_empty(),
        "transfer callbacks reported an error"
    );
}

#[test]
fn incoming_files_are_visible_only_during_the_drop() {
    let mut page = fixture("<div id=target>drop</div>");
    let target = node(&mut page, "#target");
    page.check(&r#"
        const held=[],target=ids('#target');globalThis.incomingFileText='';
        for(const type of ['dragenter','dragover'])target.addEventListener(type,e=>{
          eq(e.dataTransfer.types,['Files'],'external metadata');eq(e.dataTransfer.files.length,0,'external protected files');
          eq(e.dataTransfer.items[0].kind,'file','external item kind');eq(e.dataTransfer.items[0].getAsFile(),null,'external protected file item');
          held.push(e.dataTransfer);if(type==='dragover')e.preventDefault();
        });
        target.addEventListener('drop',e=>{
          const file=e.dataTransfer.files[0];eq(file.name,'a.txt','name');eq(file.path,'C:/a.txt','Electron path');
          eq([...e.dataTransfer.files],[file],'iterable drop files');eq(e.dataTransfer.items[0].getAsFile(),file,'file item');
          file.text().then(value=>incomingFileText=value);held.push(e.dataTransfer);
        });
        web.dropFiles($TARGET,[{path:'C:/a.txt',bytes:'aGVsbG8='}],{});
        eq(held.length,3,'external event views');for(const data of held)eq([data.types,data.files.length,data.items.length],[[],0,0],'external views expire');
    "#.replace("$TARGET", &target.to_string()));
    page.settle();
    page.check("eq(incomingFileText,'hello','captured File stays readable after drop')");
    assert!(
        page.printed().is_empty(),
        "file-drop listeners reported an error"
    );
}

/// A drag shows the dragged element by the pointer where the pointer took
/// it, or the element a dragstart listener chose at the offset it gave,
/// follows the pointer with it and hides it at the drop.
#[test]
fn drags_show_their_image_by_the_pointer_until_they_end() {
    let mut page = fixture(
        "<div id=source draggable=true>doc</div><div id=target>folder</div><div id=label>1 file</div>",
    );
    let source = node(&mut page, "#source");
    let target = node(&mut page, "#target");
    let label = node(&mut page, "#label");
    page.check(&format!(
        r#"
        const source=ids('#source'), target=ids('#target'), label=ids('#label'), errors=[];
        source.addEventListener('dragstart', (event) => {{
          const data = event.dataTransfer;
          try {{ data.setDragImage(null, 0, 0); }} catch (error) {{ errors.push(error.constructor.name); }}
          if (source.dataset.chosen === 'label') data.setDragImage(label, -10.7, 5);
          if (source.dataset.chosen === 'detached') data.setDragImage(document.createElement('div'), 0, 0);
        }});
        target.addEventListener('dragover', (event) => event.preventDefault());
        // Only a dragstart listener chooses the image.
        target.addEventListener('dragenter', (event) => event.dataTransfer.setDragImage(target, 1, 1));
        const drag = () => {{
          web.pointer('down', {source}, {{ button: 0, buttons: 1, clientX: 3, clientY: 4 }});
          web.pointer('move', {source}, {{ buttons: 1, clientX: 12, clientY: 4 }});
          web.pointer('move', {target}, {{ buttons: 1, clientX: 12, clientY: 30 }});
          web.pointer('up', {target}, {{ button: 0, buttons: 0, clientX: 12, clientY: 30 }});
        }};
        drag();
        source.dataset.chosen = 'label';
        drag();
        source.dataset.chosen = 'detached';
        drag();
        eq(errors, ['TypeError', 'TypeError', 'TypeError'], 'only elements are images');
        const at = source.getBoundingClientRect();
        globalThis.held = (3 - at.left) + ' ' + (4 - at.top);
        "#
    ));
    let held = page.eval("held");
    let shown = page
        .page
        .calls
        .borrow()
        .iter()
        .filter(|call| call.starts_with("image "))
        .cloned()
        .collect::<Vec<_>>();
    let follows = [
        "image move 12 4",
        "image move 12 30",
        "image move 12 30",
        "image hide",
    ];
    let mut expected = vec![format!("image {source} {held} 12 4")];
    expected.extend(follows.map(String::from));
    expected.push(format!("image {label} -10 5 12 4"));
    expected.extend(follows.map(String::from));
    assert_eq!(shown, expected);
}

/// Dragged links show a label with their text and URL, as Chromium's; a
/// dragstart listener's image takes its place.
#[test]
fn dragged_links_show_their_label_by_the_pointer() {
    let mut page = fixture(
        "<a id=link href='https://example.com/docs'> Read <b>docs</b> </a><div id=target>drop</div>",
    );
    let link = node(&mut page, "#link");
    let target = node(&mut page, "#target");
    page.check(&format!(
        r#"
        const link=ids('#link'), target=ids('#target');
        link.addEventListener('dragstart', (event) => {{
          if (link.dataset.chosen) event.dataTransfer.setDragImage(target, 1, 2);
        }});
        const drag = () => {{
          web.pointer('down', {link}, {{ button: 0, buttons: 1, clientX: 3, clientY: 4 }});
          web.pointer('move', {target}, {{ buttons: 1, clientX: 12, clientY: 30 }});
          web.pointer('up', {target}, {{ button: 0, buttons: 0, clientX: 12, clientY: 30 }});
        }};
        drag();
        link.dataset.chosen = 'yes';
        drag();
        "#
    ));
    let shown = page
        .page
        .calls
        .borrow()
        .iter()
        .filter(|call| call.starts_with("image ") && !call.starts_with("image move"))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        shown,
        [
            "image link https://example.com/docs  Read docs  12 30".to_owned(),
            "image hide".to_owned(),
            format!("image {target} 1 2 12 30"),
            "image hide".to_owned(),
        ]
    );
}

/// During an HTML5 drag the page sees no mouse events, so its hover stays
/// where the drag started, also after the drop, until the pointer moves.
#[test]
fn a_drag_holds_the_hover_until_the_pointer_moves_after_the_drop() {
    let mut page = fixture("<div id=source draggable=true>doc</div><div id=target>folder</div>");
    let source = node(&mut page, "#source");
    let target = node(&mut page, "#target");
    page.check(&format!(
        r#"
        const source=ids('#source'), target=ids('#target'), log=[];
        for (const element of [source, target]) {{
          element.addEventListener('mouseover', () => log.push('over ' + element.id));
          element.addEventListener('mouseleave', () => log.push('leave ' + element.id));
        }}
        target.addEventListener('dragover', (event) => event.preventDefault());
        target.addEventListener('drop', () => log.push('drop'));
        web.pointer('move', {source}, {{ buttons: 0, clientX: 1, clientY: 1 }});
        web.pointer('down', {source}, {{ button: 0, buttons: 1, clientX: 1, clientY: 1 }});
        web.pointer('move', {source}, {{ buttons: 1, clientX: 12, clientY: 1 }});
        eq(log.splice(0), ['over source'], 'the drag starts over the source');
        web.pointer('move', {target}, {{ buttons: 1, clientX: 12, clientY: 30 }});
        web.pointer('leave', null, {{}});
        web.pointer('move', {target}, {{ buttons: 1, clientX: 12, clientY: 30 }});
        web.pointer('up', {target}, {{ button: 0, buttons: 0, clientX: 12, clientY: 30 }});
        eq(log.splice(0), ['drop'], 'no hover during the drag');
        assert(!target.matches(':hover'), 'the drop target is not hovered');
        web.pointer('hover', {source}, {{ clientX: 12, clientY: 1 }});
        eq(log.length, 0, 'a still pointer where the drag started');
        web.pointer('move', {target}, {{ buttons: 0, clientX: 13, clientY: 30 }});
        eq(log.splice(0), ['leave source', 'over target'], 'the next move hovers again');
        assert(target.matches(':hover'), 'the target is hovered');
        "#
    ));
}

#[test]
fn drag_lifecycle_cancellation_threshold_and_file_transfers() {
    let mut page = fixture(
        "<div id=source draggable=true><b id=child>doc</b></div><div id=target>folder</div><a id=link href='https://example.com/'>link</a>",
    );
    let source = node(&mut page, "#source");
    let child = node(&mut page, "#child");
    let target = node(&mut page, "#target");
    let link = node(&mut page, "#link");
    page.check(&format!(r#"
        const source=ids('#source'), target=ids('#target'), child=ids('#child');
        eq(source.draggable,true,'enumerated attribute');source.draggable=false;eq(source.draggable,false,'false');source.draggable=true;
        const log=[];
        source.addEventListener('dragstart',e=>{{log.push('start');e.dataTransfer.setData('text','doc');e.dataTransfer.effectAllowed='move'}});
        source.addEventListener('dragend',e=>log.push('end:'+e.dataTransfer.dropEffect));
        target.addEventListener('dragover',e=>e.preventDefault());
        target.addEventListener('drop',e=>log.push('drop:'+e.dataTransfer.getData('text/plain')));
        web.pointer('down',{child},{{button:0,clientX:0,clientY:0}});
        web.pointer('move',{target},{{buttons:1,clientX:2,clientY:0}});eq(log,[],'threshold');
        web.pointer('move',{target},{{buttons:1,clientX:20,clientY:0}});
        web.pointer('up',{target},{{button:0}});eq(log,['start','drop:doc','end:move'],'drop');
        log.length=0;
        web.pointer('down',{source},{{button:0,clientX:0,clientY:0}});web.pointer('move',{target},{{buttons:1,clientX:20,clientY:0}});
        web.key(true,{{key:'Escape'}});eq(log,['start','end:none'],'escape');
        log.length=0;
        web.pointer('down',{source},{{button:0,clientX:0,clientY:0}});web.pointer('move',{target},{{buttons:1,clientX:20,clientY:0}});
        web.pointer('leave',null,{{}});web.pointer('up',null,{{button:0}});eq(log,['start','end:none'],'outside');
        const cancel=e=>e.preventDefault();source.addEventListener('dragstart',cancel);
        log.length=0;web.pointer('down',{source},{{button:0,clientX:0,clientY:0}});web.pointer('move',{target},{{buttons:1,clientX:20,clientY:0}});web.pointer('up',{target},{{button:0}});
        eq(log,['start'],'canceled start');
        ids('#link').addEventListener('dragstart',e=>{{eq(e.dataTransfer.getData('url'),'https://example.com/','link url');e.preventDefault()}});
        web.pointer('down',{link},{{button:0,clientX:0,clientY:0}});web.pointer('move',{target},{{buttons:1,clientX:20,clientY:0}});
        const dt=new DataTransfer(), file=new File(['hello'],'a.txt',{{type:'text/plain'}});
        dt.items.add(file);dt.items.add('text','text/plain');eq(dt.types,['text/plain','Files'],'formats');
        eq(dt.items.length,2,'items');eq([...dt.files],[file],'files');eq(dt.items[0].getAsFile(),file,'file item');eq(dt.items[1].getAsFile(),null,'text item');
        dt.items[1].getAsString(value=>eq(value,'text','text item async'));
        let threw=false;try{{dt.items.add('again','text/plain')}}catch(e){{threw=e.name==='NotSupportedError'}}assert(threw,'duplicate string');
        dt.items.remove(1);eq(dt.items.length,1,'remove text');dt.items.remove(0);eq(dt.files.length,0,'remove file');
        dt.items.add(file);dt.items.clear();eq(dt.items.length,0,'clear');
        const synthetic=new File([],'synthetic.txt');eq(synthetic.path,undefined,'synthetic has no path');
        web.dropFiles({target},[{{path:'C:\\drop\\a.txt',bytes:'aGVsbG8='}}],{{clientX:2}});
        eq(log.at(-1),'drop:','external drop');
        web.dropFiles({source},[{{path:'C:\\drop\\a.txt',bytes:''}}],{{}});
    "#));
}

const PAGE: &str = r##"<div id=outer><div id=inner>text</div><button id=b>B</button>
<form id=f><input id=t name=t><input id=c type=checkbox><input id=r1 type=radio name=r checked><input id=r2 type=radio name=r>
<label id=l>Label <input id=lc type=checkbox></label><select id=s><option>a</option><option>b</option></select><input id=range type=range>
<textarea id=ta></textarea><button id=submit>Go</button><button id=reset type=reset>R</button></form>
<form id=g><input id=only></form><form id=h><input id=x><button id=disabled disabled>D</button></form>
<a id=hash href="#section">hash</a><a id=same href="index.html#">same</a><a id=away href="https://example.com/">away</a><a id=blank href="other.html" target=_blank>blank</a>
<details id=d><summary id=sum>S</summary>more</details><div id=focusable tabindex=0>F</div></div>"##;

/// The node id of the element matching a selector.
fn node(page: &mut Fixture, selector: &str) -> u32 {
    let value = page.eval(&format!(
        "(() => {{ const element = document.querySelector('{selector}'); return element[Object.getOwnPropertySymbols(element).find((symbol) => String(symbol) === 'Symbol(nativeboat.node)')]; }})()"
    ));
    value.parse().unwrap()
}

#[test]
fn pointer_input_and_hover() {
    let mut page = fixture(PAGE);
    let inner = node(&mut page, "#inner");
    let button = node(&mut page, "#b");
    let focusable = node(&mut page, "#focusable");
    page.check(&format!(
        r#"
        const log = []; const inner = ids('#inner'); const outer = ids('#outer');
        for (const type of ['pointerover', 'mouseover', 'pointerenter', 'mouseenter', 'pointerout', 'mouseout', 'pointerleave', 'mouseleave', 'mousemove', 'pointermove', 'mousedown', 'mouseup', 'click', 'dblclick', 'contextmenu', 'auxclick']) {{
          outer.addEventListener(type, (event) => log.push(type + ':' + event.target.id), true);
        }}
        eq(web.pointer('move', {inner}, {{ clientX: 5 }}), false, 'move');
        eq(log, ['pointerover:inner', 'mouseover:inner', 'pointerenter:outer', 'mouseenter:outer', 'pointerenter:inner', 'mouseenter:inner', 'pointermove:inner', 'mousemove:inner'], 'enter');
        log.length = 0; web.pointer('move', {button}, {{}});
        eq(log, ['pointerout:inner', 'mouseout:inner', 'pointerleave:inner', 'mouseleave:inner', 'pointerover:b', 'mouseover:b', 'pointerenter:b', 'mouseenter:b', 'pointermove:b', 'mousemove:b'], 'move over');
        log.length = 0; eq(web.pointer('leave', null, {{}}), false, 'leave'); eq(log.length, 6, 'left');
        log.length = 0; web.pointer('down', {button}, {{ button: 0 }}); eq(document.activeElement, ids('#b'), 'focused by press');
        web.pointer('up', {button}, {{ button: 0 }}); eq(web.pointer('click', {button}, {{ button: 0 }}), false, 'click');
        web.pointer('click', {button}, {{ button: 2 }}); web.pointer('click', {button}, {{ button: 1 }}); web.pointer('dblclick', {button}, {{}}); eq(web.pointer('other', {button}, {{}}), false, 'unknown');
        assert(log.includes('click:b') && log.includes('contextmenu:b') && log.includes('auxclick:b') && log.includes('dblclick:b'), 'clicks');
        web.pointer('down', {inner}, {{ button: 0 }}); eq(document.activeElement, document.body, 'blurred by press');
        web.pointer('down', {inner}, {{ button: 0 }}); web.pointer('down', {focusable}, {{ button: 2 }}); eq(document.activeElement, document.body, 'right button keeps focus');
        outer.addEventListener('mousedown', (event) => event.preventDefault()); eq(web.pointer('down', {focusable}, {{}}), true, 'cancelled press'); eq(document.activeElement, document.body, 'no focus');
        outer.addEventListener('mousemove', (event) => event.preventDefault()); eq(web.pointer('move', {focusable}, {{}}), true, 'cancelled move');
        outer.addEventListener('mouseup', (event) => event.preventDefault()); eq(web.pointer('up', {focusable}, {{}}), true, 'cancelled up');
        eq(web.wheel({inner}, {{ deltaY: 100 }}), false, 'wheel');
        outer.addEventListener('wheel', (event) => event.preventDefault()); eq(web.wheel({inner}, {{ deltaY: 100 }}), true, 'cancelled wheel');
        "#
    ));
}

/// Related targets in shadow trees are retargeted as targets are (DOM, the
/// dispatch algorithm), as in Chromium: VS Code's context menu, in a shadow
/// root, covers the editor with a block, and the editor's `mouseleave`
/// names the menu's host; out and over events within a shadow tree stay in
/// it.
#[test]
fn pointers_coming_over_shadow_trees_leave_light_ancestors() {
    let mut page = fixture(PAGE);
    page.check(
        r#"
        const idOf = (element) => element[Object.getOwnPropertySymbols(element).find((symbol) => String(symbol) === 'Symbol(nativeboat.node)')];
        const editor = document.createElement('div');
        const span = editor.appendChild(document.createElement('div')).appendChild(document.createElement('span'));
        const host = document.createElement('div');
        document.body.append(editor, host);
        const view = host.attachShadow({ mode: 'open' }).appendChild(document.createElement('div'));
        const block = view.appendChild(document.createElement('div'));
        const log = [];
        editor.addEventListener('mouseleave', (event) => log.push('leave ' + (event.relatedTarget === host)));
        editor.addEventListener('mouseover', () => log.push('over editor'));
        host.addEventListener('mouseenter', () => log.push('enter host'));
        view.addEventListener('mouseenter', () => log.push('enter view'));
        web.pointer('move', idOf(span), { clientX: 1, clientY: 1 });
        eq(log, ['over editor'], 'over');
        log.length = 0;
        web.pointer('move', idOf(block), { clientX: 1, clientY: 1 });
        eq(log, ['leave true', 'enter host', 'enter view'], 'boundary');
        // Within the shadow tree, the out and over events stay in it: the
        // host would be its own related target.
        let seen = null;
        document.addEventListener('mouseout', (event) => log.push('document out ' + (event.relatedTarget === host)));
        view.addEventListener('mouseout', (event) => { seen = event; log.push('view out ' + (event.relatedTarget === view)); });
        log.length = 0;
        web.pointer('move', idOf(view), { clientX: 1, clientY: 1 });
        eq(log, ['view out true'], 'inside');
        eq([seen.target, seen.relatedTarget], [null, null], 'cleared');
        log.length = 0;
        web.pointer('move', idOf(span), { clientX: 1, clientY: 1 });
        eq(log, ['view out false', 'document out false', 'over editor'], 'back');
        const focus = new FocusEvent('focusout', { relatedTarget: block, composed: true, bubbles: true });
        let related = null;
        document.addEventListener('focusout', (event) => { related = event.relatedTarget; });
        span.dispatchEvent(focus);
        eq([related, focus.relatedTarget], [host, host], 'focus');
        "#,
    );
}

/// A captured pointer's moves and release go to the element that captured
/// it wherever the pointer is, as in Chromium: VS Code's minimap slider
/// listens on itself for a drag's moves, and natively the drag stopped once
/// the pointer passed the slider.
#[test]
fn captured_pointers_go_to_the_capturing_element() {
    let mut page = fixture(PAGE);
    let inner = node(&mut page, "#inner");
    let button = node(&mut page, "#b");
    page.check(&format!(
        r#"
        const log = []; const inner = ids('#inner'); const b = ids('#b');
        for (const type of ['gotpointercapture', 'lostpointercapture', 'pointermove', 'mousemove', 'pointerup', 'mouseup', 'pointerover', 'pointerout']) {{
          document.addEventListener(type, (event) => log.push(type + ':' + (event.target.id || event.target.nodeName)), true);
        }}
        throws(() => inner.setPointerCapture(2), 'NotFoundError', 'other pointer');
        throws(() => document.createElement('div').setPointerCapture(1), 'InvalidStateError', 'disconnected');
        inner.setPointerCapture(1); eq(inner.hasPointerCapture(1), false, 'no press');
        inner.addEventListener('pointerdown', (event) => inner.setPointerCapture(event.pointerId));
        web.pointer('down', {inner}, {{ button: 0, buttons: 1 }}); eq(inner.hasPointerCapture(1), true, 'pending');
        log.length = 0; web.pointer('move', {button}, {{ buttons: 1 }});
        eq(log, ['gotpointercapture:inner', 'pointermove:inner', 'mousemove:inner'], 'captured move'); assert(inner.matches(':hover'), 'hovers the capture');
        log.length = 0; web.pointer('up', {button}, {{ button: 0, buttons: 0 }});
        eq(log, ['pointerup:inner', 'mouseup:inner', 'lostpointercapture:inner', 'pointerout:inner', 'pointerover:b'], 'released');
        eq(inner.hasPointerCapture(1), false, 'ended'); assert(b.matches(':hover'), 'hovers what is under');
        log.length = 0; web.pointer('move', {inner}, {{ buttons: 0 }}); eq(log.slice(-2), ['pointermove:inner', 'mousemove:inner'], 'uncaptured');
        // A release before the capture takes effect leaves the pointer free.
        web.pointer('down', {inner}, {{ button: 0, buttons: 1 }}); inner.releasePointerCapture(1); eq(inner.hasPointerCapture(1), false, 'released early');
        log.length = 0; web.pointer('move', {button}, {{ buttons: 1 }}); eq(log.slice(-2), ['pointermove:b', 'mousemove:b'], 'free move');
        web.pointer('up', {button}, {{ button: 0, buttons: 0 }});
        // An element taken out of its document loses the capture to it.
        web.pointer('down', {inner}, {{ button: 0, buttons: 1 }}); web.pointer('move', {button}, {{ buttons: 1 }}); inner.remove();
        log.length = 0; web.pointer('move', {button}, {{ buttons: 1 }});
        eq(log, ['lostpointercapture:#document', 'pointerover:b', 'pointermove:b', 'mousemove:b'], 'removed');
        "#
    ));
}

/// Wheel turns give the legacy deltas Chromium gives, 120 a notch the other
/// way, which VS Code scrolls by before the standard ones: without them it
/// scrolled two and a half times as far a notch.
#[test]
fn wheel_turns_have_legacy_deltas() {
    let mut page = fixture(PAGE);
    let inner = node(&mut page, "#inner");
    page.check(&format!(
        r#"
        const seen = []; ids('#outer').addEventListener('wheel', (event) => seen.push([event.deltaY, event.wheelDeltaX, event.wheelDeltaY, event.wheelDelta, event.deltaMode === event.DOM_DELTA_PIXEL]));
        web.wheel({inner}, {{ deltaY: 100 }}); web.wheel({inner}, {{ deltaX: -50 }}); web.wheel({inner}, {{ deltaY: 0 }});
        eq(seen, [[100, 0, -120, -120, true], [0, 60, 0, 60, true], [0, 0, 0, 0, true]], 'native turns');
        const made = new WheelEvent('wheel', {{ deltaX: 2.7, deltaY: -40.5 }});
        eq([made.wheelDeltaX, made.wheelDeltaY, made.wheelDelta], [-2, 40, 40], 'made');
        eq(new WheelEvent('wheel', {{ deltaY: 10, wheelDeltaY: 7 }}).wheelDeltaY, 7, 'given');
        assert(Object.is(new WheelEvent('wheel').wheelDeltaX, 0), 'zero');
        eq([WheelEvent.DOM_DELTA_PIXEL, WheelEvent.DOM_DELTA_LINE, WheelEvent.DOM_DELTA_PAGE, made.DOM_DELTA_LINE], [0, 1, 2, 1], 'wheel constants');
        eq([KeyboardEvent.DOM_KEY_LOCATION_STANDARD, KeyboardEvent.DOM_KEY_LOCATION_LEFT, KeyboardEvent.DOM_KEY_LOCATION_RIGHT, new KeyboardEvent('keydown').DOM_KEY_LOCATION_NUMPAD], [0, 1, 2, 3], 'key constants');
        try {{ WheelEvent.DOM_DELTA_LINE = 5; }} catch {{}} eq(WheelEvent.DOM_DELTA_LINE, 1, 'constant');
        "#
    ));
}

#[test]
fn keys_and_implicit_submission() {
    let mut page = fixture(PAGE);
    let text = node(&mut page, "#t");
    let only = node(&mut page, "#only");
    let x = node(&mut page, "#x");
    page.check(&format!(
        r#"
        const log = []; document.addEventListener('keydown', (event) => log.push('down:' + event.key + ':' + event.keyCode + ':' + event.target.nodeName));
        document.addEventListener('keypress', (event) => log.push('press:' + event.charCode)); document.addEventListener('keyup', (event) => log.push('up:' + event.key));
        eq(web.key(true, {{ key: 'a', code: 'KeyA' }}), false, 'down'); eq(web.key(false, {{ key: 'a' }}), false, 'up');
        web.key(true, {{ key: 'Shift' }}); web.key(true, {{ key: 'c', ctrlKey: true }}); web.key(true, {{ key: 'ArrowUp' }}); web.key(true, {{}});
        eq(log, ['down:a:65:BODY', 'press:97', 'up:a', 'down:Shift:16:BODY', 'down:c:67:BODY', 'down:ArrowUp:38:BODY', 'down::0:BODY'], 'keys');
        const codes = []; const record = (event) => codes.push(event.keyCode); document.addEventListener('keydown', record);
        web.key(true, {{ key: 'End', code: 'End' }}); web.key(true, {{ key: ';', code: 'Semicolon' }}); web.key(true, {{ key: '!', code: 'Digit1', shiftKey: true }});
        web.key(true, {{ key: '5', code: 'Numpad5' }}); web.key(true, {{ key: 'F5', code: 'F5' }}); web.key(true, {{ key: 'Home' }});
        web.key(true, {{ key: 'End', code: 'Numpad1' }}); web.key(true, {{ key: 'Delete', code: 'NumpadDecimal' }}); web.key(true, {{ key: '.', code: 'NumpadDecimal' }});
        document.removeEventListener('keydown', record); eq(codes, [35, 186, 49, 101, 116, 36, 35, 46, 110], 'physical key codes');
        const submits = []; for (const form of document.forms) form.addEventListener('submit', (event) => {{ submits.push(form.id + ':' + (event.submitter ? event.submitter.id : '')); event.preventDefault(); }});
        web.focus({text}); eq(document.activeElement.id, 't', 'focused'); web.key(true, {{ key: 'Enter' }}); eq(submits, ['f:submit'], 'submit button');
        web.focus({only}); web.key(true, {{ key: 'Enter' }}); eq(submits[1], 'g:', 'no button');
        web.focus({x}); web.key(true, {{ key: 'Enter' }}); eq(submits.length, 2, 'disabled submitter');
        document.addEventListener('keypress', (event) => event.preventDefault()); eq(web.key(true, {{ key: 'Enter' }}), true, 'cancelled press');
        document.addEventListener('keydown', (event) => event.preventDefault()); eq(web.key(true, {{ key: 'b' }}), true, 'cancelled down');
        document.addEventListener('keyup', (event) => event.preventDefault()); eq(web.key(false, {{ key: 'b' }}), true, 'cancelled up');
        web.focus(null); eq(document.activeElement, document.body, 'blurred'); web.focus(null);
        "#
    ));
}

#[test]
fn sequential_focus_and_keyboard_activation() {
    let mut page = fixture(
        "<button id=one>1</button><a id=link href='#here'>link</a><input id=field><div id=plain>x</div>\
         <div id=late tabindex=0>late</div><div id=first tabindex=2>first</div><div id=early tabindex=1>early</div>\
         <div id=skipped tabindex=-1>no</div><button id=off disabled>off</button><div hidden><button id=gone>gone</button></div>\
         <input id=submit type=submit value=Go><button id=inner><span id=label>in</span></button>",
    );
    page.check(
        r#"
        const order = []; const tab = (shift) => { web.key(true, { key: 'Tab', shiftKey: shift }); order.push(document.activeElement.id); };
        for (let i = 0; i < 9; i++) tab(false);
        eq(order, ['early', 'first', 'one', 'link', 'field', 'late', 'submit', 'inner', 'early'], 'forward');
        order.length = 0; tab(true); tab(true); eq(order, ['inner', 'submit'], 'backward');
        web.focus(null); order.length = 0; tab(true); eq(order, ['inner'], 'from nothing backward');
        eq(web.key(true, { key: 'Tab', ctrlKey: true }), false, 'ctrl+tab is not navigation');
        const clicks = []; document.addEventListener('click', (event) => clicks.push(event.target.id));
        document.getElementById('one').focus(); eq(web.key(true, { key: 'Enter' }), true, 'enter activates');
        web.key(true, { key: ' ' }); web.key(false, { key: ' ' });
        document.getElementById('link').focus(); web.key(true, { key: 'Enter' }); web.key(false, { key: ' ' });
        document.getElementById('submit').focus(); web.key(false, { key: ' ' });
        document.getElementById('plain').tabIndex = 0; document.getElementById('plain').focus(); web.key(true, { key: 'Enter' }); web.key(false, { key: ' ' });
        // Native controls activate themselves.
        document.getElementById('one').focus(); eq(web.key(true, { key: 'Enter' }, true), false, 'native enter'); web.key(false, { key: ' ' }, true);
        eq(clicks, ['one', 'one', 'link', 'submit'], 'activated');
        // Disabled controls and their content get no clicks.
        clicks.length = 0; document.getElementById('off').click(); web.pointer('click', ids('#off')[Object.getOwnPropertySymbols(ids('#off')).find((symbol) => String(symbol) === 'Symbol(nativeboat.node)')], {});
        document.getElementById('inner').disabled = true; document.getElementById('label').click(); eq(clicks, [], 'disabled');
        "#,
    );
    // Without focusable elements Tab is left to the platform.
    let mut empty = fixture("<p>text</p>");
    empty.check("eq(web.key(true, { key: 'Tab' }), false, 'nothing to focus');");
}

#[test]
fn script_focus_shows_unless_the_user_last_focused_with_the_mouse() {
    let mut page = fixture("<div id=a tabindex=0>a</div><div id=b tabindex=0>b</div><p id=c>c</p>");
    let a = node(&mut page, "#a");
    let b = node(&mut page, "#b");
    let c = node(&mut page, "#c");
    page.check(&format!(
        r#"
        const visible = (id) => document.getElementById(id).matches(':focus-visible');
        const focus = (id, options) => document.getElementById(id).focus(options);
        focus('a'); eq(visible('a'), true, 'script focus before any input');
        web.pointer('down', {c}, {{ button: 0 }}); focus('b'); eq(visible('b'), true, 'a press that focuses nothing');
        web.pointer('down', {a}, {{ button: 0 }}); eq(visible('a'), false, 'mouse focus');
        focus('b'); eq(visible('b'), false, 'script focus after mouse focus');
        web.key(true, {{ key: 'm', ctrlKey: true, shiftKey: true }}); eq(visible('b'), false, 'a shortcut');
        web.key(true, {{ key: 'ArrowDown' }}); eq(visible('b'), true, 'a plain key shows the focus');
        focus('a'); eq(visible('a'), true, 'script focus after a key');
        web.pointer('down', {b}, {{ button: 0 }}); eq(visible('b'), false, 'mouse focus again');
        focus('a', {{ focusVisible: true }}); eq(visible('a'), true, 'asked to show');
        focus('b', {{ focusVisible: false }}); eq(visible('b'), false, 'asked to hide');
        web.key(true, {{ key: 'Tab' }}); eq(visible(document.activeElement.id), true, 'keyboard navigation');
        focus('a'); eq(visible('a'), true, 'script focus after keyboard navigation');
        "#
    ));
}

#[test]
fn drawn_selects_open_and_follow_keys() {
    let mut page = fixture(
        "<select id=s><option>a</option><option disabled>b</option><option>c</option><option>d</option></select>\
         <select id=m multiple><option>x</option></select><select id=big size=3><option>y</option></select>\
         <select id=none></select><select id=off><option>z</option></select>",
    );
    let select = node(&mut page, "#s");
    let multiple = node(&mut page, "#m");
    let big = node(&mut page, "#big");
    page.check(&format!(
        r#"
        const s = ids('#s'); const log = [];
        for (const type of ['input', 'change']) s.addEventListener(type, () => log.push(type + ':' + s.value));
        // Clicks open drop-downs; scripts cannot.
        web.pointer('click', {select}, {{ button: 0 }}); s.click();
        web.pointer('click', {multiple}, {{ button: 0 }}); web.pointer('click', {big}, {{ button: 0 }});
        const key = (key, init = {{}}) => web.key(true, {{ key, ...init }});
        s.focus();
        eq(key('ArrowDown'), true, 'down'); eq(s.value, 'c', 'skips disabled options');
        key('ArrowRight'); key('End'); eq(s.value, 'd', 'last');
        eq(log, ['input:c', 'change:c', 'input:d', 'change:d'], 'events once per change');
        key('Home'); key('ArrowUp'); eq(s.value, 'a', 'first');
        key('ArrowDown'); key('ArrowLeft'); eq(s.value, 'a', 'back');
        eq(key('x'), false, 'other keys');
        key('Enter'); key(' '); key('F4'); key('ArrowDown', {{ altKey: true }}); key('ArrowUp', {{ altKey: true }});
        eq(s.value, 'a', 'opening keeps the value');
        eq(web.key(true, {{ key: 'ArrowDown' }}, true), false, 'native select');
        eq(s.value, 'a', 'native select keys');
        ids('#none').focus(); eq(key('ArrowDown'), false, 'no options');
        ids('#big').focus(); eq(key('Enter'), false, 'list box');
        const off = ids('#off'); off.focus(); off.disabled = true; eq(key('ArrowDown'), false, 'disabled');
        web.pointer('click', {select}, {{ button: 0, detail: 1 }});
        "#
    ));
    let opened = page
        .page
        .calls
        .borrow()
        .iter()
        .filter(|call| call.starts_with("select "))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(opened, vec![format!("select {select}"); 7]);
}

#[test]
fn typing_selecting_and_activation() {
    let mut page = fixture(PAGE);
    let text = node(&mut page, "#t");
    let select = node(&mut page, "#s");
    let range = node(&mut page, "#range");
    let checkbox = node(&mut page, "#c");
    let radio = node(&mut page, "#r2");
    let label = node(&mut page, "#l");
    let submit = node(&mut page, "#submit");
    let reset = node(&mut page, "#reset");
    let summary = node(&mut page, "#sum");
    let hash = node(&mut page, "#hash");
    let same = node(&mut page, "#same");
    let away = node(&mut page, "#away");
    let blank = node(&mut page, "#blank");
    let disabled = node(&mut page, "#disabled");
    page.check(&format!(
        r#"
        const log = []; const record = (event) => log.push(event.type + ':' + event.target.id);
        for (const type of ['input', 'change', 'click', 'submit', 'reset', 'toggle', 'focus', 'blur']) document.addEventListener(type, record, true);
        const t = ids('#t');
        let tracked = ''; Object.defineProperty(t, 'value', {{ get() {{ return tracked; }}, set(value) {{ tracked = value; }}, configurable: true }});
        web.focus({text}); web.input({text}, 'typed'); eq(tracked, '', 'setter bypassed'); delete t.value; eq(t.value, 'typed', 'native value');
        web.focus(null); eq(log, ['focus:t', 'input:t', 'blur:t', 'change:t'], 'change on blur'); log.length = 0;
        web.focus({text}); web.focus(null); eq(log, ['focus:t', 'blur:t'], 'no change without edit'); log.length = 0;
        web.select({select}, [1]); eq(ids('#s').value, 'b', 'selected'); eq(log, ['input:s', 'change:s'], 'select events'); log.length = 0;
        web.value({range}, 30); eq(ids('#range').value, '30', 'range'); eq(log, ['input:range', 'change:range'], 'range events'); log.length = 0;
        eq(web.activate({checkbox}), true, 'activate'); assert(ids('#c').checked, 'checked'); eq(log, ['click:c', 'input:c', 'change:c'], 'checkbox events'); log.length = 0;
        ids('#c').addEventListener('click', (event) => event.preventDefault()); eq(web.activate({checkbox}), false, 'cancelled'); assert(ids('#c').checked, 'restored'); log.length = 0;
        ids('#c').indeterminate = true; ids('#c').click(); assert(ids('#c').indeterminate, 'indeterminate restored');
        web.activate({radio}); assert(ids('#r2').checked && !ids('#r1').checked, 'radio'); eq(log.slice(-2), ['input:r2', 'change:r2'], 'radio events'); log.length = 0;
        web.activate({radio}); eq(log, ['click:r2'], 'already checked radio');
        ids('#r1').addEventListener('click', (event) => event.preventDefault()); ids('#r1').click(); assert(ids('#r2').checked && !ids('#r1').checked, 'radio restored');
        const lone = document.createElement('input'); lone.type = 'radio'; document.body.appendChild(lone); lone.addEventListener('click', (event) => event.preventDefault()); lone.click(); assert(!lone.checked, 'lone radio restored');
        const ungrouped = document.createElement('input'); ungrouped.type = 'radio'; ungrouped.name = ''; document.body.appendChild(ungrouped); ungrouped.click(); assert(ungrouped.checked, 'ungrouped radio');
        log.length = 0; web.activate({label}); assert(ids('#lc').checked, 'label activates control'); eq(log, ['click:l', 'click:lc', 'input:lc', 'change:lc'], 'label events');
        log.length = 0; ids('#lc').click(); eq(log.filter((entry) => entry.startsWith('click')).length, 1, 'no loop through label');
        document.addEventListener('submit', (event) => event.preventDefault()); log.length = 0; web.activate({submit}); eq(log, ['click:submit', 'submit:f'], 'submit');
        ids('#t').value = 'x'; web.activate({reset}); eq(ids('#t').value, '', 'reset'); web.activate({disabled}); const orphan = document.createElement('button'); orphan.type = 'reset'; orphan.click();
        const formless = document.createElement('button'); document.body.appendChild(formless); formless.click();
        web.activate({summary}); assert(ids('#d').open, 'details opened'); ids('#sum').click(); assert(!ids('#d').open, 'details closed');
        const floating = document.createElement('summary'); floating.click();
        const hashes = []; window.addEventListener('hashchange', (event) => hashes.push(event.newURL)); window.addEventListener('popstate', () => hashes.push('pop'));
        web.activate({hash}); eq(location.hash, '#section', 'hash'); eq(hashes, ['pop', 'file:///C:/app/index.html#section'], 'hash events');
        web.activate({same}); eq(location.hash, '', 'same document');
        const opened = []; web.onopen = (url, target) => opened.push(url + ' ' + target); web.onnavigate = (url) => opened.push('nav ' + url);
        web.activate({blank}); web.activate({away}); eq(opened, ['file:///C:/app/other.html _blank', 'nav https://example.com/'], 'navigation');
        delete web.onopen; delete web.onnavigate; web.activate({blank}); web.activate({away});
        const plain = document.createElement('a'); plain.click(); web.activate({hash});
        "#
    ));
}

#[test]
fn page_lifecycle_and_frames() {
    let page_state = FakePage::default();
    page_state.dark.set(false);
    let mut page = fixture_with("<p id=p autofocus tabindex=0>x</p>", page_state);
    page.check(
        r#"
        const log = []; document.addEventListener('readystatechange', () => log.push(document.readyState));
        document.addEventListener('DOMContentLoaded', () => log.push('dom')); window.addEventListener('load', () => log.push('load'));
        eq(document.readyState, 'loading', 'loading'); web.ready(); eq(log, ['interactive', 'dom', 'complete', 'load'], 'ready'); eq(document.activeElement.id, 'p', 'autofocus');
        web.ready();
        const dark = matchMedia('(prefers-color-scheme: dark)'); eq(dark.matches, false, 'light'); eq(dark.media, '(prefers-color-scheme: dark)', 'media');
        const changes = []; dark.addListener((event) => changes.push('listener')); dark.onchange = () => changes.push('onchange');
        window.addEventListener('resize', () => changes.push('resize')); globalThis.darkList = dark; globalThis.mediaChanges = changes;
        throws(() => new MediaQueryList(), 'TypeError', 'illegal list');
        let frameTime = null; const frame = requestAnimationFrame((time) => { frameTime = time; }); const dropped = requestAnimationFrame(() => { throw new Error('never'); });
        cancelAnimationFrame(dropped); assert(web.hasFrames(), 'frames'); web.frame(12); eq(frameTime, 12, 'frame time'); assert(!web.hasFrames(), 'no frames');
        requestAnimationFrame(() => { throw new Error('frame failed'); }); web.frame(); throws(() => requestAnimationFrame(1), 'TypeError', 'bad frame');
        web.scroll(null); web.scroll(document.documentElement[Object.getOwnPropertySymbols(document.documentElement)[0]]); web.scroll(ids('#p')[Object.getOwnPropertySymbols(ids('#p'))[0]]);
        let leaving = true; window.addEventListener('beforeunload', (event) => { if (!leaving) event.preventDefault(); }); assert(web.beforeUnload(), 'leave');
        leaving = false; assert(!web.beforeUnload(), 'stay'); leaving = true;
        let asked = null; const ask = (event) => { asked = event; event.returnValue = 'unsaved'; }; window.addEventListener('beforeunload', ask);
        assert(!web.beforeUnload() && asked instanceof BeforeUnloadEvent && asked.returnValue === 'unsaved', 'a return value stays');
        window.removeEventListener('beforeunload', ask); window.onbeforeunload = () => 'unsaved'; assert(!web.beforeUnload(), 'a handler result stays');
        window.onbeforeunload = () => undefined; assert(web.beforeUnload(), 'no handler result leaves'); window.onbeforeunload = null; const unloads = []; window.addEventListener('pagehide', () => unloads.push('hide')); window.onunload = () => unloads.push('unload');
        web.unload(); eq(unloads, ['hide', 'unload'], 'unload');
        "#,
    );
    page.page.dark.set(true);
    page.check("web.resize(); eq(mediaChanges, ['resize', 'listener', 'onchange'], 'media change'); web.resize(); eq(mediaChanges.length, 4, 'no second change');");
    page.check("darkList.removeListener(() => {});");
    // The window controls overlay tells the page the title bar area its
    // window's caption buttons leave it, and when that changes.
    page.check("{ const overlay = navigator.windowControlsOverlay; eq(overlay.visible, false, 'no overlay'); eq(overlay.getTitlebarAreaRect().width, 0, 'no area'); assert(overlay instanceof WindowControlsOverlay, 'overlay class'); globalThis.geometry = []; overlay.ongeometrychange = (event) => geometry.push([event.visible, event.titlebarAreaRect.width, event instanceof WindowControlsOverlayGeometryChangeEvent]); }");
    page.page.titlebar.set(Some([0.0, 0.0, 887.0, 34.0]));
    page.check("{ const overlay = navigator.windowControlsOverlay; eq(overlay.visible, true, 'overlay'); eq(overlay.getTitlebarAreaRect().height, 34, 'area height'); web.resize(); eq(geometry, [[true, 887, true]], 'geometry'); web.resize(); eq(geometry.length, 1, 'one change'); throws(() => new WindowControlsOverlayGeometryChangeEvent('geometrychange'), 'TypeError', 'init required'); throws(() => new WindowControlsOverlayGeometryChangeEvent('geometrychange', {}), 'TypeError', 'rect required'); }");
    // A pseudo-element's computed style comes from the page's.
    page.check("{ const style = getComputedStyle(document.body, '::after'); eq(style.width, '', 'pseudo value'); eq(style.length, 0, 'pseudo values'); eq(getComputedStyle(document.body, null).length > 0, true, 'null names the element'); }");
    assert!(
        page.printed()
            .iter()
            .any(|line| line.starts_with("Uncaught Error: frame failed"))
    );
}

/// Clicks are pointer events, as in Chromium: the mouse's from its pointer,
/// a script's from none. The context menu key opens the focused element's
/// menu as it is let go, Shift+F10 as it is pressed, at the selection's
/// caret or the element's middle.
#[test]
fn clicks_and_the_context_menu_key_fire_pointer_events() {
    let mut page =
        fixture("<button id=b>Button</button><div id=edit contenteditable>hello world</div>");
    let button = node(&mut page, "#b");
    let edit = node(&mut page, "#edit");
    let host = page.host.host_object();
    page.host
        .context()
        .global_object()
        .set(js_string!("hostObject"), host, false, page.host.context())
        .unwrap();
    page.check(&format!(
        r#"
        const log = []; const menus = []; hostObject.contextMenu = (params) => menus.push(params);
        for (const type of ['click', 'auxclick', 'contextmenu']) {{
          document.addEventListener(type, (event) => log.push([type, event.target.id, event.constructor.name, event.pointerId, event.pointerType, event.isPrimary, event.detail, event.button, event.buttons]));
        }}
        let at; document.addEventListener('contextmenu', (event) => {{ at = [event.clientX, event.clientY]; }});
        let pressed; document.addEventListener('pointerdown', (event) => {{ pressed = [event.pointerId, event.pointerType, event.isPrimary, event.pressure]; }});
        web.pointer('down', {button}, {{ button: 0, buttons: 1 }}); eq(pressed, [1, 'mouse', true, 0.5], 'a press');
        web.pointer('up', {button}, {{ button: 0 }});
        web.pointer('click', {button}, {{ button: 0, detail: 1 }}); web.pointer('click', {button}, {{ button: 1 }}); ids('#b').click();
        eq(log, [['click', 'b', 'PointerEvent', 1, 'mouse', false, 1, 0, 0], ['auxclick', 'b', 'PointerEvent', 1, 'mouse', false, 1, 1, 0], ['click', 'b', 'PointerEvent', -1, '', false, 0, 0, 0]], 'clicks');
        log.length = 0; ids('#b').addEventListener('contextmenu', (event) => event.preventDefault(), {{ once: true }});
        web.pointer('click', {button}, {{ button: 2 }});
        eq(log.splice(0), [['contextmenu', 'b', 'PointerEvent', 1, 'mouse', false, 0, 2, 0]], 'a context click'); eq(menus.length, 0, 'cancelled');
        web.focus({button}); getSelection().removeAllRanges();
        eq(web.key(true, {{ key: 'ContextMenu' }}), false, 'the press'); eq(log.length, 0, 'nothing on the press');
        eq(web.key(false, {{ key: 'ContextMenu' }}), true, 'the release');
        const box = ids('#b').getBoundingClientRect();
        eq(log.splice(0), [['contextmenu', 'b', 'PointerEvent', 1, 'mouse', false, 0, -1, 0]], 'from the keyboard');
        eq(at, [Math.round(box.x + box.width / 2), Math.round(box.y + box.height / 2)], 'at the middle of the button');
        eq(menus.pop().menuSourceType, 'keyboard', 'the keyboard menu');
        web.key(true, {{ key: 'ContextMenu', ctrlKey: true }}); web.key(false, {{ key: 'ContextMenu', ctrlKey: true }}); eq(log.length, 0, 'not with a modifier');
        ids('#b').addEventListener('keyup', (event) => event.preventDefault(), {{ once: true }});
        web.key(true, {{ key: 'ContextMenu' }}); eq(web.key(false, {{ key: 'ContextMenu' }}), true, 'a cancelled release'); eq(log.length, 0, 'not after a cancelled release');
        web.focus({edit}); const text = ids('#edit').firstChild;
        const range = document.createRange(); range.setStart(text, 2); range.setEnd(text, 5);
        getSelection().removeAllRanges(); getSelection().addRange(range);
        const caret = document.createRange(); caret.setStart(text, 2); const [rect] = caret.getClientRects();
        web.key(true, {{ key: 'F10' }}); eq(log.length, 0, 'F10 alone');
        eq(web.key(true, {{ key: 'F10', shiftKey: true }}), true, 'Shift+F10'); eq(log.splice(0).map((entry) => entry[1]), ['edit'], 'the editing host');
        eq(at, [Math.round(rect.x), Math.round(rect.y + rect.height / 2)], 'at the selection start');
        delete hostObject.contextMenu;
        "#
    ));
}

#[test]
fn uncancelled_context_clicks_describe_their_target_to_the_application() {
    let mut page = fixture(
        "<div id=rich contenteditable><b id=word>bold</b> text</div><textarea id=area>abcdef</textarea>\
         <a id=link href=\"https://example.com/x\">go</a><img id=pic alt=Pic title=Tip><p id=plain>plain</p>",
    );
    let host = page.host.host_object();
    page.host
        .context()
        .global_object()
        .set(js_string!("hostObject"), host, false, page.host.context())
        .unwrap();
    let [word, area, link, pic, plain] =
        ["#word", "#area", "#link", "#pic", "#plain"].map(|selector| node(&mut page, selector));
    page.check(&format!(
        r#"
        const menus = []; hostObject.contextMenu = (params) => menus.push(params);
        const range = document.createRange(); range.selectNodeContents(ids('#word').firstChild);
        getSelection().removeAllRanges(); getSelection().addRange(range);
        eq(web.pointer('click', {word}, {{ button: 2, clientX: 10.4, clientY: 20.6 }}), false, 'rich');
        const rich = menus.pop();
        eq([rich.x, rich.y, rich.isEditable, rich.selectionText, rich.formControlType, rich.mediaType, rich.menuSourceType], [10, 21, true, 'bold', 'none', 'none', 'mouse'], 'rich params');
        eq(rich.editFlags, {{ canUndo: true, canRedo: true, canCut: true, canCopy: true, canPaste: true, canDelete: true, canSelectAll: true, canEditRichly: true }}, 'rich flags');
        eq(rich.inputFieldType, undefined, 'no input field type');
        const area = ids('#area'); area.setSelectionRange(1, 3);
        web.pointer('click', {area}, {{ button: 2 }});
        const field = menus.pop();
        eq([field.isEditable, field.selectionText, field.formControlType, field.editFlags.canEditRichly, field.spellcheckEnabled], [true, 'bc', 'text-area', false, true], 'field');
        getSelection().removeAllRanges();
        web.pointer('click', {link}, {{ button: 2 }});
        const anchor = menus.pop();
        eq([anchor.linkURL, anchor.linkText, anchor.isEditable, anchor.editFlags.canCopy, anchor.editFlags.canPaste], ['https://example.com/x', 'go', false, false, false], 'link');
        web.pointer('click', {pic}, {{ button: 2 }});
        const image = menus.pop();
        eq([image.mediaType, image.altText, image.titleText, image.hasImageContents, image.mediaFlags.canSave], ['image', 'Pic', 'Tip', false, true], 'image');
        // Pages that cancel the event keep the application's menu closed.
        ids('#plain').addEventListener('contextmenu', (event) => event.preventDefault());
        eq(web.pointer('click', {plain}, {{ button: 2 }}), true, 'cancelled');
        eq(menus.length, 0, 'no menu');
        delete hostObject.contextMenu;
        eq(web.pointer('click', {link}, {{ button: 2 }}), false, 'without an application');
        "#
    ));
}

#[test]
fn the_document_focus_follows_its_window_and_frames() {
    let mut page = fixture("<input id=t><iframe id=f></iframe>");
    let text = node(&mut page, "#t");
    let frame = node(&mut page, "#f");
    page.check(&format!(
        r#"
        const log = []; window.addEventListener('focus', (event) => log.push('focus:' + (event.target === window)));
        window.addEventListener('blur', () => log.push('blur')); document.getElementById('f').addEventListener('focus', () => log.push('frame'));
        eq(document.hasFocus(), true, 'a page has the focus at first'); eq(document.implementation.createHTMLDocument('').hasFocus(), false, 'other documents');
        web.windowFocus(true); eq(log, [], 'no change'); web.windowFocus(false); eq(document.hasFocus(), false, 'lost');
        web.windowFocus(false); web.windowFocus(true); eq(log, ['blur', 'focus:true'], 'window events');
        web.focus({text}); web.focusFrame({frame}); eq(document.activeElement.id, 'f', 'the frame element'); web.focusFrame({frame});
        eq(log, ['blur', 'focus:true', 'frame'], 'focused once');
        "#
    ));
}
