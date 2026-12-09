//! Beacon's UI layer.
//!
//! The application describes the whole window as a tree of [`El`]s every
//! time something changes. [`render`] lays the tree out with flexbox,
//! paints it into draw instances, and returns a [`Frame`] recording where
//! interactive elements and embedded slots (terminal panes) ended up.
//! Application state lives in the application; this layer keeps none.

mod input;
pub use input::TextInput;

use unicode_segmentation::UnicodeSegmentation;
use beacon_render::{Font, Glyphs, Instance, KIND_ROUNDED, KIND_ROUNDED_STROKE, KIND_SOLID, NO_CLIP};
use taffy::prelude::*;

pub type Color = [f32; 4];

/// Opaque colour from 0xRRGGBB.
pub const fn rgb(hex: u32) -> Color {
    [((hex >> 16) & 0xff) as f32 / 255.0, ((hex >> 8) & 0xff) as f32 / 255.0, (hex & 0xff) as f32 / 255.0, 1.0]
}

/// Colour from 0xRRGGBB with the given opacity.
pub const fn rgba(hex: u32, alpha: f32) -> Color {
    let c = rgb(hex);
    [c[0], c[1], c[2], alpha]
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// The part of this rectangle inside `other`, if there is any.
    pub fn within(&self, other: &Rect) -> Option<Rect> {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let (right, bottom) = ((self.x + self.w).min(other.x + other.w), (self.y + self.h).min(other.y + other.h));
        (right > x && bottom > y).then_some(Rect { x, y, w: right - x, h: bottom - y })
    }
}

/// Identifies an interactive element or a slot. The application chooses values.
pub type Id = u64;

#[derive(Clone, Debug)]
struct Text {
    content: String,
    font: Font,
    px: f32,
    bold: bool,
    color: Color,
}

/// One node of the UI tree.
#[derive(Clone, Debug, Default)]
pub struct El {
    style: Style,
    bg: Option<Color>,
    hover_bg: Option<Color>,
    hover_fg: Option<Color>,
    radius: f32,
    border: Option<(f32, Color)>,
    text: Option<Text>,
    id: Option<Id>,
    slot: Option<Id>,
    truncate: bool,
    /// How far the children are moved up, when this element shows only
    /// what fits inside it.
    scroll: Option<f32>,
    children: Vec<El>,
}

/// A container laying its children out left to right, centred vertically.
pub fn row() -> El {
    El { style: Style { display: Display::Flex, flex_direction: FlexDirection::Row, align_items: AlignItems::CENTER, ..Default::default() }, ..Default::default() }
}

/// A container laying its children out top to bottom, stretched horizontally.
pub fn col() -> El {
    El { style: Style { display: Display::Flex, flex_direction: FlexDirection::Column, ..Default::default() }, ..Default::default() }
}

/// A single line of text.
pub fn text(content: impl Into<String>, px: f32, color: Color) -> El {
    El { text: Some(Text { content: content.into(), font: Font::Ui, px, bold: false, color }), style: Style { flex_shrink: 0.0, ..Default::default() }, ..Default::default() }
}

/// An empty element that takes up the remaining space.
pub fn spacer() -> El {
    El::default().grow()
}

/// A region the application fills itself (a terminal pane).
pub fn slot(id: Id) -> El {
    El { slot: Some(id), ..Default::default() }.grow()
}

impl El {
    pub fn child(mut self, el: El) -> Self {
        self.children.push(el);
        self
    }

    pub fn children(mut self, els: impl IntoIterator<Item = El>) -> Self {
        self.children.extend(els);
        self
    }

    /// Take the remaining space along the parent's main axis.
    pub fn grow(mut self) -> Self {
        self.style.flex_grow = 1.0;
        self.style.flex_basis = length(0.0);
        self.style.min_size = Size { width: length(0.0), height: length(0.0) };
        self
    }

    pub fn w(mut self, px: f32) -> Self {
        self.style.size.width = length(px);
        self.style.flex_shrink = 0.0;
        self
    }

    pub fn h(mut self, px: f32) -> Self {
        self.style.size.height = length(px);
        self.style.flex_shrink = 0.0;
        self
    }

    pub fn max_w(mut self, px: f32) -> Self {
        self.style.max_size.width = length(px);
        self
    }

    /// Fill the parent's height (for children of a row).
    pub fn fill_h(mut self) -> Self {
        self.style.align_self = Some(AlignSelf::STRETCH);
        self
    }

    pub fn gap(mut self, px: f32) -> Self {
        self.style.gap = Size { width: length(px), height: length(px) };
        self
    }

    /// Padding: horizontal, vertical.
    pub fn pad(mut self, x: f32, y: f32) -> Self {
        self.style.padding = taffy::Rect { left: length(x), right: length(x), top: length(y), bottom: length(y) };
        self
    }

    /// Centre children on both axes.
    pub fn center(mut self) -> Self {
        self.style.align_items = AlignItems::CENTER;
        self.style.justify_content = JustifyContent::CENTER;
        self
    }

    pub fn bg(mut self, c: Color) -> Self {
        self.bg = Some(c);
        self
    }

    /// Background while the pointer is over this element. Needs [`El::id`].
    pub fn hover_bg(mut self, c: Color) -> Self {
        self.hover_bg = Some(c);
        self
    }

    /// Text colour of all descendants while the pointer is over this element.
    pub fn hover_fg(mut self, c: Color) -> Self {
        self.hover_fg = Some(c);
        self
    }

    pub fn radius(mut self, px: f32) -> Self {
        self.radius = px;
        self
    }

    pub fn border(mut self, width: f32, c: Color) -> Self {
        self.border = Some((width, c));
        self
    }

    /// Make the element interactive: it is reported by [`Frame::hit`].
    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }

    pub fn min_w(mut self, px: f32) -> Self {
        self.style.min_size.width = length(px);
        self
    }

    /// Allow the element to get narrower than its content when space runs out.
    pub fn shrink(mut self) -> Self {
        self.style.flex_shrink = 1.0;
        self.style.min_size.width = length(0.0);
        self
    }

    /// Centre children across the container's cross axis only.
    pub fn align_center(mut self) -> Self {
        self.style.align_items = AlignItems::CENTER;
        self
    }

    /// For text: shrink with the available space and end in an ellipsis.
    /// Show only what fits inside this element, with its children moved
    /// up by `offset` pixels. Children keep their sizes however many
    /// there are; what is outside is neither drawn nor clickable.
    pub fn scroll(mut self, offset: f32) -> Self {
        self.scroll = Some(offset);
        self.style.overflow = taffy::Point { x: taffy::Overflow::Hidden, y: taffy::Overflow::Hidden };
        self
    }

    pub fn truncate(mut self) -> Self {
        self.truncate = true;
        self.shrink()
    }

    pub fn bold(mut self) -> Self {
        if let Some(t) = &mut self.text {
            t.bold = true;
        }
        self
    }

    pub fn font(mut self, font: Font) -> Self {
        if let Some(t) = &mut self.text {
            t.font = font;
        }
        self
    }
}

/// Result of laying out and painting one frame.
#[derive(Debug, Default)]
pub struct Frame {
    hits: Vec<(Id, Rect)>,
    slots: Vec<(Id, Rect)>,
}

impl Frame {
    /// The topmost interactive element under the point.
    pub fn hit(&self, x: f32, y: f32) -> Option<Id> {
        self.hits.iter().rev().find(|(_, r)| r.contains(x, y)).map(|(id, _)| *id)
    }

    pub fn slot(&self, id: Id) -> Option<Rect> {
        self.slots.iter().find(|(s, _)| *s == id).map(|(_, r)| *r)
    }

    pub fn rect(&self, id: Id) -> Option<Rect> {
        self.hits.iter().find(|(s, _)| *s == id).map(|(_, r)| *r)
    }
}

fn build(tree: &mut TaffyTree<()>, el: &El, glyphs: &mut Glyphs) -> NodeId {
    let mut style = el.style.clone();
    if let Some(t) = &el.text {
        let (w, h) = glyphs.measure(&t.content, t.font, t.px, t.bold);
        style.size = Size { width: length(w), height: length(h) };
    }
    let children: Vec<NodeId> = el.children.iter().map(|c| build(tree, c, glyphs)).collect();
    tree.new_with_children(style, &children).expect("taffy node")
}

struct PaintCtx<'a> {
    tree: &'a TaffyTree<()>,
    glyphs: &'a mut Glyphs,
    out: &'a mut Vec<Instance>,
    frame: Frame,
    pointer: Option<(f32, f32)>,
    /// The rectangle painting is confined to, inside a scrolled element.
    clip: Option<Rect>,
}

/// The longest prefix of the text that fits `max_w` with an ellipsis.
fn fit(glyphs: &mut Glyphs, t: &Text, max_w: f32) -> String {
    // Cut only between grapheme clusters, never inside one.
    let ends: Vec<usize> = t.content.grapheme_indices(true).map(|(i, g)| i + g.len()).collect();
    let candidate = |n: usize| format!("{}\u{2026}", t.content[..if n == 0 { 0 } else { ends[n - 1] }].trim_end());
    let (mut lo, mut hi) = (0, ends.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if glyphs.measure(&candidate(mid), t.font, t.px, t.bold).0 <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 && glyphs.measure("\u{2026}", t.font, t.px, t.bold).0 > max_w { String::new() } else { candidate(lo) }
}

fn paint(ctx: &mut PaintCtx<'_>, el: &El, node: NodeId, ox: f32, oy: f32, inherited_fg: Option<Color>) {
    let l = ctx.tree.layout(node).expect("layout");
    let r = Rect { x: (ox + l.location.x).round(), y: (oy + l.location.y).round(), w: l.size.width.round(), h: l.size.height.round() };
    let hovered = el.id.is_some() && ctx.pointer.is_some_and(|(x, y)| r.contains(x, y) && ctx.clip.is_none_or(|c| c.contains(x, y)));

    let bg = if hovered { el.hover_bg.or(el.bg) } else { el.bg };
    if let Some(color) = bg {
        let kind = if el.radius > 0.0 { KIND_ROUNDED } else { KIND_SOLID };
        ctx.out.push(Instance { pos: [r.x, r.y], size: [r.w, r.h], uv_pos: [el.radius, 0.0], uv_size: [0.0; 2], color, kind, clip: NO_CLIP });
    }
    if let Some((width, color)) = el.border {
        ctx.out.push(Instance { pos: [r.x, r.y], size: [r.w, r.h], uv_pos: [el.radius, width], uv_size: [0.0; 2], color, kind: KIND_ROUNDED_STROKE, clip: NO_CLIP });
    }
    let fg = if hovered { el.hover_fg.or(inherited_fg) } else { inherited_fg };
    if let Some(t) = &el.text {
        let fitted;
        let mut shown = t.content.as_str();
        if el.truncate && ctx.glyphs.measure(shown, t.font, t.px, t.bold).0 > r.w + 0.5 {
            fitted = fit(ctx.glyphs, t, r.w);
            shown = &fitted;
        }
        ctx.glyphs.push_run(shown, t.font, t.px, t.bold, r.x, r.y, fg.unwrap_or(t.color), ctx.out);
    }
    if let Some(id) = el.id {
        ctx.frame.hits.push((id, r));
    }
    if let Some(id) = el.slot {
        ctx.frame.slots.push((id, r));
    }
    let children = ctx.tree.children(node).expect("children");
    let Some(offset) = el.scroll else {
        for (child, child_node) in el.children.iter().zip(children) {
            paint(ctx, child, child_node, ox + l.location.x, oy + l.location.y, fg);
        }
        return;
    };
    // Paint the children moved up, then cut what they drew, and where
    // they can be clicked, down to this element.
    let outer = ctx.clip;
    let Some(window) = outer.map_or(Some(r), |c| r.within(&c)) else { return };
    let (first_quad, first_hit, first_slot) = (ctx.out.len(), ctx.frame.hits.len(), ctx.frame.slots.len());
    ctx.clip = Some(window);
    for (child, child_node) in el.children.iter().zip(children) {
        paint(ctx, child, child_node, ox + l.location.x, oy + l.location.y - offset.round(), fg);
    }
    ctx.clip = outer;
    let (right, bottom) = (window.x + window.w, window.y + window.h);
    let kept = retain_in(&mut ctx.out[first_quad..], |q| {
        q.clip = [q.clip[0].max(window.x), q.clip[1].max(window.y), q.clip[2].min(right), q.clip[3].min(bottom)];
        q.pos[0] < right && q.pos[1] < bottom && q.pos[0] + q.size[0] > window.x && q.pos[1] + q.size[1] > window.y
    });
    ctx.out.truncate(first_quad + kept);
    for list in [(&mut ctx.frame.hits, first_hit), (&mut ctx.frame.slots, first_slot)] {
        let (list, first) = list;
        let kept = retain_in(&mut list[first..], |(_, rect)| rect.within(&window).map(|inside| *rect = inside).is_some());
        list.truncate(first + kept);
    }
}

/// Keep the items `keep` says to, in order at the front of the slice,
/// and return how many those are.
fn retain_in<T: Copy>(items: &mut [T], mut keep: impl FnMut(&mut T) -> bool) -> usize {
    let mut kept = 0;
    for i in 0..items.len() {
        if keep(&mut items[i]) {
            items[kept] = items[i];
            kept += 1;
        }
    }
    kept
}

/// Lay out `root` in a `size` window and append its draw instances to
/// `out`. `pointer` is the pointer position, used for hover styling.
pub fn render(root: &El, size: (f32, f32), pointer: Option<(f32, f32)>, glyphs: &mut Glyphs, out: &mut Vec<Instance>) -> Frame {
    let mut tree: TaffyTree<()> = TaffyTree::new();
    let mut top = root.clone();
    top.style.size = Size { width: length(size.0), height: length(size.1) };
    let node = build(&mut tree, &top, glyphs);
    tree.compute_layout(node, Size { width: AvailableSpace::Definite(size.0), height: AvailableSpace::Definite(size.1) }).expect("layout");
    let mut ctx = PaintCtx { tree: &tree, glyphs, out, frame: Frame::default(), pointer, clip: None };
    paint(&mut ctx, &top, node, 0.0, 0.0, None);
    ctx.frame
}

#[cfg(test)]
mod tests {
    use super::*;
    use beacon_render::Fonts;

    fn glyphs() -> Glyphs {
        Glyphs::new(16.0, Fonts::platform_default())
    }

    #[test]
    fn column_with_fixed_bar_and_growing_slot() {
        let ui = col().child(row().h(40.0).child(spacer().fill_h().id(1)).child(El::default().w(46.0).fill_h().id(2))).child(slot(9));
        let mut out = Vec::new();
        let f = render(&ui, (800.0, 600.0), None, &mut glyphs(), &mut out);
        assert_eq!(f.slot(9), Some(Rect { x: 0.0, y: 40.0, w: 800.0, h: 560.0 }));
        assert_eq!(f.rect(2), Some(Rect { x: 754.0, y: 0.0, w: 46.0, h: 40.0 }));
        assert_eq!(f.hit(10.0, 10.0), Some(1));
        assert_eq!(f.hit(780.0, 10.0), Some(2));
        assert_eq!(f.hit(400.0, 300.0), None);
    }

    #[test]
    fn long_text_is_truncated_to_its_box() {
        let ui = row().child(row().w(90.0).h(30.0).child(text("a very long title that cannot possibly fit", 13.0, rgb(0xffffff)).truncate())).child(spacer());
        let mut out = Vec::new();
        render(&ui, (400.0, 30.0), None, &mut glyphs(), &mut out);
        assert!(!out.is_empty());
        assert!(out.iter().all(|i| i.pos[0] + i.size[0] <= 91.0), "glyphs stay inside the 90px box");
    }

    #[test]
    fn a_scrolled_element_shows_and_takes_clicks_only_inside_itself() {
        // Ten rows of 40 in a window of 100, between a header and a footer.
        let rows = (0..10).map(|n| row().h(40.0).id(10 + n).hover_bg(rgb(0xff0000)).child(text("row", 13.0, rgb(0xffffff))));
        let list = |offset: f32| col().child(row().h(30.0).id(1)).child(col().grow().scroll(offset).children(rows.clone())).child(row().h(70.0).id(2));
        let mut g = glyphs();
        let mut out = Vec::new();
        let f = render(&list(0.0), (300.0, 200.0), None, &mut g, &mut out);
        assert_eq!(f.rect(2), Some(Rect { x: 0.0, y: 130.0, w: 300.0, h: 70.0 }), "the rows do not push the footer away");
        assert_eq!(f.rect(10), Some(Rect { x: 0.0, y: 30.0, w: 300.0, h: 40.0 }));
        assert_eq!(f.rect(12), Some(Rect { x: 0.0, y: 110.0, w: 300.0, h: 20.0 }), "a row cut by the edge is clickable where it shows");
        assert_eq!((f.rect(13), f.hit(10.0, 150.0)), (None, Some(2)), "rows below the window are not there");
        assert!(!out.is_empty() && out.iter().all(|q| q.clip == [0.0, 30.0, 300.0, 130.0]), "everything drawn is confined to the window");

        // Moved up by 60: the second row is half gone, the fourth is the last in.
        let mut hot = Vec::new();
        let f = render(&list(60.0), (300.0, 200.0), Some((10.0, 20.0)), &mut g, &mut hot);
        assert_eq!((f.rect(10), f.rect(11)), (None, Some(Rect { x: 0.0, y: 30.0, w: 300.0, h: 20.0 })));
        assert_eq!((f.rect(13), f.rect(14)), (Some(Rect { x: 0.0, y: 90.0, w: 300.0, h: 40.0 }), None));
        assert_eq!(f.hit(10.0, 20.0), Some(1), "the header is clicked, not the row scrolled under it");
        assert!(hot.iter().all(|q| q.color != rgb(0xff0000)), "nor does that row light up");
    }

    #[test]
    fn nested_hit_prefers_the_inner_element() {
        let ui = row().child(row().w(200.0).h(30.0).id(1).child(spacer()).child(El::default().w(20.0).h(20.0).id(2)));
        let mut out = Vec::new();
        let f = render(&ui, (400.0, 30.0), None, &mut glyphs(), &mut out);
        assert_eq!(f.hit(190.0, 15.0), Some(2));
        assert_eq!(f.hit(50.0, 15.0), Some(1));
    }

    #[test]
    fn hover_changes_background_and_text_is_measured() {
        let ui = row().child(row().pad(10.0, 4.0).id(1).bg(rgb(0x111111)).hover_bg(rgb(0xff0000)).child(text("Hello", 13.0, rgb(0xffffff))));
        let mut g = glyphs();
        let (mut cold, mut hot) = (Vec::new(), Vec::new());
        let f = render(&ui, (300.0, 40.0), None, &mut g, &mut cold);
        render(&ui, (300.0, 40.0), Some((5.0, 20.0)), &mut g, &mut hot);
        assert_eq!(cold[0].color, rgb(0x111111));
        assert_eq!(hot[0].color, rgb(0xff0000));
        let r = f.rect(1).unwrap();
        assert!(r.w > 20.0 + 20.0, "button is wider than its padding: {r:?}");
        assert!(cold.len() > 1, "text produced glyph quads");
    }
}
