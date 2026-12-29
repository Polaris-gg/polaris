//! Diagrams in what an agent writes (`MermaidDiagram.tsx` in the Electron app): a block of code in
//! Mermaid's language is shown as the picture it describes, once the reply is written. Under it, as
//! under a table, are the switch to its code and Copy; a click opens it large.
//!
//! One is drawn when it is about to come into sight, away from the window's thread, and kept. That
//! reads no files and asks no other computer. Its letters become outlines, so what is kept needs no
//! fonts and is sharp at any size.

use crate::app::{App, Msg};
use crate::chat::{block_key, copy_mini, mini};
use crate::file_picture::{self, Picture};
use crate::theme::Tokens;
use crate::ui::fade;
use crate::uifont::{self, Wrapping, text};
use crate::view::El;
use crate::viewer::ViewerMsg;
use iced::advanced::svg::Data;
use iced::widget::{column, container, mouse_area, row, sensor, space, svg};
use iced::{Alignment, Length, Size, Task, mouse};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

/// So many are kept (`MAX_CACHED_RENDERS`).
const KEPT: usize = 64;
/// The place of one that is not drawn yet is this high.
const PLACE: f32 = 144.0;
/// It is drawn when it is this far out of sight.
const AHEAD: f32 = 800.0;
/// How the reasons begin for which one is not drawn the short way, or at all.
const NOT_SHORT: &str = "SVG output profile `native-compact` is unsupported";
const UNKNOWN: &str = "Unsupported diagram type";
/// Laying one out is given up after this long.
const PATIENCE: Duration = Duration::from_secs(5);
/// The stack for it: parts can be inside each other many levels deep.
const STACK: usize = 32 << 20;
/// Large, it is drawn with so many pixels for one of its own, and no side of it with more than
/// `LARGE` of them.
const CLOSE: f32 = 4.0;
const LARGE: u32 = 4096;

/// A diagram as it is drawn.
#[derive(Debug)]
pub struct Drawing {
    /// As large as it is by itself.
    size: Size,
    svg: svg::Handle,
}

#[derive(Debug)]
enum Made {
    Soon,
    Yes(Arc<Drawing>),
    /// Why not.
    No(String),
}

/// What tells one drawing from another: its source, and what it is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Look {
    source: u64,
    dark: bool,
    family: &'static str,
}

impl Look {
    fn of(t: Tokens, source: &str) -> Look {
        Look { source: block_key(source), dark: t.dark, family: uifont::family() }
    }
}

#[derive(Default)]
pub struct Diagrams {
    made: HashMap<Look, Made>,
    /// Those that are drawn, the oldest first.
    order: VecDeque<Look>,
    /// The blocks that show their code, by [`block_key`].
    code: HashSet<u64>,
}

#[derive(Clone, Debug)]
pub enum DiagramMsg {
    /// The one with this source comes into sight, and is not drawn yet.
    Seen(Look, String),
    Drawn(Look, Result<Arc<Drawing>, String>),
    /// The code of this block instead of its picture, or the picture again.
    Switch(u64),
    /// A click on it.
    Large(Arc<Drawing>),
}

impl Diagrams {
    /// Whether this block shows its code.
    pub fn as_code(&self, key: u64) -> bool {
        self.code.contains(&key)
    }

    /// This one is to be drawn. `false`: it is there, or on its way.
    fn begin(&mut self, look: Look) -> bool {
        let new = !self.made.contains_key(&look);
        if new {
            self.made.insert(look, Made::Soon);
        }
        new
    }

    fn put(&mut self, look: Look, drawn: Result<Arc<Drawing>, String>) {
        self.made.insert(look, drawn.map_or_else(Made::No, Made::Yes));
        self.order.push_back(look);
        if self.order.len() > KEPT {
            let oldest = self.order.pop_front();
            oldest.and_then(|look| self.made.remove(&look));
        }
    }
}

/// A block of Mermaid's language as the picture it describes, at most `room` wide.
pub(crate) fn shown<'a>(t: Tokens, diagrams: &'a Diagrams, source: &'a str, copied: Option<&str>, room: f32) -> El<'a> {
    let look = Look::of(t, source);
    let body: El<'a> = match diagrams.made.get(&look) {
        Some(Made::Yes(drawing)) => {
            // Its own size at the most.
            let k = (room / drawing.size.width).min(t.s(1.0));
            let face = svg(drawing.svg.clone()).width(drawing.size.width * k).height(drawing.size.height * k);
            mouse_area(container(face).center_x(Length::Fill)).on_press(Msg::Diagram(DiagramMsg::Large(drawing.clone()))).interaction(mouse::Interaction::ZoomIn).into()
        }
        Some(Made::No(why)) => {
            let why = text(format!("Unable to render diagram: {why}")).size(t.s(12.0)).color(t.error_text).wrapping(Wrapping::WordOrGlyph);
            let code = crate::chat::prose(t, source).font(uifont::code_font()).size(t.s(12.0)).color(fade(t.foreground, 0.8));
            column![why, code].spacing(8).into()
        }
        made => {
            let words = container(text("Rendering diagram").size(t.s(12.0)).color(t.muted_foreground)).center_x(Length::Fill).center_y(t.s(PLACE));
            match made {
                Some(_) => words.into(),
                None => sensor(words).key(look).anticipate(AHEAD).on_show(move |_| Msg::Diagram(DiagramMsg::Seen(look, source.to_owned()))).into(),
            }
        }
    };
    let code = mini(t, "code", "Show code", t.muted_foreground, Msg::Diagram(DiagramMsg::Switch(block_key(source))));
    let foot = row![code, space::horizontal(), copy_mini(t, source, copied, "Copy code")].align_y(Alignment::Center);
    column![body, foot].spacing(2).into()
}

impl App {
    pub(crate) fn diagram_update(&mut self, msg: DiagramMsg) -> Task<Msg> {
        let diagrams = &mut self.blocks.diagrams;
        match msg {
            DiagramMsg::Seen(look, source) => {
                if diagrams.begin(look) {
                    return Task::perform(drawn(look, source), move |made| Msg::Diagram(DiagramMsg::Drawn(look, made)));
                }
            }
            DiagramMsg::Drawn(look, made) => diagrams.put(look, made),
            DiagramMsg::Switch(key) => {
                if !diagrams.code.remove(&key) {
                    diagrams.code.insert(key);
                }
            }
            DiagramMsg::Large(drawing) => {
                let work = async move { tokio::task::spawn_blocking(move || drawing.large()).await.ok().flatten() };
                return Task::perform(work, |made| made.map_or(Msg::Nothing, |made| Msg::Viewer(ViewerMsg::Made(made, "Mermaid diagram"))));
            }
        }
        Task::none()
    }
}

impl Drawing {
    /// Its pixels, to look at it closely.
    fn large(&self) -> Option<Picture> {
        let Data::Bytes(bytes) = self.svg.data() else { return None };
        Picture::vector(bytes, CLOSE, LARGE)
    }

    /// `svg` with outlines in the place of its words.
    fn outlined(svg: &str) -> Result<Drawing, String> {
        use resvg::usvg;
        let tree = usvg::Tree::from_str(svg, &file_picture::options(true)).map_err(|e| e.to_string())?;
        let size = Size::new(tree.size().width(), tree.size().height());
        Ok(Drawing { size, svg: svg::Handle::from_memory(tree.to_string(&usvg::WriteOptions::default()).into_bytes()) })
    }
}

async fn drawn(look: Look, source: String) -> Result<Arc<Drawing>, String> {
    let (tell, told) = tokio::sync::oneshot::channel();
    let work = move || drop(tell.send(draw(look, &source).map(Arc::new)));
    std::thread::Builder::new().name("diagram".into()).stack_size(STACK).spawn(work).map_err(|e| e.to_string())?;
    told.await.unwrap_or_else(|_| Err("The diagram could not be rendered.".into()))
}

/// Draws `source` in the letters of the window, for a dark or a light one.
fn draw(look: Look, source: &str) -> Result<Drawing, String> {
    use merman::svg::{SvgOutputProfile, SvgPipeline};
    use merman::{MermaidEngine, OperationControl, Renderer, SourcePresentationConfig};
    // What the Electron app sets, but for what only a web page needs. What the diagram itself says
    // about its theme and its layout comes first.
    let mut settings = serde_json::json!({
        "theme": if look.dark { "dark" } else { "default" },
        "look": "classic",
        "fontFamily": look.family,
        "securityLevel": "strict",
        "htmlLabels": false,
        "flowchart": { "htmlLabels": false },
    });
    if look.dark {
        settings["themeVariables"] = serde_json::json!({ "useGradient": false });
    }
    let engine = || MermaidEngine::new().with_site_config(SourcePresentationConfig::from_value(settings.clone()));
    let render = |renderer: Renderer, profile| {
        let request = renderer.default_svg_request().with_output_profile(profile);
        let made = renderer.render_svg_with(source.trim(), request, OperationControl::new().with_deadline(PATIENCE));
        made.map(|made| made.svg().to_owned()).map_err(|e| e.to_string())
    };
    // The short way is some ten times faster, and does not know every sign there is.
    let short = render(Renderer::new().with_presentation_engine(engine()), SvgOutputProfile::NativeCompact);
    let svg = match short {
        Err(why) if why.starts_with(NOT_SHORT) => {
            let whole = Renderer::builder().with_svg_pipeline(SvgPipeline::resvg_safe()).build().map_err(|e| e.to_string())?;
            render(whole.with_presentation_engine(engine()), SvgOutputProfile::MermaidV12Parity)
        }
        made => made,
    };
    Drawing::outlined(&svg.map_err(|why| if why.starts_with(UNKNOWN) { "Polaris does not draw this kind of diagram.".to_owned() } else { why })?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(source: &str) -> [Result<Drawing, String>; 2] {
        [Tokens::dark(), Tokens::light()].map(|t| draw(Look::of(t, source), source))
    }

    fn svg(drawing: &Drawing) -> String {
        let Data::Bytes(bytes) = drawing.svg.data() else { panic!("no bytes") };
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[test]
    fn the_kinds_of_diagrams_are_drawn_for_a_dark_and_a_light_window() {
        for source in [
            "flowchart LR\n    subgraph one[First]\n        A[Start] --> B{Ready?}\n    end\n    B -- yes --> C((End))",
            "sequenceDiagram\n    Alice->>+Bob: Hello\n    Bob-->>-Alice: Hi",
            "classDiagram\n    Animal <|-- Duck\n    Animal : +int age\n    Duck : +swim()",
            "stateDiagram-v2\n    [*] --> Idle\n    Idle --> Busy: work\n    Busy --> [*]",
            "erDiagram\n    CUSTOMER ||--o{ ORDER : places",
            "gantt\n    dateFormat YYYY-MM-DD\n    section Build\n    Frame :a1, 2026-01-01, 5d\n    Roof :after a1, 3d",
            "pie title Pets\n    \"Dogs\" : 6\n    \"Cats\" : 4",
            "mindmap\n  root((Polaris))\n    Window\n    Agents",
            "gitGraph\n    commit\n    branch next\n    commit\n    checkout main\n    merge next",
            "journey\n    title A day\n    section Work\n      Tea: 5: Me",
            "timeline\n    title Releases\n    2025 : First\n    2026 : Second",
            "xychart-beta\n    x-axis [a, b, c]\n    bar [1, 3, 2]",
            "quadrantChart\n    x-axis Low --> High\n    y-axis Low --> High\n    One: [0.3, 0.6]",
        ] {
            let [dark, light] = drawn(source).map(|made| made.unwrap_or_else(|why| panic!("{source}: {why}")));
            assert!(dark.size.width > 40.0 && dark.size.height > 30.0, "{source}: {:?}", dark.size);
            // Outlines need no fonts where it is shown.
            assert!(!svg(&dark).contains("<text"), "{source}");
            assert_ne!(svg(&dark), svg(&light), "{source}");
        }
    }

    #[test]
    fn signs_that_the_short_way_does_not_know_are_drawn_too() {
        for source in [
            "sequenceDiagram\n    actor U as User\n    box Back end\n    participant A\n    end\n    U->>A: Hi",
            "flowchart TD\n    A <--> B\n    B --x C\n    C --o D",
            "classDiagram\n    class Duck {\n        +quack()$\n    }",
        ] {
            assert!(drawn(source).iter().all(Result::is_ok), "{source}");
        }
    }

    #[test]
    fn what_cannot_be_drawn_says_why() {
        let why = |source: &str| drawn(source).map(|made| made.err().unwrap());
        let [dark, light] = why("flowchart LR\n    A[Start --> B");
        assert!(dark.contains("Unterminated node label"), "{dark}");
        assert_eq!(dark, light);
        assert_eq!(why("sankey-beta\n    a,b,1")[0], "Polaris does not draw this kind of diagram.");
        assert!(!why("just words")[0].is_empty());
    }

    #[test]
    fn a_diagram_brings_nothing_in_from_elsewhere() {
        let source = "flowchart LR\n    A@{ img: \"https://example.com/a.png\", label: \"Picture\", w: 60, h: 60 } --> B[\"<img src='https://example.com/b.png'>\"]\n    click B \"https://example.com\"";
        for made in drawn(source) {
            // It may as well be refused.
            assert!(made.is_err() || !svg(&made.unwrap()).contains("example.com"));
        }
    }

    #[test]
    fn a_block_is_a_picture_until_its_code_is_asked_for() {
        let mut diagrams = Diagrams::default();
        let [one, two] = ["one", "two"].map(|source| Look::of(Tokens::dark(), source));
        assert!(!diagrams.as_code(one.source));
        assert!(diagrams.begin(one), "it is drawn once");
        assert!(!diagrams.begin(one));
        assert_ne!(one, Look::of(Tokens::light(), "one"), "and once more for a light window");
        // The oldest make room, and are drawn again when they come back into sight.
        diagrams.put(one, Err("no".into()));
        for n in 0..KEPT {
            diagrams.put(Look { source: n as u64, ..two }, Err("no".into()));
        }
        assert_eq!((diagrams.made.len(), diagrams.order.len()), (KEPT, KEPT));
        assert!(diagrams.begin(one));
    }

    #[test]
    fn large_it_has_more_pixels_but_not_too_many() {
        let source = "flowchart LR\n    A --> B";
        let [dark, _] = drawn(source);
        let dark = dark.unwrap();
        let picture = dark.large().unwrap();
        assert_eq!(picture.size, dark.size);
        let long: String = (0..60).map(|n| format!("    N{n}[A longer label here] --> N{}\n", n + 1)).collect();
        let long = draw(Look::of(Tokens::dark(), "long"), &format!("flowchart LR\n{long}")).unwrap();
        assert!(long.size.width > LARGE as f32 && long.large().is_some());
    }
}
