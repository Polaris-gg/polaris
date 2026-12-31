//! Pointing at parts of a page, so that an agent knows what is meant. A script of its own does it
//! beside the page: it frames what the pointer is over and what was picked, and keeps the mouse
//! from the page meanwhile.

use super::*;
use crate::context::Quote;
use crate::remark;

/// What a press does while parts of a page are pointed at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    /// Picks an element; with Shift, one more.
    #[default]
    Select,
    /// Frames a part: picks what stands in it, or that place where there is nothing.
    Area,
    Draw,
    /// Takes one of these back.
    Erase,
}

impl Tool {
    pub const ALL: [Tool; 4] = [Tool::Select, Tool::Area, Tool::Draw, Tool::Erase];

    /// The name the script has for it.
    fn name(self) -> &'static str {
        ["select", "area", "draw", "erase"][self as usize]
    }
}

/// What was marked on a page.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Marked {
    pub url: String,
    pub title: String,
    /// Around all of it: left, top, width, height.
    pub at: [f32; 4],
    pub parts: Vec<Part>,
    /// How many places were framed, and lines drawn.
    pub areas: usize,
    pub lines: usize,
    /// The page with the marks on it, as a PNG file. Empty: the browser made none.
    #[serde(skip)]
    pub picture: Vec<u8>,
}

/// An element, told so that it can be found again in the page and in what made it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Part {
    pub tag: String,
    /// `button#save.primary`.
    pub name: String,
    pub selector: String,
    pub html: String,
    /// "color: rgb(0, 0, 0)": what of its looks is not what every element has.
    pub styles: Vec<String>,
    /// The component of React, Vue or Svelte it is of, and the file that is written in, as far as
    /// a page made for its developer tells.
    pub component: String,
    pub source: String,
}

/// [`Part::component`] and [`Part::source`] of the element with this number.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Maker {
    n: usize,
    name: Option<String>,
    file: Option<String>,
    line: Option<u32>,
    column: Option<u32>,
}

impl Marked {
    /// Takes in what [`MAKERS`] found.
    pub(super) fn made(&mut self, found: Value) {
        for maker in serde_json::from_value::<Vec<Maker>>(found).unwrap_or_default() {
            let Some(part) = self.parts.get_mut(maker.n) else { continue };
            part.component = maker.name.unwrap_or_default();
            let place = [maker.line, maker.column].into_iter().map_while(|n| n).map(|n| format!(":{n}"));
            part.source = maker.file.map(|file| file + &place.collect::<String>()).unwrap_or_default();
        }
    }

    /// "button#save.primary", or how many of what there are.
    fn targets(&self) -> String {
        if let ([part], 0, 0) = (&*self.parts, self.areas, self.lines) {
            return part.name.clone();
        }
        let counted = |n: usize, what: &str| (n > 0).then(|| format!("{n} {what}{}", if n == 1 { "" } else { "s" }));
        let all = [counted(self.parts.len(), "selected element"), counted(self.areas, "marked region"), counted(self.lines, "drawing")];
        all.into_iter().flatten().collect::<Vec<_>>().join(", ")
    }

    /// What goes to the agent of it, with what the user says about it.
    pub fn quote(&self, comment: &str) -> Quote {
        let indent = |text: &str, by: &str| text.lines().map(|line| format!("\n{by}{line}")).collect::<String>();
        let parts = self.parts.iter().map(|part| {
            let mut told = format!("- <{}>:", if part.component.is_empty() { &part.tag } else { &part.component });
            for (name, value) in [("selector", &part.selector), ("source", &part.source)] {
                if !value.is_empty() {
                    told.push_str(&format!("\n  {name}: {value}"));
                }
            }
            for (name, value) in [("html", &part.html), ("styles", &part.styles.join("\n"))] {
                if !value.is_empty() {
                    told.push_str(&format!("\n  {name}:{}", indent(value, "    ")));
                }
            }
            told
        });
        remark::on_page(&self.title, &self.url, &self.targets(), &parts.collect::<Vec<_>>().join("\n"), comment)
    }

    /// The part of the picture to send: what was marked, with some of the page around it. Left, top,
    /// width and height, in pixels of a picture that is `size` large. `scale`: how many of those
    /// there are for each of the page.
    pub fn cut(&self, size: (u32, u32), scale: f32) -> [u32; 4] {
        const AROUND: f32 = 24.0;
        let [x, y, width, height] = self.at;
        let from = |at: f32, end: u32| (((at - AROUND) * scale).max(0.0) as u32).min(end.saturating_sub(1));
        let to = |at: f32, end: u32| (((at + AROUND) * scale).ceil().max(0.0) as u32).min(end);
        let (left, top) = (from(x, size.0), from(y, size.1));
        let (right, bottom) = (to(x + width, size.0), to(y + height, size.1));
        [left, top, right.saturating_sub(left).max(1), bottom.saturating_sub(top).max(1)]
    }
}

impl Browser {
    /// Parts of the page can be pointed at with this from now on, framed in the color `ink` with
    /// words in `on` over it (as CSS has them). `None`: that is over, and the marks are gone. Says
    /// whether the page is there for it.
    pub fn mark(&self, tab: Tab, tool: Option<Tool>, ink: &str, on: &str) -> bool {
        self.with(|t| t.mark(tab, tool.map(|tool| json!({"tool": tool.name(), "ink": ink, "on": on}))))
    }

    /// Asks for what was marked: [`News::Marked`]. The marks are gone then.
    pub fn take_marks(&self, tab: Tab) {
        self.with(|t| t.take_marks(tab));
    }
}

impl Talk {
    pub(super) fn mark(&mut self, tab: Tab, how: Option<Value>) -> bool {
        let Some(page) = self.pages.get_mut(&tab) else { return false };
        let Some(beside) = page.beside.filter(|_| how.is_some() || page.marking) else { return false };
        page.marking = how.is_some();
        self.tell(tab, "Runtime.evaluate", json!({"expression": format!("polarisMark({})", how.unwrap_or_default()), "contextId": beside}));
        true
    }

    pub(super) fn take_marks(&mut self, tab: Tab) {
        let Some(beside) = self.pages.get(&tab).filter(|page| page.marking).and_then(|page| page.beside) else { return };
        self.ask(tab, "Runtime.evaluate", json!({"expression": "polarisMarked()", "contextId": beside, "returnByValue": true}), Then::Marked);
        // What made an element is only known in the page's own world.
        self.ask(tab, "Runtime.evaluate", json!({"expression": MAKERS, "returnByValue": true}), Then::Makers);
        self.ask(tab, "Page.captureScreenshot", json!({"format": "png"}), Then::Pictured);
    }

    /// The last of the three answers is there. It is told once the marks are gone: a press gets into
    /// the page faster than words do, and they would keep it to themselves.
    pub(super) fn all_marked(&mut self, tab: Tab, picture: Option<Vec<u8>>) -> Vec<(Tab, News)> {
        let Some(page) = self.pages.get_mut(&tab) else { return Vec::new() };
        let marked = page.marked.take().map(|marked| Box::new(Marked { picture: picture.unwrap_or_default(), ..marked }));
        let Some(beside) = page.beside.filter(|_| std::mem::take(&mut page.marking)) else { return vec![(tab, News::Marked(marked))] };
        self.ask(tab, "Runtime.evaluate", json!({"expression": "polarisMark(null)", "contextId": beside}), Then::Unmarked(marked));
        Vec::new()
    }
}

/// Runs beside each page before [`SCRIPT`], which hears nothing of the mouse while marks are made.
/// What it draws lies over the page and lets the mouse through, but for the frames of other pages:
/// those would keep it to themselves.
pub(super) const MARKS: &str = r#"(()=>{
const NS='http://www.w3.org/2000/svg',picked=new Set(),areas=[],lines=[];
let tool='',ink='',on='',host=null,svg=null,over=null,from=null,box=null,line=null,told='';
const node=(name,more)=>{const n=document.createElementNS(NS,name);for(const k in more)n.setAttribute(k,more[k]);return n};
const rect=e=>{const b=e.getBoundingClientRect();return[b.left,b.top,b.width,b.height]};
const here=([x,y,w,h])=>[x-scrollX,y-scrollY,w,h];
const span=l=>{const x=l.map(p=>p[0]),y=l.map(p=>p[1]),a=Math.min(...x)-2,b=Math.min(...y)-2;return[a,b,Math.max(...x)+2-a,Math.max(...y)+2-b]};
const called=e=>{const c=typeof e.className==='string'?e.className.trim().split(/\s+/).filter(Boolean).slice(0,2).map(n=>'.'+n).join(''):'';return(e.localName+(e.id?'#'+e.id:'')+c).slice(0,60)};
const frame=([x,y,w,h],soft)=>svg.append(node('rect',{x:x+1,y:y+1,width:Math.max(w-2,1),height:Math.max(h-2,1),rx:3,fill:ink,'fill-opacity':soft?.06:.1,stroke:ink,'stroke-width':2}));
const label=(e,[x,y])=>{const t=node('text',{fill:on,'font-family':'system-ui,sans-serif','font-size':12,'font-weight':600});t.textContent=called(e);svg.append(t);
const w=t.getComputedTextLength()+16,l=Math.max(4,Math.min(x,innerWidth-w-4)),u=Math.max(4,y-28);t.setAttribute('x',l+8);t.setAttribute('y',u+16);t.before(node('rect',{x:l,y:u,width:w,height:24,rx:6,fill:ink}))};
const paint=()=>{if(!svg)return;svg.replaceChildren();
for(const f of document.querySelectorAll('iframe,frame,object,embed')){const[x,y,width,height]=rect(f);svg.append(node('rect',{x,y,width,height,fill:'none','pointer-events':'all'}))}
for(const e of picked)if(!e.isConnected)picked.delete(e);
if(over&&!picked.has(over))frame(rect(over));if(box)frame(box);areas.forEach(a=>frame(here(a),true));picked.forEach(e=>frame(rect(e)));
for(const l of line?[...lines,line]:lines)svg.append(node('path',{d:'M'+l.map(p=>(p[0]-scrollX)+' '+(p[1]-scrollY)).join('L'),fill:'none',stroke:ink,'stroke-width':4,'stroke-linecap':'round','stroke-linejoin':'round'}));
picked.forEach(e=>label(e,rect(e)))};
const around=()=>{const all=[...[...picked].map(rect),...areas.map(here),...lines.map(span).map(here)];if(!all.length)return null;
const l=Math.min(...all.map(r=>r[0])),t=Math.min(...all.map(r=>r[1]));return[l,t,Math.max(...all.map(r=>r[0]+r[2]))-l,Math.max(...all.map(r=>r[1]+r[3]))-t]};
const report=()=>{const w=JSON.stringify({marks:{at:around(),n:picked.size+areas.length+lines.length}});if(w!==told)polarisTells(told=w)};
const under=(x,y)=>{let e=document.elementsFromPoint(x,y).find(e=>e!==host&&e!==document.documentElement&&e!==document.body)||null;
while(e&&e.shadowRoot){const i=e.shadowRoot.elementFromPoint(x,y);if(!i||i===e)break;e=i}return e};
const within=([x,y,w,h])=>[...document.querySelectorAll('body *')].filter(e=>e!==host).map(e=>[e,rect(e)]).filter(([e,[a,b,c,d]])=>c>1&&d>1&&a+c/2>=x&&a+c/2<=x+w&&b+d/2>=y&&b+d/2<=y+h
&&(!e.children.length||/^(BUTTON|A)$/.test(e.tagName)||e.getAttribute('role')==='button')).sort((a,b)=>a[1][2]*a[1][3]-b[1][2]*b[1][3]).slice(0,20).map(f=>f[0]);
const wipe=(x,y)=>{const hit=([a,b,c,d])=>x>=a&&x<=a+c&&y>=b&&y<=b+d,e=[...picked].reverse().find(e=>hit(rect(e)));if(e)return picked.delete(e);
const a=areas.findIndex(a=>hit(here(a)));if(a>=0)return areas.splice(a,1);const l=lines.findIndex(l=>hit(here(span(l))));if(l>=0)lines.splice(l,1)};
const does={
pointermove(e){const x=e.clientX,y=e.clientY;over=tool==='select'?under(x,y):null;if(from&&tool==='area')box=[Math.min(x,from[0]),Math.min(y,from[1]),Math.abs(x-from[0]),Math.abs(y-from[1])];if(line)line.push([x+scrollX,y+scrollY])},
pointerdown(e){if(e.button)return;const x=e.clientX,y=e.clientY;if(tool==='erase')wipe(x,y);
else if(tool==='select'){const p=under(x,y);if(p){const was=picked.has(p);if(!e.shiftKey)picked.clear();if(!was)picked.add(p);else picked.delete(p)}}
else{from=[x,y];if(tool==='draw')line=[[x+scrollX,y+scrollY]]}},
pointerup(e){does.pointermove(e);if(box&&box[2]>=3&&box[3]>=3){const all=within(box);if(all.length)all.forEach(e=>picked.add(e));else areas.push([box[0]+scrollX,box[1]+scrollY,box[2],box[3]])}
if(line&&line.length>1)lines.push(line);from=box=line=null},
pointerout(e){if(!e.relatedTarget)over=null}};
for(const name of ['pointermove','pointerdown','pointerup','pointerout','pointerover','mousemove','mousedown','mouseup','mouseover','mouseout','click','dblclick','auxclick','contextmenu','dragstart','keydown','keyup'])
addEventListener(name,e=>{if(!tool)return;e.preventDefault();e.stopImmediatePropagation();if(does[name]){does[name](e);paint();report()}},{capture:true,passive:false});
for(const name of ['scroll','resize'])addEventListener(name,()=>{if(tool){paint();report()}},{capture:true,passive:true});
globalThis.polarisMark=how=>{over=from=box=line=null;
if(!how){tool=told='';picked.clear();areas.length=lines.length=0;if(host)host.remove();host=svg=null;polarisAnew();return}
if(!host){host=document.createElement('div');host.style.cssText='all:initial;position:fixed;inset:0;width:100%;height:100%;max-width:none;max-height:none;margin:0;border:0;padding:0;overflow:hidden;background:none;pointer-events:none;z-index:2147483647'.replace(/;|$/g,'!important;');
svg=node('svg',{width:'100%',height:'100%'});host.attachShadow({mode:'closed'}).append(svg);document.documentElement.append(host);try{host.popover='manual';host.showPopover()}catch{}}
({tool,ink,on}=how);polarisTells('{"pointer":"crosshair"}');paint();report()};
const path=e=>{const root=e.getRootNode(),one=s=>{try{return root.querySelectorAll(s).length===1}catch{return false}};
const own=n=>{if(n.id&&one('#'+CSS.escape(n.id)))return'#'+CSS.escape(n.id);for(const a of['data-testid','data-test','data-cy','name','aria-label']){const v=n.getAttribute(a),s=v&&`${n.localName}[${a}=${JSON.stringify(v)}]`;if(s&&one(s))return s}};
const all=[];for(let n=e;n&&n!==document.documentElement;n=n.parentElement){const o=own(n);if(o){all.unshift(o);break}
const same=n.parentElement?[...n.parentElement.children].filter(c=>c.localName===n.localName):[];all.unshift(CSS.escape(n.localName)+(same.length>1?`:nth-of-type(${same.indexOf(n)+1})`:''));if(one(all.join(' > ')))break}
return(root instanceof ShadowRoot?path(root.host)+' >>> ':'')+all.join(' > ')};
const LOOKS=['display','position','width','height','margin','padding','gap','color','background-color','font-family','font-size','font-weight','line-height','border','border-radius','box-shadow','opacity'];
const PLAIN=/^(normal|none|auto|static|0px|1|rgba\(0, 0, 0, 0\)|0px none.*)$/;
const short=(s,n)=>s.length>n?s.slice(0,n)+'…':s;
globalThis.polarisMarked=()=>{over=box=null;paint();const all=[...picked];
const parts=all.map(e=>{const s=getComputedStyle(e);return{tag:e.localName,name:called(e),selector:path(e),html:short(e.outerHTML.replace(/(["'(]data:[^"')]{60})[^"')]+/g,'$1…'),600),
styles:LOOKS.map(k=>[k,s.getPropertyValue(k)]).filter(([,v])=>v&&!PLAIN.test(v)).map(([k,v])=>`${k}: ${short(v,120)}`)}});
all.forEach((e,n)=>e.setAttribute('data-polaris-part',n));return{url:location.href,title:document.title,at:around()||[0,0,innerWidth,innerHeight],areas:areas.length,lines:lines.length,parts}};
})()"#;

/// Runs in the page itself: which component each of the elements is of that [`MARKS`] numbered, and
/// where that is written. React tells it on what it made while a page is developed, up to version 18
/// with the line; from 19 on there is a stack, whose lines are those of the file as it was served.
const MAKERS: &str = r#"(()=>{
const served=s=>{for(const l of String(s||'').split('\n')){const m=/((?:https?|file|webpack[\w-]*):\/\/[^\s()]*(?:\([\w-]+\)\/)?[^\s()]+?):\d+:\d+\)?$/.exec(l.trim());
if(!m||/node_modules|react-stack|\/@vite|\/_next\/static|\/assets\//.test(m[1]))continue;return m[1].replace(/^webpack[\w-]*:\/\/\/?(\([\w-]+\)\/)?(\.\/)?/,'').replace(/^(https?|file):\/\/[^/]*\/(@fs\/)?/,'').replace(/[?#].*$/,'')}};
const react=f=>{let at=null;for(;f;f=f.return){if(!at){const s=f._debugSource;at=s?{file:s.fileName,line:s.lineNumber,column:s.columnNumber}:null;if(!at){const file=served(f._debugStack&&f._debugStack.stack);if(file)at={file}}}
const t=f.type,c=t&&(typeof t==='function'?t:t.render||t.type),name=c&&(t.displayName||c.displayName||c.name);if(name&&/^[A-Z]\w{2,}/.test(name))return{name,...at}}return at||{}};
const made=e=>{for(let x=e;x;x=x.parentElement){const v=x.__vueParentComponent;if(v)return{name:v.type.name||v.type.__name,file:v.type.__file};
const s=x.__svelte_meta&&x.__svelte_meta.loc;if(s)return{file:s.file,line:s.line,column:s.column};const k=Object.keys(x).find(k=>/^__react(Fiber|InternalInstance)\$/.test(k));if(k)return react(x[k])}return{}};
return[...document.querySelectorAll('[data-polaris-part]')].map(e=>{const n=+e.getAttribute('data-polaris-part');e.removeAttribute('data-polaris-part');try{return{...made(e),n}}catch{return{n}}})})()"#;
