use super::*;

/// An element with an EditContext takes typing, deleting and compositions
/// into the context's text and tells the page with textupdate events; the
/// element's own content does not change, and Enter is left to the page.
#[test]
fn edit_contexts_take_typing_deleting_and_compositions() {
    let mut page = fixture("<div id=e tabindex=0></div><p id=p></p><button id=b>Other</button>");
    page.check(r#"
      const e=ids('#e'),p=ids('#p'),context=new EditContext({text:'ab',selectionStart:1});
      eq([context.text,context.selectionStart,context.selectionEnd],['ab',1,1],'initial state');
      eq(e.editContext,null,'none before');
      e.editContext=context;eq(e.editContext,context,'associated');eq(context.attachedElements(),[e],'attached');
      let error=null;try{p.editContext=context;}catch(caught){error=caught.name;}eq(error,'NotSupportedError','one element');
      error=null;try{ids('#b').editContext=new EditContext();}catch(caught){error=caught.name;}eq(error,'NotSupportedError','buttons refuse');
      error=null;try{p.editContext={};}catch(caught){error=caught.constructor.name;}eq(error,'TypeError','not a context');
      globalThis.events=[];
      context.addEventListener('textupdate',event=>events.push(['text',event.updateRangeStart,event.updateRangeEnd,event.text,event.selectionStart,event.selectionEnd]));
      context.ontextformatupdate=event=>events.push(['format',event.getTextFormats().map(f=>[f.rangeStart,f.rangeEnd,f.underlineStyle,f.underlineThickness])]);
      context.oncharacterboundsupdate=event=>events.push(['bounds',event.rangeStart,event.rangeEnd]);
      eq(typeof context.ontextformatupdate,'function','handler property');
      for(const type of ['compositionstart','compositionend']) context.addEventListener(type,event=>events.push([type,event.data]));
      e.addEventListener('beforeinput',event=>events.push(['beforeinput',event.inputType,event.data,event.cancelable]));
      e.addEventListener('keydown',event=>events.push(['keydown',event.key,event.isComposing]));
      e.focus();
      eq(web.text('x'),true,'typing taken');eq(context.text,'axb','typed');eq(e.textContent,'','element unchanged');
      web.key(true,{key:'Backspace'});eq(context.text,'ab','deleted backward');
      web.key(true,{key:'Delete'});eq(context.text,'a','deleted forward');
      web.key(true,{key:'Enter'});eq(context.text,'a','Enter left to the page');
      web.composition('start');web.composition('update','ni',2);web.text('q');eq(context.text,'ani','preedit; typing waits');
      web.key(true,{key:'n'});
      web.composition('end','你');eq(context.text,'a你','committed');
      eq([context.selectionStart,context.selectionEnd],[2,2],'caret after commit');
      eq(events,[
        ['beforeinput','insertText','x',true],['text',1,1,'x',2,2],
        ['keydown','Backspace',false],['beforeinput','deleteContentBackward',null,true],['text',1,2,'',1,1],
        ['keydown','Delete',false],['beforeinput','deleteContentForward',null,true],['text',1,2,'',1,1],
        ['keydown','Enter',false],['beforeinput','insertParagraph',null,true],
        ['compositionstart',''],['text',1,1,'ni',3,3],['format',[[1,3,'solid','thin']]],['bounds',1,3],
        ['keydown','n',true],
        ['text',1,3,'你',2,2],['format',[]],['compositionend','你'],
      ],'events');
      // A cancelled beforeinput keeps the text; the page's own updates
      // change it without events.
      events.length=0;
      e.addEventListener('beforeinput',event=>event.preventDefault(),{once:true});
      web.text('z');eq(context.text,'a你','cancelled');
      context.updateText(0,1,'xyz');context.updateSelection(9,1);eq([context.text,context.selectionStart,context.selectionEnd],['xyz你',4,1],'page updates');
      context.updateText(3,0,'');eq(context.text,'你','reversed range');
      context.updateControlBounds(new DOMRect(1,2,3,4));context.updateSelectionBounds(new DOMRect(5,6,7,8));
      context.updateCharacterBounds(2,[new DOMRect(1,1,2,2)]);
      eq([context.characterBoundsRangeStart,context.characterBounds().map(r=>[r.x,r.width])],[2,[[1,2]]],'character bounds');
      error=null;try{context.updateSelectionBounds({});}catch(caught){error=caught.constructor.name;}eq(error,'TypeError','bounds are rects');
      eq(events.map(event=>event[0]),['beforeinput'],'only the cancelled beforeinput');
      // Words, surrogate pairs and selections.
      context.updateText(0,1,'one two😀');context.updateSelection(9,9);
      web.key(true,{key:'Backspace'});eq(context.text,'one two','pair deleted whole');
      web.key(true,{key:'Backspace',ctrlKey:true});eq(context.text,'one ','word deleted');
      context.updateSelection(0,0);web.key(true,{key:'Delete',ctrlKey:true});eq(context.text,' ','word deleted forward');
      context.updateText(0,1,'😀');context.updateSelection(0,0);web.key(true,{key:'Delete'});eq(context.text,'','pair deleted forward');
      web.key(true,{key:'Backspace'});eq(context.text,'','nothing before');
      context.updateText(0,0,'abc');context.updateSelection(3,1);web.text('-');eq(context.text,'a-','selection replaced');
      // Focus leaving ends a composition with what it composed.
      events.length=0;
      web.composition('start');web.composition('update','zh');ids('#b').focus();
      eq(events.map(event=>event[0]),['compositionstart','text','format','bounds','format','compositionend'],'ended on blur');
      eq(context.text,'a-zh','kept');web.composition('update','late');eq(context.text,'a-zh','stale update ignored');
      eq(web.composition('start'),true,'no context focused');
      // A second start ends the first; detaching stops typing.
      e.focus();web.composition('start');web.composition('update','a');web.composition('start');web.composition('end','a');
      e.ontextformatupdate=null;context.ontextformatupdate=null;eq(context.ontextformatupdate,null,'handler cleared');
      e.editContext=undefined;eq([e.editContext,context.attachedElements()],[null,[]],'detached');
      eq(web.text('y'),false,'typing not taken');
      p.editContext=context;p.editContext=context;eq(context.attachedElements(),[p],'reattached');
      const other=new EditContext();p.editContext=other;eq([context.attachedElements(),other.attachedElements()],[[],[p]],'replaced');
      eq(typeof TextFormat,'function','TextFormat');eq(new TextFormat().underlineStyle,'none','format defaults');
    "#);
}

/// The focused element's context tells the page where text input goes, from
/// the element's corner, so an IME shows its candidates there.
#[test]
fn edit_contexts_place_text_input_at_their_selection_bounds() {
    let mut page = fixture("<div id=e tabindex=0></div><div id=o tabindex=0></div>");
    // Bounds from the corner of an element's border box.
    let from = |page: &mut Fixture, id: &str, [x, y, width, height]: [f32; 4]| {
        let corner = |page: &mut Fixture, side: &str| -> f32 {
            let script = format!("document.querySelector('#{id}').getBoundingClientRect().{side}");
            page.eval(&script).parse().unwrap()
        };
        let node = page.dom.borrow().focused().unwrap();
        Some((
            node,
            [x - corner(page, "x"), y - corner(page, "y"), width, height],
        ))
    };
    page.check(
        r#"
      const e=ids('#e'),context=new EditContext();e.editContext=context;
      context.updateSelectionBounds(new DOMRect(1,2,3,4));
    "#,
    );
    assert_eq!(page.dom.borrow().input_bounds(), None);
    page.check(
        "ids('#e').focus();ids('#e').editContext.updateSelectionBounds(new DOMRect(50,60,0,9));",
    );
    let expected = from(&mut page, "e", [50.0, 60.0, 0.0, 9.0]);
    assert_eq!(page.dom.borrow().input_bounds(), expected);
    page.check("ids('#e').editContext=null;");
    assert_eq!(page.dom.borrow().input_bounds(), None);
    // Attaching to the focused element, and starting a composition, show
    // the bounds the context has.
    page.check(
        r#"
      const o=ids('#o'),context=new EditContext();context.updateSelectionBounds(new DOMRect(70,80,1,2));
      o.focus();o.editContext=context;
    "#,
    );
    let expected = from(&mut page, "o", [70.0, 80.0, 1.0, 2.0]);
    assert_eq!(page.dom.borrow().input_bounds(), expected);
    page.dom.borrow_mut().set_input_bounds(None);
    page.check("web.composition('start');web.composition('end','');");
    assert_eq!(page.dom.borrow().input_bounds(), expected);
}
