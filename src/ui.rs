//! Emotecraft's emote wheel, emote list and emote settings, drawn with Horizon's widgets.

use crate::anim::play::{self, Moment};
use crate::anim::Emote;
use crate::figure::{self, Stand};
use crate::game::{Game, Server};
use crate::library::{Entry, Library, PAGES, SLOTS};
use mod_api::client::widgets::{Outcome, TextField, WidgetId, Widgets};
use mod_api::{ClientFolder, ClientHost, CursorShape, DrawContext, FocusKind, Text};
use std::sync::Arc;

type Rect = [f32; 4];

/// Draw the full sprite independently of its actual pixels (including resource-pack replacements).
/// Pixel rectangles are for slicing sheets; using 256px there cropped the shipped 512px RPS icon.
fn draw_icon(draw: &mut dyn DrawContext, sprite: &str, [x, y, w, h]: Rect) {
    let corners = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    draw.sprite_quad(sprite, corners, uv, None);
}

const HEADER: f32 = 33.0;
const FOOTER: f32 = 33.0;
const ROW: f32 = 36.0;
const GAP: f32 = 8.0;
/// Emotecraft's library of emotes players share.
const SITE: &str = "https://emotes.redlance.org/";
const SMALL: f32 = 120.0;
const WHITE: u32 = 0xFFFF_FFFF;
const GREY: u32 = 0xFFA8_A8A8;
const GOLD: u32 = 0xFFFF_AA00;
const SOFT_RED: u32 = 0xFFFF_6060;
const HOVER: u32 = 0x8042_4242;
/// How long the settings wait for a key, in milliseconds.
const KEY_WAIT: u64 = 10_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Wheel,
    List,
    Settings,
}

/// What a click on a place of the screen does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Slot(usize),
    Turn(i32),
    Row(u128),
    Bar,
    Go(Page),
    Close,
    Folder,
    Site,
    SetKey,
    ClearKey,
}

/// What the next tick does: the input hooks may only read the game.
pub enum Todo {
    Close,
    Play(Arc<Emote>),
    Folder,
    Site,
    Save,
    Rescan,
}

#[derive(Default)]
pub struct Ui {
    page: Page,
    wheel_page: usize,
    opened: u64,
    hits: Vec<(Rect, Hit)>,
    /// What the pointer is over that shows an emote, and since when.
    over: Option<(u128, u64)>,
    selected: Option<u128>,
    waiting: Option<u64>,
    scroll: f32,
    most: f32,
    bar: Option<f32>,
    view: Rect,
    widgets: Widgets,
    search: Option<WidgetId>,
    pub todo: Vec<Todo>,
}

/// The wheel's instructions may only occupy the wheel row. Moving a tall translation
/// above it covers the keybind and Reset controls at the minimum GUI size.
fn side_guide_top(wheel: Rect, screen_h: f32, tall: f32) -> Option<f32> {
    let top = wheel[1];
    let bottom = screen_h - FOOTER - tall;
    (bottom >= top).then(|| (top + (wheel[3] - tall) / 2.0).floor().clamp(top, bottom))
}

fn inside(r: Rect, p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

fn say(host: &dyn ClientHost, key: &str) -> String {
    host.translate(key).unwrap_or_else(|| key.to_owned())
}

/// A key as its button shows it.
fn key_name(host: &dyn ClientHost, key: &str) -> String {
    host.translate(key).unwrap_or_else(|| {
        let last = key.strip_prefix("key.keyboard.").or(key.strip_prefix("key.mouse.")).unwrap_or(key);
        last.replace('.', " ").to_uppercase()
    })
}

/// Splits a text into lines no wider than `width`.
fn lines(d: &dyn DrawContext, text: &str, width: f32) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match out.last_mut() {
            Some(line) if d.text_width(&format!("{line} {word}")) <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => out.push(word.to_owned()),
        }
    }
    out
}

fn outline(d: &mut dyn DrawContext, [x, y, w, h]: Rect, light: u32) {
    for (r, c) in [
        ([x - 1.0, y - 1.0, w + 2.0, 1.0], light),
        ([x - 1.0, y + h, w + 2.0, 1.0], light),
        ([x - 1.0, y, 1.0, h], light),
        ([x + w, y, 1.0, h], light),
        ([x, y, w, 1.0], 0xBF00_0000),
        ([x, y + h - 1.0, w, 1.0], 0xBF00_0000),
        ([x, y + 1.0, 1.0, h - 2.0], 0xBF00_0000),
        ([x + w - 1.0, y + 1.0, 1.0, h - 2.0], 0xBF00_0000),
    ] {
        d.fill(r, c);
    }
}

const EDGE: u32 = 0x55FF_FFFF;

/// The emote at the moment a preview shows: still in its middle, moving from there under the pointer.
fn preview(emote: &Emote, moving: Option<u64>) -> Option<Moment> {
    let anim = &emote.anim;
    let tick = anim.preview_tick() + moving.unwrap_or(0) as f32 / 50.0;
    // An emote that ends plays again.
    let tick = if anim.repeats() { tick } else { tick % anim.length.max(1.0) };
    play::moment(anim, tick)
}

impl Ui {
    pub fn world_left(&mut self) -> bool {
        // Preserve local wheel/key changes even if logout happens before the tick that
        // would normally save them. Cancel only the obsolete screen actions.
        let save = self.todo.iter().any(|t| matches!(t, Todo::Save));
        self.todo.clear();
        self.hits.clear();
        self.over = None;
        self.waiting = None;
        self.bar = None;
        self.selected = None;
        save
    }

    pub fn open(&mut self, host: &dyn ClientHost, page: Page) {
        self.page = page;
        self.opened = host.millis();
        self.hits.clear();
        self.over = None;
        self.waiting = None;
        self.bar = None;
        self.scroll = 0.0;
        self.most = 0.0;
        self.view = [0.0; 4];
        self.widgets = Widgets::new();
        let mut field = TextField::new([0.0, 0.0, 200.0, 20.0], 64);
        field.message = say(host, "gui.recipebook.search_hint");
        self.search = (page != Page::Wheel).then(|| self.widgets.add_text_field(field));
        if page == Page::Settings {
            self.todo.push(Todo::Rescan);
        }
    }

    fn button(&mut self, d: &mut dyn DrawContext, mouse: [f32; 2], r: Rect, text: &str, hit: Option<Hit>) {
        let over = hit.is_some() && inside(r, mouse);
        // A label the game refuses is not drawn, and its button still works.
        let _ = d.widget_button(r, &Text::literal(text), hit.is_some(), over);
        if over {
            d.request_cursor(CursorShape::PointingHand);
        }
        self.hits.extend(hit.map(|h| (r, h)));
    }

    /// A row of buttons centred at the bottom of the screen.
    fn footer(&mut self, d: &mut dyn DrawContext, mouse: [f32; 2], width: f32, buttons: &[(String, Hit)]) {
        let [w, h] = d.size();
        let n = buttons.len() as f32;
        let width = width.min(((w - 8.0 + GAP) / n - GAP).floor());
        let all = n * (width + GAP) - GAP;
        for (i, (text, hit)) in buttons.iter().enumerate() {
            let x = ((w - all) / 2.0).floor() + i as f32 * (width + GAP);
            self.button(d, mouse, [x, h - 26.0, width, 20.0], text, Some(*hit));
        }
    }

    pub fn draw(&mut self, d: &mut dyn DrawContext, host: &dyn ClientHost, mouse: [f32; 2], game: &Game) {
        self.hits.clear();
        let before = self.over;
        self.over = None;
        match self.page {
            Page::Wheel => self.draw_wheel_page(d, host, mouse, game, before),
            Page::List => self.draw_list_page(d, host, mouse, game, before),
            Page::Settings => self.draw_settings(d, host, mouse, game, before),
        }
    }

    fn look(&mut self, host: &dyn ClientHost, before: Option<(u128, u64)>, id: u128) {
        let since = before.filter(|(i, _)| *i == id).map_or_else(|| host.millis(), |(_, t)| t);
        self.over = Some((id, since));
    }

    fn draw_wheel_page(
        &mut self,
        d: &mut dyn DrawContext,
        host: &dyn ClientHost,
        mouse: [f32; 2],
        game: &Game,
        before: Option<(u128, u64)>,
    ) {
        let [w, h] = d.size();
        d.draw_menu_background([0.0, 0.0, w, h], true);
        let warning = match &game.server {
            Server::Has(peer) if !peer.outdated() => None,
            Server::Has(_) => Some("emotecraft.different_server"),
            Server::Missing => Some("emotecraft.no_server"),
            _ => None,
        };
        let mut top = 0.0;
        if let Some(key) = warning {
            for line in lines(d, &say(host, key), w / 1.2) {
                let x = ((w - d.text_width(&line)) / 2.0).floor();
                d.text(&line, [x, top + 5.0], SOFT_RED, true);
                top += 10.0;
            }
            top += 8.0;
        }
        let content = h - FOOTER - top;
        let size = (w * 0.8).min(content * 0.8).min(512.0).max(0.0).round();
        let rect = [((w - size) / 2.0).floor(), top + ((content - size) / 2.0).floor(), size, size];
        // It opens over a third of a second.
        let t = (host.millis().saturating_sub(self.opened) as f32 / 333.0).min(1.0);
        let progress = (1.0 - (t - 1.0) * (t - 1.0)).max(0.0).sqrt();
        self.wheel(d, host, mouse, &game.library, before, rect, progress, true);
        let buttons = [(say(host, "gui.cancel"), Hit::Close), (say(host, "emotecraft.emotelist"), Hit::Go(Page::List))];
        self.footer(d, mouse, SMALL, &buttons);
        self.tooltip(d, mouse, &game.library);
    }

    fn tooltip(&self, d: &mut dyn DrawContext, mouse: [f32; 2], library: &Library) {
        let on_slot = self.hits.iter().any(|(r, h)| matches!(h, Hit::Slot(_)) && inside(*r, mouse));
        if let Some(e) = self.over.filter(|_| on_slot).and_then(|(id, _)| library.get(id)) {
            let _ = d.gui_tooltip(&[Text::literal(&e.emote.name)], mouse);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn wheel(
        &mut self,
        d: &mut dyn DrawContext,
        host: &dyn ClientHost,
        mouse: [f32; 2],
        library: &Library,
        before: Option<(u128, u64)>,
        [x, y, w, h]: Rect,
        progress: f32,
        picking: bool,
    ) {
        if w < 48.0 || h < 48.0 {
            return;
        }
        let middle = [x + (w / 2.0).floor(), y + (h / 2.0).floor()];
        let s = (w / 8.0).floor();
        let number = (self.wheel_page + 1).to_string();
        let wide = d.text_width(&number);
        let arrow = (w / 112.0).min(1.0);
        let [aw, ah] = [12.0 * arrow, 17.0 * arrow];
        let away = ((aw + wide) / 2.0 + 2.0).max(s);
        let arrows = [(-1.0, "recipe_book/page_backward"), (1.0, "recipe_book/page_forward")]
            .map(|(side, sprite)| ([middle[0] - aw / 2.0 + side * away, middle[1] - ah / 2.0, aw, ah], side, sprite));
        let on_arrow = arrows.iter().any(|(r, _, _)| inside(*r, mouse));

        let round = host.setting_bool("round_wheel") == Some(true);
        let icons = host.setting_bool("icons") == Some(true);
        let keys = picking && host.setting_bool("wheel_keys") != Some(false);
        for (i, id) in library.wheel[self.wheel_page].iter().enumerate() {
            let toward: [f32; 2] = if round {
                let a = (i as f32 * 45.0).to_radians();
                [a.sin(), a.cos()]
            } else {
                [[-1.0, -1.0], [0.0, -1.0], [1.0, -1.0], [-1.0, 0.0], [1.0, 0.0], [-1.0, 1.0], [0.0, 1.0], [1.0, 1.0]][i]
            };
            let far = if round { w * 0.36 } else { s * 2.5 } * progress;
            let at = [(middle[0] + toward[0] * far).round() - s, (middle[1] + toward[1] * far).round() - s];
            let r = [at[0], at[1], s * 2.0, s * 2.0];
            let entry = id.and_then(|id| library.get(id));
            // While it opens nothing is picked by accident.
            let ready = progress > 0.9;
            let over = ready && !on_arrow && inside(r, mouse);
            d.draw_menu_background([r[0] + 1.0, r[1] + 1.0, r[2] - 2.0, r[3] - 2.0], true);
            outline(d, r, EDGE);
            let usable = if picking { entry.is_some() } else { self.waiting.is_none() };
            if over && usable {
                d.fill(r, HOVER);
                d.request_cursor(CursorShape::PointingHand);
            }
            if let Some(e) = entry {
                if over {
                    self.look(host, before, e.emote.id());
                }
                if keys {
                    let long = toward[0].hypot(toward[1]);
                    let n = toward.map(|v| v / long);
                    let edge = (s / n[0].abs().max(1e-3)).min(s / n[1].abs().max(1e-3)) + 14.0;
                    let text = (i + 1).to_string();
                    let p = [r[0] + s + n[0] * edge - d.text_width(&text) / 2.0, r[1] + s + n[1] * edge - 4.5];
                    d.text(&text, p.map(f32::round), WHITE, true);
                }
                let moving = over.then(|| self.over.map_or(0, |(_, t)| host.millis().saturating_sub(t)));
                match e.icon.as_ref().filter(|_| icons) {
                    Some(sprite) => draw_icon(d, sprite, r),
                    None => person(d, host, &e.emote, moving, r, 2.0, [0.0; 2]),
                }
            } else if id.is_some() {
                // An emote that isn't here now: a server's, or a file that is gone.
                d.text("?", [r[0] + s - 3.0, r[1] + s - 4.0], GREY, true);
            }
            if ready && usable {
                self.hits.push((r, Hit::Slot(i)));
            }
        }
        // The arrows must remain visible and clickable even when opening slots overlap them,
        // or at high GUI scale when there is little space in the center of the wheel.
        for (r, side, sprite) in arrows {
            let over = inside(r, mouse);
            let name = if over { format!("{sprite}_highlighted") } else { sprite.to_owned() };
            d.sprite(&name, [0.0, 0.0, 12.0, 17.0], r, None);
            if over {
                d.request_cursor(CursorShape::PointingHand);
            }
            self.hits.push((r, Hit::Turn(side as i32)));
        }
        d.text(&number, [middle[0] - (wide / 2.0).floor(), middle[1] - 4.0], WHITE, true);
    }

    fn list(
        &mut self,
        d: &mut dyn DrawContext,
        host: &dyn ClientHost,
        mouse: [f32; 2],
        library: &Library,
        before: Option<(u128, u64)>,
        view: Rect,
    ) {
        let [x, y, w, h] = view;
        self.view = view;
        if w <= 0.0 || h <= 0.0 {
            self.most = 0.0;
            self.scroll = 0.0;
            self.bar = None;
            return;
        }
        let wanted = self
            .search
            .and_then(|id| self.widgets.text_field(id))
            .map(|f| f.value().trim().to_lowercase())
            .unwrap_or_default();
        let mut found: Vec<&Entry> = library
            .entries
            .iter()
            .filter(|e| {
                let e = &e.emote;
                wanted.is_empty()
                    || e.name.to_lowercase().contains(&wanted)
                    || e.description.to_lowercase().contains(&wanted)
                    || e.author.to_lowercase().contains(&wanted)
            })
            .collect();
        found.sort_by_cached_key(|e| e.emote.name.to_lowercase());
        self.most = (found.len() as f32 * ROW + 8.0 - h).max(0.0);
        self.scroll = self.scroll.clamp(0.0, self.most);
        let bar = self.most > 0.0;
        let row_width = w - if bar { 10.0 } else { 4.0 };
        if d.push_clip(view).is_err() {
            return;
        }
        d.scroll_area(view, self.scroll, self.most);
        let author = say(host, "emotecraft.emote.author");
        for (i, e) in found.into_iter().enumerate() {
            let r = [x + 2.0, (y + 4.0 + i as f32 * ROW - self.scroll).floor(), row_width, ROW];
            if r[1] + ROW < y || r[1] > y + h {
                continue;
            }
            let id = e.emote.id();
            let over = inside(r, mouse) && inside(view, mouse) && self.bar.is_none();
            if self.selected == Some(id) && self.page == Page::Settings {
                d.fill(r, 0xFF80_8080);
                d.fill([r[0] + 1.0, r[1] + 1.0, r[2] - 2.0, r[3] - 2.0], 0xFF00_0000);
            }
            if over {
                d.fill([r[0] + 1.0, r[1] + 1.0, r[2] - 2.0, r[3] - 2.0], HOVER);
                d.request_cursor(CursorShape::PointingHand);
                self.look(host, before, id);
            }
            d.focus_target(r, FocusKind::Row);
            if let Some(sprite) = &e.icon {
                draw_icon(d, sprite, [r[0] + 2.0, r[1] + 2.0, 32.0, 32.0]);
            }
            let left = r[0] + 38.0;
            if d.push_clip([left, r[1], r[2] - 40.0, ROW]).is_ok() {
                d.text(&e.emote.name, [left, r[1] + 3.0], WHITE, true);
                d.text(&e.emote.description, [left, r[1] + 14.0], GREY, true);
                if !e.emote.author.is_empty() {
                    d.text(&author, [left, r[1] + 25.0], GOLD, true);
                    let after = left + d.text_width(&author);
                    d.text(plain(&e.emote.author).trim(), [after, r[1] + 25.0], WHITE, true);
                }
                let _ = d.pop_clip();
            }
            let top = r[1].max(y);
            self.hits.push(([r[0], top, r[2], (r[1] + ROW).min(y + h) - top], Hit::Row(id)));
        }
        if bar {
            let track = [x + w - 6.0, y, 6.0, h];
            let tall = (h * h / (self.most + h)).clamp(32.0_f32.min(h), h);
            d.fill(track, 0xFF00_0000);
            let at = [track[0], y + (h - tall) * self.scroll / self.most, 6.0, tall];
            d.fill(at, 0xFF80_8080);
            d.fill([at[0], at[1], 5.0, tall - 1.0], 0xFFC0_C0C0);
            self.hits.push((track, Hit::Bar));
        }
        let _ = d.pop_clip();
    }

    fn draw_search(&mut self, d: &mut dyn DrawContext, host: &dyn ClientHost, mouse: [f32; 2]) {
        let [w, _] = d.size();
        let Some(id) = self.search else { return };
        let width = 200.0_f32.min((w - 8.0).max(0.0));
        let r = [((w - width) / 2.0).floor(), 6.0, width, 20.0];
        let focused = self.widgets.focused() == Some(id);
        let Some(field) = self.widgets.text_field_mut(id) else { return };
        field.rect = r;
        let empty = field.value().is_empty();
        let _ = self.widgets.draw(d, host, mouse);
        if empty && !focused {
            d.text(&say(host, "gui.recipebook.search_hint"), [r[0] + 4.0, r[1] + 6.0], GREY, true);
        }
    }

    /// The emote the pointer is over, on a player to the left of `right`.
    fn side_preview(
        &mut self,
        d: &mut dyn DrawContext,
        host: &dyn ClientHost,
        mouse: [f32; 2],
        library: &Library,
        right: f32,
    ) {
        let [_, h] = d.size();
        let tall = (h / 2.0).min(256.0).floor();
        let space = right - 2.0 * GAP;
        let Some((e, since)) = self.over.and_then(|(id, t)| Some((library.get(id)?, t))) else { return };
        if space < tall / 3.0 {
            return;
        }
        let wide = space.min(tall);
        let content = h - HEADER - FOOTER;
        let r = [GAP + ((space - wide) / 2.0).floor(), HEADER + ((content - tall) / 2.0).floor(), wide, tall];
        d.fill([r[0] + 1.0, r[1] + 1.0, r[2] - 2.0, r[3] - 2.0], 0x8000_0000);
        outline(d, r, EDGE);
        let m = [r[0] + r[2] / 2.0 - mouse[0], r[1] + r[3] / 2.0 - mouse[1]].map(|v| (v / 40.0).atan() * 0.35);
        person(d, host, &e.emote, Some(host.millis().saturating_sub(since)), r, 3.0, m);
    }

    fn draw_list_page(
        &mut self,
        d: &mut dyn DrawContext,
        host: &dyn ClientHost,
        mouse: [f32; 2],
        game: &Game,
        before: Option<(u128, u64)>,
    ) {
        let [w, h] = d.size();
        d.draw_menu_background([0.0, 0.0, w, h], true);
        d.fill([0.0, HEADER, w, h - HEADER - FOOTER], 0x7000_0000);
        for y in [HEADER - 1.0, h - FOOTER] {
            d.fill([0.0, y, w, 1.0], EDGE);
        }
        let wide = (w / 2.0).floor().max(220.0).min(w - 8.0);
        let view = [((w - wide) / 2.0).floor(), HEADER, wide, h - HEADER - FOOTER];
        self.list(d, host, mouse, &game.library, before, view);
        self.draw_search(d, host, mouse);
        self.side_preview(d, host, mouse, &game.library, view[0]);
        let buttons = [
            (say(host, "gui.cancel"), Hit::Close),
            (say(host, "rustmotes.site"), Hit::Site),
            (say(host, "emotecraft.config"), Hit::Go(Page::Settings)),
        ];
        self.footer(d, mouse, 120.0, &buttons);
    }

    fn guide(&self, d: &mut dyn DrawContext, text: &str, at: [f32; 2], width: f32) -> f32 {
        let lines = lines(d, text, width - 8.0);
        let tall = lines.len() as f32 * 9.0 + 8.0;
        d.fill([at[0] + 1.0, at[1] + 1.0, width - 2.0, tall - 2.0], 0xB500_0000);
        outline(d, [at[0], at[1], width, tall], EDGE);
        for (i, line) in lines.iter().enumerate() {
            d.text(line, [at[0] + 4.0, at[1] + 4.0 + i as f32 * 9.0], WHITE, true);
        }
        tall
    }

    fn draw_settings(
        &mut self,
        d: &mut dyn DrawContext,
        host: &dyn ClientHost,
        mouse: [f32; 2],
        game: &Game,
        before: Option<(u128, u64)>,
    ) {
        let [w, h] = d.size();
        if self.waiting.is_some_and(|t| host.millis().saturating_sub(t) > KEY_WAIT) {
            self.waiting = None;
        }
        d.draw_menu_background([0.0, 0.0, w, h], true);
        let preferred_size = (w / 2.5).min(h / 2.3).min(256.0).round();
        let list = (w / 3.0).floor();
        let room = w - list - preferred_size - 4.0 * GAP;
        let guide = room.min(150.0);
        let column = (preferred_size + if guide > 40.0 { GAP + guide } else { 0.0 }).max(2.0 * SMALL + GAP).min(w - list - 3.0 * GAP);
        let left = ((w - list - GAP - column) / 2.0).floor().max(2.0);
        let view = [left, HEADER, list, h - HEADER - FOOTER];
        d.fill(view, 0x7000_0000);
        self.list(d, host, mouse, &game.library, before, view);
        self.draw_search(d, host, mouse);

        let x = left + list + GAP;
        let half = ((column.min(2.0 * SMALL + GAP) - GAP) / 2.0).floor();
        let mut y = HEADER + 2.0;
        let guide_width = half * 2.0 + GAP;
        let key_guide = say(host, "emotecraft.options.keybind");
        let guide_tall = lines(d, &key_guide, guide_width - 8.0).len() as f32 * 9.0 + 8.0;
        // Prefer the interactive controls over the explanatory text on short windows.
        // In particular, never move the wheel back upward across the keybind buttons.
        if h - FOOTER - y - (guide_tall + 6.0) - 28.0 >= preferred_size.min(96.0) {
            y += self.guide(d, &key_guide, [x, y], guide_width) + 6.0;
        }
        let selected = self.selected.filter(|id| game.library.get(*id).is_some());
        let bound = selected.and_then(|id| game.library.keys.iter().find(|(_, e)| *e == id));
        let label = match bound {
            Some((key, _)) => key_name(host, key),
            None => say(host, "key.keyboard.unknown"),
        };
        let label = if self.waiting.is_some() { format!("> {label} <") } else { label };
        self.button(d, mouse, [x, y, half, 20.0], &label, selected.map(|_| Hit::SetKey));
        let reset = say(host, "controls.reset");
        self.button(d, mouse, [x + half + GAP, y, half, 20.0], &reset, bound.map(|_| Hit::ClearKey));
        y += 28.0;
        let size = preferred_size.min(h - FOOTER - y - 2.0).min(column).max(0.0).floor();
        let rect = [x, y, size, size];
        self.wheel(d, host, mouse, &game.library, before, rect, 1.0, false);
        if guide > 40.0 && size >= 48.0 {
            let text = ["emotecraft.options.fastmenu", "emotecraft.options.fastmenu2", "emotecraft.options.fastmenu3"]
                .map(|k| say(host, k))
                .join(" ");
            let tall = lines(d, &text, guide - 8.0).len() as f32 * 9.0 + 8.0;
            if let Some(top) = side_guide_top(rect, h, tall) {
                self.guide(d, &text, [x + size + GAP, top], guide);
            }
        }
        let on_row = self.hits.iter().any(|(r, h)| matches!(h, Hit::Row(_)) && inside(*r, mouse));
        if on_row {
            self.side_preview(d, host, mouse, &game.library, left);
        }
        let buttons = [(say(host, "emotecraft.openFolder"), Hit::Folder), (say(host, "gui.done"), Hit::Close)];
        self.footer(d, mouse, SMALL, &buttons);
        self.tooltip(d, mouse, &game.library);
    }

    fn hit(&self, at: [f32; 2]) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| inside(*r, at)).map(|(_, h)| *h)
    }

    fn turn_page(&mut self, by: i32) {
        self.wheel_page = (self.wheel_page as i32 + by).rem_euclid(PAGES as i32) as usize;
        // These targets and previews still belong to the *old* wheel until the next draw.
        self.hits.retain(|(_, hit)| !matches!(hit, Hit::Slot(_)));
        self.over = None;
    }

    fn invalidate_rows(&mut self) {
        self.hits.retain(|(_, hit)| !matches!(hit, Hit::Row(_)));
        self.over = None;
    }

    fn terminal_pending(&self) -> bool {
        self.todo.iter().any(|t| matches!(t, Todo::Close | Todo::Play(_)))
    }

    // Input hooks may run more than once before the next game tick (e.g. click and the
    // held wheel key's release). The first terminal action wins, without sending two emotes.
    fn terminal(&mut self, todo: Todo) -> bool {
        if self.terminal_pending() { return false; }
        self.todo.push(todo);
        true
    }

    fn pick(&mut self, library: &Library, slot: usize) -> bool {
        let emote = library.wheel[self.wheel_page][slot].and_then(|id| library.get(id));
        emote.is_some_and(|e| self.terminal(Todo::Play(e.emote.clone())))
    }

    /// Goes back to the page before this one, or closes the wheel.
    fn back(&mut self, host: &dyn ClientHost) {
        match self.page {
            Page::Wheel => { self.terminal(Todo::Close); }
            Page::List => self.open(host, Page::Wheel),
            Page::Settings => self.open(host, Page::List),
        }
    }

    fn bind(&mut self, library: &mut Library, key: &str) {
        self.waiting = None;
        if let Some(id) = self.selected.filter(|id| library.get(*id).is_some()) {
            library.keys.retain(|(k, e)| k != key && *e != id);
            library.keys.push((key.to_owned(), id));
            self.todo.push(Todo::Save);
        }
    }

    pub fn mouse_pressed(
        &mut self,
        host: &dyn ClientHost,
        library: &mut Library,
        at: [f32; 2],
        button: i32,
        modifiers: u32,
    ) {
        if self.terminal_pending() { return; }
        let hit = self.hit(at);
        let field = self.widgets.mouse_pressed(host, at, button, modifiers);
        if field.handled() || button > 1 {
            return;
        }
        let Some(hit) = hit else { return };
        if button == 1 {
            if let (Hit::Slot(i), Page::Settings) = (hit, self.page) {
                library.wheel[self.wheel_page][i] = None;
                self.todo.push(Todo::Save);
                crate::click(host);
            }
            return;
        }
        let sound = match hit {
            Hit::Slot(i) if self.page == Page::Settings => {
                if let Some(id) = self.selected.filter(|id| library.get(*id).is_some()) {
                    library.wheel[self.wheel_page][i] = Some(id);
                    self.todo.push(Todo::Save);
                    true
                } else { false }
            }
            Hit::Slot(i) => self.pick(library, i),
            Hit::Turn(by) => {
                self.turn_page(by);
                true
            }
            Hit::Row(id) if self.page == Page::Settings => {
                self.selected = Some(id);
                self.waiting = None;
                true
            }
            Hit::Row(id) => library.get(id).is_some_and(|e| self.terminal(Todo::Play(e.emote.clone()))),
            Hit::Bar => {
                self.bar = Some(at[1]);
                false
            }
            Hit::Go(page) => {
                self.open(host, page);
                true
            }
            Hit::Close => {
                self.back(host);
                true
            }
            Hit::Site => {
                self.todo.push(Todo::Site);
                true
            }
            Hit::Folder => {
                self.todo.push(Todo::Folder);
                true
            }
            Hit::SetKey => {
                self.waiting = Some(host.millis());
                true
            }
            Hit::ClearKey => {
                library.keys.retain(|(_, e)| Some(*e) != self.selected);
                self.todo.push(Todo::Save);
                true
            }
        };
        if sound {
            crate::click(host);
        }
    }

    pub fn mouse_released(&mut self, button: i32) {
        self.bar = None;
        self.widgets.mouse_released(button);
    }

    pub fn mouse_dragged(&mut self, host: &dyn ClientHost, at: [f32; 2], button: i32) {
        if let Some(from) = self.bar.replace(at[1]).or_else(|| {
            self.bar = None;
            None
        }) {
            let h = self.view[3];
            if self.most > 0.0 && h > 0.0 {
                let tall = (h * h / (self.most + h)).clamp(32.0_f32.min(h), h);
                let next = (self.scroll + (at[1] - from) * self.most / (h - tall).max(1.0)).clamp(0.0, self.most);
                if next != self.scroll {
                    self.scroll = next;
                    self.invalidate_rows();
                }
            }
        } else {
            self.widgets.mouse_dragged(host, at, button);
        }
    }

    pub fn scrolled(&mut self, at: [f32; 2], by: f64) {
        if self.page != Page::Wheel && inside(self.view, at) {
            let next = (self.scroll - by as f32 * ROW / 2.0).clamp(0.0, self.most);
            if next != self.scroll {
                self.scroll = next;
                self.invalidate_rows();
            }
        } else if by != 0.0 && self.page != Page::List {
            self.turn_page(if by < 0.0 { 1 } else { -1 });
        }
    }

    pub fn key_pressed(&mut self, host: &dyn ClientHost, library: &mut Library, key: &str, modifiers: u32) {
        if self.terminal_pending() { return; }
        if self.waiting.is_some_and(|t| host.millis().saturating_sub(t) > KEY_WAIT) {
            self.waiting = None;
        }
        if self.waiting.is_some() {
            if key == "key.keyboard.escape" {
                self.waiting = None;
            } else {
                self.bind(library, key);
            }
            return;
        }
        if key == "key.keyboard.escape" {
            self.back(host);
            return;
        }
        let before = self.search_value().to_owned();
        let handled = self.widgets.key_pressed(host, key, modifiers) != Outcome::Ignored;
        if before != self.search_value() {
            self.scroll = 0.0;
            self.invalidate_rows();
        }
        if handled || self.widgets.focused().is_some() {
            return;
        }
        if self.page != Page::Wheel {
            return;
        }
        if crate::is_wheel_key(host, key) && !crate::holds(host) {
            self.terminal(Todo::Close);
        } else if host.setting_bool("wheel_keys") != Some(false) {
            match key {
                "key.keyboard.left" => self.turn_page(-1),
                "key.keyboard.right" => self.turn_page(1),
                _ => {
                    let last = key.rsplit('.').next().and_then(|k| k.parse::<usize>().ok());
                    if let Some(i) = last.filter(|n| (1..=SLOTS).contains(n)) {
                        self.pick(library, i - 1);
                    }
                }
            }
        }
    }

    fn release_wheel(&mut self, library: &Library, at: [f32; 2]) {
        // The mouse may have moved since the last render, even before another hover was drawn.
        // Use the current pointer and live hit geometry, not the previous frame's preview.
        if let Some(Hit::Slot(i)) = self.hit(at) && self.pick(library, i) {
            return;
        }
        self.terminal(Todo::Close);
    }

    pub fn key_released(&mut self, host: &dyn ClientHost, library: &Library, key: &str, at: [f32; 2]) {
        if self.page == Page::Wheel && crate::holds(host) && crate::is_wheel_key(host, key) {
            self.release_wheel(library, at);
        }
    }

    fn search_value(&self) -> &str {
        self.search.and_then(|id| self.widgets.text_field(id)).map_or("", |f| f.value())
    }

    pub fn typed(&mut self, host: &dyn ClientHost, c: char) {
        if self.waiting.is_none() {
            let before = self.search_value().to_owned();
            self.widgets.char_typed(host, c);
            if before != self.search_value() {
                self.scroll = 0.0;
                self.invalidate_rows();
            }
        }
    }
}

/// A name without Minecraft's § colour codes.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '§' {
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

fn person(
    d: &mut dyn DrawContext,
    host: &dyn ClientHost,
    emote: &Emote,
    moving: Option<u64>,
    r: Rect,
    part: f32,
    look: [f32; 2],
) {
    if d.push_clip(r).is_ok() {
        let stand = Stand {
            at: [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0],
            // Fit a normal player (and wide poses) in the column, not just vertically.
            size: (r[3] / part).min(r[2] * 0.70),
            yaw: look[0],
            pitch: look[1],
        };
        figure::draw(d, host, preview(emote, moving).map(|m| (&*emote.anim, m)), &stand);
        let _ = d.pop_clip();
    }
}

fn close(host: &mut dyn ClientHost) -> bool {
    // The game may replace the wheel with a death/inventory/link screen before this
    // queued action reaches the next tick. Never grab that other screen's cursor.
    if host.mod_screen() != Some(crate::ID) || host.observed_screen_id().is_some_and(|s| s.id == "link_prompt") {
        return false;
    }
    host.mod_screen_close(crate::ID);
    // The game takes the pointer back as the screen closes, but only while its window is focused. Someone who
    // switched windows first would return to a free pointer in the world, so this asks again for that moment.
    host.set_mouse_grabbed(true);
    true
}

pub fn run(todo: Todo, host: &mut dyn ClientHost, game: &mut Game) {
    match todo {
        Todo::Close => { close(host); }
        Todo::Play(emote) => {
            if close(host) {
                // The game told the player why, if it did not play.
                let _ = game.play(host, &emote);
            }
        }
        Todo::Folder => {
            if !host.open_folder(ClientFolder::Data) {
                eprintln!("[rustmotes] the emotes folder did not open");
            }
        }
        Todo::Site => {
            if !host.open_url(SITE) {
                eprintln!("[rustmotes] {SITE} did not open");
            }
        }
        Todo::Save => game.library.save(host),
        Todo::Rescan => game.library.rescan(host),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_host::CameraHost;
    use mod_api::CameraType;
    use std::cell::Cell;

    struct Canvas;
    impl DrawContext for Canvas {
        fn size(&self) -> [f32; 2] { [320.0, 180.0] }
        fn push_clip(&mut self, _: Rect) -> Result<(), mod_api::GuiClipRefusal> { Ok(()) }
        fn pop_clip(&mut self) -> Result<(), mod_api::GuiClipRefusal> { Ok(()) }
        fn widget_button(&mut self, _: Rect, _: &Text, _: bool, _: bool) -> Result<(), mod_api::TextFormError> { Ok(()) }
        fn text_width(&self, text: &str) -> f32 { text.chars().count() as f32 * 6.0 }
        fn draw_menu_background(&mut self, _: Rect, _: bool) {}
        fn sprite(&mut self, _: &str, _: Rect, _: Rect, _: Option<u32>) -> bool { true }
        fn sprite_quad(&mut self, _: &str, _: [[f32; 2]; 4], _: [[f32; 2]; 4], _: Option<u32>) -> bool { true }
        fn text(&mut self, _: &str, _: [f32; 2], _: u32, _: bool) {}
        fn fill(&mut self, _: Rect, _: u32) {}
        fn request_cursor(&mut self, _: CursorShape) {}
    }



    #[test]
    fn full_icon_uses_entire_sprite_even_when_the_art_is_512px() {
        let art = include_bytes!("../assets/rustmotes/textures/gui/sprites/icon/rock_paper_scissors.png");
        let width = u32::from_be_bytes(art[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(art[20..24].try_into().unwrap());
        assert_eq!((width, height), (512, 512));
        struct Probe(bool);
        impl DrawContext for Probe {
            fn sprite_quad(&mut self, name: &str, corners: [[f32; 2]; 4], uv: [[f32; 2]; 4], tint: Option<u32>) -> bool {
                assert_eq!(name, "rustmotes:icon/rock_paper_scissors");
                assert_eq!(corners, [[20., 30.], [52., 30.], [52., 62.], [20., 62.]]);
                assert_eq!(uv, [[0., 0.], [1., 0.], [1., 1.], [0., 1.]]);
                assert_eq!(tint, None);
                self.0 = true;
                true
            }
        }
        let mut probe = Probe(false);
        draw_icon(&mut probe, "rustmotes:icon/rock_paper_scissors", [20., 30., 32., 32.]);
        assert!(probe.0);
    }

    #[test]
    fn multiple_terminal_inputs_in_one_tick_only_queue_one_action() {
        let mut ui = Ui::default();
        let mut host = CameraHost(Cell::new(CameraType::FirstPerson));
        let mut library = Library::default();
        library.tick(&mut host);
        let cat = library.entries[0].emote.id();
        library.wheel[0][0] = Some(cat);
        assert!(ui.pick(&library, 0));
        assert!(!ui.pick(&library, 0));
        ui.release_wheel(&library, [0.0, 0.0]);
        ui.back(&host);
        assert!(matches!(ui.todo.as_slice(), [Todo::Play(e)] if e.id() == cat));
        ui.todo.clear();
        ui.selected = Some(u128::MAX);
        ui.bind(&mut library, "key.keyboard.n");
        assert!(library.keys.is_empty());
        ui.todo.extend([Todo::Save, Todo::Close]);
        assert!(ui.world_left());
        assert!(ui.todo.is_empty());
        assert!(!ui.world_left());
    }
    #[test]
    fn page_and_pointer_changes_cannot_release_the_old_emote() {
        let mut ui = Ui::default();
        let mut host = CameraHost(Cell::new(CameraType::FirstPerson));
        let mut library = Library::default();
        library.tick(&mut host);
        let cat = library.entries[0].emote.id();
        library.wheel[0][0] = Some(cat);
        library.wheel[1][0] = Some(cat);
        let rect = [0.0, 0.0, 160.0, 160.0];
        ui.wheel(&mut Canvas, &host, [30.0, 30.0], &library, None, rect, 1.0, true);
        assert_eq!(ui.over.map(|(id, _)| id), Some(cat));
        ui.release_wheel(&library, [80.0, 80.0]); // Cursor moved since render.
        assert!(matches!(ui.todo.as_slice(), [Todo::Close]));
        ui.todo.clear();
        ui.turn_page(1); // User scrolled, but has not yet seen that page.
        ui.release_wheel(&library, [30.0, 30.0]);
        assert!(matches!(ui.todo.as_slice(), [Todo::Close]));
        ui.todo.clear();
        ui.hits.clear();
        ui.wheel(&mut Canvas, &host, [30.0, 30.0], &library, None, rect, 1.0, true);
        ui.release_wheel(&library, [30.0, 30.0]);
        assert!(matches!(ui.todo.as_slice(), [Todo::Play(e)] if e.id() == cat));
    }

    #[test]
    fn long_wheel_instructions_never_overlap_keybind_controls() {
        let wheel = [120.0, 100.0, 100.0, 100.0];
        // A long translation at 320x240: the old layout moved the box up over Reset.
        assert_eq!(side_guide_top(wheel, 240.0, 125.0), None);
        let top = side_guide_top(wheel, 240.0, 90.0).unwrap();
        assert!(top >= wheel[1] && top + 90.0 <= 240.0 - FOOTER);
        assert_eq!(side_guide_top(wheel, 240.0, 107.0), Some(wheel[1]));
    }

    #[test]
    fn compact_settings_preserve_wheel_buttons_and_footer() {
        let mut ui = Ui::default();
        let mut host = CameraHost(Cell::new(CameraType::FirstPerson));
        let mut game = Game::default();
        game.library.tick(&mut host);
        ui.page = Page::Settings;
        ui.selected = Some(game.library.entries[0].emote.id());
        ui.draw_settings(&mut Canvas, &host, [0.0, 0.0], &game, None);
        let key_button = ui.hits.iter().find_map(|(r, hit)| (*hit == Hit::SetKey).then_some(*r)).unwrap();
        let slots: Vec<_> = ui.hits.iter().filter_map(|(r, hit)| matches!(hit, Hit::Slot(_)).then_some(*r)).collect();
        assert_eq!(slots.len(), SLOTS);
        for r in slots {
            assert!(r[1] >= key_button[1] + key_button[3]);
            assert!(r[1] + r[3] <= 180.0 - FOOTER);
            assert!(r[0] >= 0.0 && r[0] + r[2] <= 320.0);
        }
    }

    #[test]
    fn scrolling_invalidates_previously_drawn_rows() {
        let mut ui = Ui::default();
        ui.page = Page::List;
        ui.view = [0.0, 0.0, 200.0, 80.0];
        ui.most = 110.0;
        ui.hits.push(([0.0, 0.0, 200.0, 36.0], Hit::Row(1)));
        ui.over = Some((1, 0));
        ui.scrolled([20.0, 15.0], -1.0);
        assert!(ui.scroll > 0.0);
        assert!(ui.hit([20.0, 15.0]).is_none());
        assert!(ui.over.is_none());
    }
    #[test]
    fn mouse_only_picks_a_usable_slot_after_the_opening_animation() {
        let mut ui = Ui::default();
        let mut host = CameraHost(Cell::new(CameraType::FirstPerson));
        let mut library = Library::default();
        library.tick(&mut host);
        let cat = library.entries[0].emote.id();
        library.wheel[0][0] = Some(cat);
        let rect = [0.0, 0.0, 160.0, 160.0];
        let center = [80.0, 80.0];
        ui.wheel(&mut Canvas, &host, center, &library, None, rect, 0.0, true);
        ui.mouse_pressed(&host, &mut library, center, 0, 0);
        assert!(ui.todo.is_empty());
        assert!(!ui.hits.iter().any(|(_, hit)| matches!(hit, Hit::Slot(_))));
        assert!(matches!(ui.hit([100.0, 80.0]), Some(Hit::Turn(1))));

        ui.hits.clear();
        ui.wheel(&mut Canvas, &host, [30.0, 30.0], &library, None, rect, 1.0, true);
        ui.mouse_pressed(&host, &mut library, [30.0, 30.0], 0, 0);
        assert!(matches!(ui.todo.as_slice(), [Todo::Play(e)] if e.id() == cat));
    }
}
